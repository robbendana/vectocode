#[cfg(target_os = "windows")]
use std::{
    env, fs,
    io::{BufWriter, Write},
    path::{Path, PathBuf},
    process::Command,
};

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=tauri.conf.json");
    println!("cargo:rerun-if-changed=capabilities");
    println!("cargo:rerun-if-changed=permissions");
    println!("cargo:rerun-if-changed=icons/icon.ico");
    println!("cargo:rerun-if-changed=icons/icon.png");
    println!("cargo:rerun-if-changed=icons/icon.icns");
    println!("cargo:rerun-if-changed=../../ui/dist");

    #[cfg(target_os = "windows")]
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows")
        && env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("gnu")
    {
        build_embedded_webview2_stub();
    }

    tauri_build::build();
}

#[cfg(target_os = "windows")]
fn build_embedded_webview2_stub() {
    let arch = match env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
        Ok("x86_64") | Ok("arm64ec") => "x64",
        Ok("x86") => "x86",
        Ok("aarch64") => "arm64",
        other => panic!("unsupported Windows target arch for WebView2Loader: {other:?}"),
    };

    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR missing"));
    let dll_path = find_webview2_loader_dll(&out_dir, arch)
        .unwrap_or_else(|| panic!("could not locate WebView2Loader.dll for arch {arch}"));
    println!("cargo:rerun-if-changed={}", dll_path.display());

    let dll_bytes = fs::read(&dll_path)
        .unwrap_or_else(|e| panic!("failed to read {}: {e}", dll_path.display()));
    assert!(
        !dll_bytes.is_empty(),
        "WebView2Loader.dll at {} is empty",
        dll_path.display()
    );

    let hash = fnv1a_64(&dll_bytes);
    let tag = format!("{hash:016x}");

    let stub_dir = out_dir.join("wv2stub");
    fs::create_dir_all(&stub_dir).expect("failed to create wv2stub dir");

    let stamp_path = stub_dir.join("stamp.txt");
    let c_path = stub_dir.join("wv2_embedded_loader.c");
    let obj_path = stub_dir.join("wv2_embedded_loader.o");
    let archive_path = stub_dir.join("libWebView2Loader.dll.a");
    let desired_stamp = format!("v1:{arch}:{tag}:{}", dll_bytes.len());

    let up_to_date = fs::read_to_string(&stamp_path)
        .map(|s| s == desired_stamp)
        .unwrap_or(false)
        && obj_path.is_file()
        && archive_path.is_file();

    if !up_to_date {
        write_loader_c_source(&c_path, &dll_bytes, &tag)
            .expect("failed to generate wv2_embedded_loader.c");

        let cc = env::var("CC")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "gcc".to_string());
        let cc_status = Command::new(&cc)
            .args(["-O2", "-c", "-Wall", "-Wextra"])
            .arg(&c_path)
            .arg("-o")
            .arg(&obj_path)
            .status()
            .unwrap_or_else(|e| panic!("failed to run C compiler `{cc}`: {e}"));
        assert!(
            cc_status.success(),
            "C compiler `{cc}` failed compiling WebView2 embedded loader stub"
        );

        let _ = fs::remove_file(&archive_path);
        let ar = env::var("AR")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "ar".to_string());
        let ar_status = Command::new(&ar)
            .arg("rcs")
            .arg(&archive_path)
            .arg(&obj_path)
            .status()
            .unwrap_or_else(|e| panic!("failed to run archiver `{ar}`: {e}"));
        assert!(
            ar_status.success(),
            "archiver `{ar}` failed building libWebView2Loader.dll.a"
        );

        fs::write(&stamp_path, &desired_stamp).expect("failed to write stub stamp");
    }

    // Place our static stub archive directory first on the native search path so
    // GNU ld resolves `-lWebView2Loader.dll` against our `libWebView2Loader.dll.a`
    // instead of `webview2-com-sys`'s import library.
    println!("cargo:rustc-link-search=native={}", stub_dir.display());
}

#[cfg(target_os = "windows")]
fn find_webview2_loader_dll(out_dir: &Path, arch: &str) -> Option<PathBuf> {
    // 1. Search Cargo's build directory for webview2-com-sys's copied DLL (supports both
    //    classic `build/webview2-com-sys-<hash>/out/<arch>/` and new `build/webview2-com-sys/<hash>/out/<arch>/`).
    if let Some(build_dir) = out_dir
        .ancestors()
        .find(|p| p.file_name().and_then(|n| n.to_str()) == Some("build"))
    {
        let mut candidates: Vec<(std::time::SystemTime, PathBuf)> = Vec::new();
        if let Ok(entries) = fs::read_dir(build_dir) {
            for entry in entries.flatten() {
                let name = entry.file_name();
                let name_str = name.to_string_lossy();
                if !name_str.starts_with("webview2-com-sys") {
                    continue;
                }
                let direct = entry
                    .path()
                    .join("out")
                    .join(arch)
                    .join("WebView2Loader.dll");
                if direct.is_file() {
                    let mtime = fs::metadata(&direct)
                        .and_then(|m| m.modified())
                        .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
                    candidates.push((mtime, direct));
                }
                if let Ok(sub_entries) = fs::read_dir(entry.path()) {
                    for sub in sub_entries.flatten() {
                        let nested = sub.path().join("out").join(arch).join("WebView2Loader.dll");
                        if nested.is_file() {
                            let mtime = fs::metadata(&nested)
                                .and_then(|m| m.modified())
                                .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
                            candidates.push((mtime, nested));
                        }
                    }
                }
            }
        }
        candidates.sort_by(|a, b| b.0.cmp(&a.0));
        if let Some((_, best)) = candidates.into_iter().next() {
            return Some(best);
        }
    }

    // 2. Fallback: scan Cargo registry cache for webview2-com-sys-*/<arch>/WebView2Loader.dll.
    let cargo_home = env::var_os("CARGO_HOME")
        .map(PathBuf::from)
        .or_else(|| env::var_os("USERPROFILE").map(|p| PathBuf::from(p).join(".cargo")))
        .or_else(|| env::var_os("HOME").map(|p| PathBuf::from(p).join(".cargo")))?;
    let registry_src = cargo_home.join("registry").join("src");
    let mut reg_candidates: Vec<PathBuf> = Vec::new();
    if let Ok(registries) = fs::read_dir(&registry_src) {
        for reg in registries.flatten() {
            if let Ok(crates) = fs::read_dir(reg.path()) {
                for krate in crates.flatten() {
                    let name = krate.file_name();
                    if name.to_string_lossy().starts_with("webview2-com-sys-") {
                        let dll = krate.path().join(arch).join("WebView2Loader.dll");
                        if dll.is_file() {
                            reg_candidates.push(dll);
                        }
                    }
                }
            }
        }
    }
    reg_candidates.sort();
    reg_candidates.pop()
}

#[cfg(target_os = "windows")]
fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf29ce484222325;
    for &b in bytes {
        hash ^= b as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

#[cfg(target_os = "windows")]
fn write_loader_c_source(path: &Path, dll_bytes: &[u8], tag: &str) -> std::io::Result<()> {
    let file = fs::File::create(path)?;
    let mut w = BufWriter::new(file);

    writeln!(
        w,
        r#"#ifndef _WIN32_WINNT
#define _WIN32_WINNT 0x0600
#endif
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stddef.h>
#include <stdint.h>

static const wchar_t kWebView2LoaderSubdir[] = L"\\VectoCode\\bin\\wv2-{tag}";
static const DWORD kWebView2LoaderLen = {len}UL;
static const unsigned char kWebView2LoaderBytes[{len}] = {{"#,
        tag = tag,
        len = dll_bytes.len()
    )?;

    for chunk in dll_bytes.chunks(16) {
        write!(w, "  ")?;
        for (i, &b) in chunk.iter().enumerate() {
            if i > 0 {
                write!(w, ",")?;
            }
            write!(w, "0x{b:02x}")?;
        }
        writeln!(w, ",")?;
    }

    writeln!(
        w,
        r#"}};

typedef HRESULT (WINAPI *PFN_CompareBrowserVersions)(LPCWSTR, LPCWSTR, int*);
typedef HRESULT (WINAPI *PFN_CreateCoreWebView2Environment)(void*);
typedef HRESULT (WINAPI *PFN_CreateCoreWebView2EnvironmentWithOptions)(LPCWSTR, LPCWSTR, void*, void*);
typedef HRESULT (WINAPI *PFN_GetAvailableCoreWebView2BrowserVersionString)(LPCWSTR, LPWSTR*);
typedef HRESULT (WINAPI *PFN_GetAvailableCoreWebView2BrowserVersionStringWithOptions)(LPCWSTR, void*, LPWSTR*);

static INIT_ONCE g_wv2_once = INIT_ONCE_STATIC_INIT;
static HMODULE g_wv2_module = NULL;
static PFN_CompareBrowserVersions g_pfn_compare = NULL;
static PFN_CreateCoreWebView2Environment g_pfn_create_env = NULL;
static PFN_CreateCoreWebView2EnvironmentWithOptions g_pfn_create_env_opts = NULL;
static PFN_GetAvailableCoreWebView2BrowserVersionString g_pfn_get_ver = NULL;
static PFN_GetAvailableCoreWebView2BrowserVersionStringWithOptions g_pfn_get_ver_opts = NULL;

enum {{ WV2_PATH_CAP = 4096 }};

static size_t wv2_wlen(const wchar_t* s) {{
    size_t n = 0;
    while (s[n] != L'\0') {{
        n++;
    }}
    return n;
}}

static BOOL wv2_wappend(wchar_t* dst, size_t cap, const wchar_t* src) {{
    size_t dlen = wv2_wlen(dst);
    size_t slen = wv2_wlen(src);
    if (dlen + slen + 1 > cap) {{
        return FALSE;
    }}
    for (size_t i = 0; i <= slen; i++) {{
        dst[dlen + i] = src[i];
    }}
    return TRUE;
}}

static BOOL wv2_wappend_u32(wchar_t* dst, size_t cap, DWORD val) {{
    wchar_t digits[16];
    size_t count = 0;
    if (val == 0) {{
        digits[count++] = L'0';
    }} else {{
        while (val > 0 && count < 15) {{
            digits[count++] = (wchar_t)(L'0' + (val % 10));
            val /= 10;
        }}
    }}
    wchar_t rev[16];
    for (size_t i = 0; i < count; i++) {{
        rev[i] = digits[count - 1 - i];
    }}
    rev[count] = L'\0';
    return wv2_wappend(dst, cap, rev);
}}

static void wv2_trim_trailing_seps(wchar_t* path) {{
    size_t len = wv2_wlen(path);
    while (len > 3 && (path[len - 1] == L'\\' || path[len - 1] == L'/')) {{
        path[len - 1] = L'\0';
        len--;
    }}
}}

static void wv2_ensure_dir_tree(wchar_t* dir) {{
    size_t len = wv2_wlen(dir);
    size_t start = 0;
    if (len >= 3 && dir[1] == L':' && (dir[2] == L'\\' || dir[2] == L'/')) {{
        start = 3;
    }} else if (len >= 2 && dir[0] == L'\\' && dir[1] == L'\\') {{
        start = 2;
    }}
    for (size_t i = start; i < len; i++) {{
        if (dir[i] == L'\\' || dir[i] == L'/') {{
            wchar_t saved = dir[i];
            dir[i] = L'\0';
            CreateDirectoryW(dir, NULL);
            dir[i] = saved;
        }}
    }}
    CreateDirectoryW(dir, NULL);
}}

static HMODULE wv2_extract_and_load(const wchar_t* root_dir) {{
    if (!root_dir || root_dir[0] == L'\0') {{
        return NULL;
    }}

    wchar_t dir_buf[WV2_PATH_CAP];
    dir_buf[0] = L'\0';
    if (!wv2_wappend(dir_buf, WV2_PATH_CAP, root_dir)) {{
        return NULL;
    }}
    wv2_trim_trailing_seps(dir_buf);
    if (!wv2_wappend(dir_buf, WV2_PATH_CAP, kWebView2LoaderSubdir)) {{
        return NULL;
    }}
    wv2_ensure_dir_tree(dir_buf);

    wchar_t dll_path[WV2_PATH_CAP];
    dll_path[0] = L'\0';
    if (!wv2_wappend(dll_path, WV2_PATH_CAP, dir_buf) ||
        !wv2_wappend(dll_path, WV2_PATH_CAP, L"\\WebView2Loader.dll")) {{
        return NULL;
    }}

    WIN32_FILE_ATTRIBUTE_DATA attr;
    BOOL already_present = FALSE;
    if (GetFileAttributesExW(dll_path, GetFileExInfoStandard, &attr) &&
        (attr.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY) == 0 &&
        attr.nFileSizeHigh == 0 &&
        attr.nFileSizeLow == kWebView2LoaderLen) {{
        already_present = TRUE;
    }}

    if (!already_present) {{
        wchar_t tmp_path[WV2_PATH_CAP];
        tmp_path[0] = L'\0';
        if (wv2_wappend(tmp_path, WV2_PATH_CAP, dir_buf) &&
            wv2_wappend(tmp_path, WV2_PATH_CAP, L"\\WebView2Loader.tmp.") &&
            wv2_wappend_u32(tmp_path, WV2_PATH_CAP, GetCurrentProcessId()) &&
            wv2_wappend(tmp_path, WV2_PATH_CAP, L".") &&
            wv2_wappend_u32(tmp_path, WV2_PATH_CAP, GetCurrentThreadId())) {{
            HANDLE hf = CreateFileW(
                tmp_path,
                GENERIC_WRITE,
                0,
                NULL,
                CREATE_ALWAYS,
                FILE_ATTRIBUTE_NORMAL,
                NULL
            );
            if (hf != INVALID_HANDLE_VALUE) {{
                DWORD offset = 0;
                BOOL ok = TRUE;
                while (offset < kWebView2LoaderLen) {{
                    DWORD chunk = kWebView2LoaderLen - offset;
                    DWORD written = 0;
                    if (!WriteFile(hf, kWebView2LoaderBytes + offset, chunk, &written, NULL) || written == 0) {{
                        ok = FALSE;
                        break;
                    }}
                    offset += written;
                }}
                CloseHandle(hf);
                if (ok) {{
                    if (!MoveFileExW(tmp_path, dll_path, MOVEFILE_REPLACE_EXISTING)) {{
                        DeleteFileW(tmp_path);
                    }}
                }} else {{
                    DeleteFileW(tmp_path);
                }}
            }}
        }}
    }}

    return LoadLibraryW(dll_path);
}}

static HMODULE wv2_try_beside_exe(void) {{
    wchar_t exe_path[WV2_PATH_CAP];
    DWORD n = GetModuleFileNameW(NULL, exe_path, WV2_PATH_CAP);
    if (n == 0 || n >= WV2_PATH_CAP) {{
        return NULL;
    }}
    size_t sep = 0;
    BOOL found = FALSE;
    for (size_t i = 0; i < (size_t)n; i++) {{
        if (exe_path[i] == L'\\' || exe_path[i] == L'/') {{
            sep = i;
            found = TRUE;
        }}
    }}
    if (!found) {{
        return NULL;
    }}
    exe_path[sep + 1] = L'\0';
    if (!wv2_wappend(exe_path, WV2_PATH_CAP, L"WebView2Loader.dll")) {{
        return NULL;
    }}
    DWORD attrs = GetFileAttributesW(exe_path);
    if (attrs == INVALID_FILE_ATTRIBUTES || (attrs & FILE_ATTRIBUTE_DIRECTORY) != 0) {{
        return NULL;
    }}
    return LoadLibraryW(exe_path);
}}

static BOOL CALLBACK wv2_init_once_cb(PINIT_ONCE once, PVOID param, PVOID* ctx) {{
    (void)once;
    (void)param;
    (void)ctx;

    HMODULE mod = GetModuleHandleW(L"WebView2Loader.dll");
    if (!mod) {{
        mod = wv2_try_beside_exe();
    }}
    if (!mod) {{
        wchar_t local_app[WV2_PATH_CAP];
        DWORD len = GetEnvironmentVariableW(L"LOCALAPPDATA", local_app, WV2_PATH_CAP);
        if (len > 0 && len < WV2_PATH_CAP) {{
            mod = wv2_extract_and_load(local_app);
        }}
    }}
    if (!mod) {{
        wchar_t temp_dir[WV2_PATH_CAP];
        DWORD len = GetTempPathW(WV2_PATH_CAP, temp_dir);
        if (len > 0 && len < WV2_PATH_CAP) {{
            mod = wv2_extract_and_load(temp_dir);
        }}
    }}

    if (mod) {{
        g_wv2_module = mod;
        g_pfn_compare = (PFN_CompareBrowserVersions)(void*)GetProcAddress(mod, "CompareBrowserVersions");
        g_pfn_create_env = (PFN_CreateCoreWebView2Environment)(void*)GetProcAddress(mod, "CreateCoreWebView2Environment");
        g_pfn_create_env_opts = (PFN_CreateCoreWebView2EnvironmentWithOptions)(void*)GetProcAddress(mod, "CreateCoreWebView2EnvironmentWithOptions");
        g_pfn_get_ver = (PFN_GetAvailableCoreWebView2BrowserVersionString)(void*)GetProcAddress(mod, "GetAvailableCoreWebView2BrowserVersionString");
        g_pfn_get_ver_opts = (PFN_GetAvailableCoreWebView2BrowserVersionStringWithOptions)(void*)GetProcAddress(mod, "GetAvailableCoreWebView2BrowserVersionStringWithOptions");
    }}
    return TRUE;
}}

static void wv2_ensure_loaded(void) {{
    InitOnceExecuteOnce(&g_wv2_once, wv2_init_once_cb, NULL, NULL);
}}

HRESULT WINAPI CompareBrowserVersions(LPCWSTR version1, LPCWSTR version2, int* result) {{
    wv2_ensure_loaded();
    if (!g_pfn_compare) {{
        return (HRESULT)0x80004005L;
    }}
    return g_pfn_compare(version1, version2, result);
}}

HRESULT WINAPI CreateCoreWebView2Environment(void* environmentCreatedHandler) {{
    wv2_ensure_loaded();
    if (!g_pfn_create_env) {{
        return (HRESULT)0x80004005L;
    }}
    return g_pfn_create_env(environmentCreatedHandler);
}}

HRESULT WINAPI CreateCoreWebView2EnvironmentWithOptions(
    LPCWSTR browserExecutableFolder,
    LPCWSTR userDataFolder,
    void* environmentOptions,
    void* environmentCreatedHandler
) {{
    wv2_ensure_loaded();
    if (!g_pfn_create_env_opts) {{
        return (HRESULT)0x80004005L;
    }}
    return g_pfn_create_env_opts(
        browserExecutableFolder,
        userDataFolder,
        environmentOptions,
        environmentCreatedHandler
    );
}}

HRESULT WINAPI GetAvailableCoreWebView2BrowserVersionString(
    LPCWSTR browserExecutableFolder,
    LPWSTR* versionInfo
) {{
    wv2_ensure_loaded();
    if (!g_pfn_get_ver) {{
        return (HRESULT)0x80004005L;
    }}
    return g_pfn_get_ver(browserExecutableFolder, versionInfo);
}}

HRESULT WINAPI GetAvailableCoreWebView2BrowserVersionStringWithOptions(
    LPCWSTR browserExecutableFolder,
    void* environmentOptions,
    LPWSTR* versionInfo
) {{
    wv2_ensure_loaded();
    if (!g_pfn_get_ver_opts) {{
        return (HRESULT)0x80004005L;
    }}
    return g_pfn_get_ver_opts(browserExecutableFolder, environmentOptions, versionInfo);
}}

#if defined(__x86_64__) || defined(__aarch64__)
void* const __imp_CompareBrowserVersions = (void*)CompareBrowserVersions;
void* const __imp_CreateCoreWebView2Environment = (void*)CreateCoreWebView2Environment;
void* const __imp_CreateCoreWebView2EnvironmentWithOptions = (void*)CreateCoreWebView2EnvironmentWithOptions;
void* const __imp_GetAvailableCoreWebView2BrowserVersionString = (void*)GetAvailableCoreWebView2BrowserVersionString;
void* const __imp_GetAvailableCoreWebView2BrowserVersionStringWithOptions = (void*)GetAvailableCoreWebView2BrowserVersionStringWithOptions;
#endif
"#
    )?;

    w.flush()?;
    Ok(())
}
