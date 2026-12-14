import assert from "node:assert/strict";
import { spawn, execFileSync } from "node:child_process";
import fs from "node:fs";
import net from "node:net";
import os from "node:os";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const ROOT = path.resolve(__dirname, "..");

function logStep(msg) {
  console.log(`[standalone-desktop] ${msg}`);
}

function getFreePort() {
  return new Promise((resolve, reject) => {
    const srv = net.createServer();
    srv.unref();
    srv.on("error", reject);
    srv.listen(0, "127.0.0.1", () => {
      const addr = srv.address();
      const port = typeof addr === "object" && addr ? addr.port : 0;
      srv.close(() => resolve(port));
    });
  });
}

function findObjdump() {
  if (process.env.OBJDUMP && fs.existsSync(process.env.OBJDUMP)) {
    return process.env.OBJDUMP;
  }
  const sysDrive = process.env.SystemDrive || "C:";
  const candidates = [
    path.join(sysDrive, "msys64", "mingw64", "bin", "objdump.exe"),
    path.join(sysDrive, "msys64", "ucrt64", "bin", "objdump.exe"),
  ];
  for (const c of candidates) {
    if (fs.existsSync(c)) return c;
  }
  try {
    execFileSync("objdump", ["--version"], { stdio: "ignore" });
    return "objdump";
  } catch {
    return null;
  }
}

async function waitForHealth(baseUrl, proc, timeoutMs = 20000) {
  const start = Date.now();
  while (Date.now() - start < timeoutMs) {
    if (proc.exitCode !== null) {
      throw new Error(`vectocode-desktop exited prematurely with code ${proc.exitCode}`);
    }
    try {
      const res = await fetch(`${baseUrl}/api/health`);
      if (res.ok) return await res.json();
    } catch {
      // retry
    }
    await new Promise((r) => setTimeout(r, 250));
  }
  throw new Error(`Standalone vectocode-desktop did not become healthy at ${baseUrl} within ${timeoutMs}ms`);
}

function killProcessTree(proc) {
  if (!proc || !proc.pid) return;
  if (process.platform === "win32") {
    try {
      execFileSync("taskkill", ["/PID", String(proc.pid), "/T", "/F"], { stdio: "ignore" });
      return;
    } catch {
      // fall through
    }
  }
  try {
    proc.kill("SIGKILL");
  } catch {
    // ignore
  }
}

function collectObjdumpMatches(objdump, deskPath, pattern) {
  return new Promise((resolve, reject) => {
    const child = spawn(objdump, ["-p", deskPath], {
      stdio: ["ignore", "pipe", "pipe"],
    });
    const matches = [];
    let pending = "";
    let stderr = "";
    child.stdout.setEncoding("utf8");
    child.stdout.on("data", (chunk) => {
      pending += chunk;
      const lines = pending.split(/\r?\n/);
      pending = lines.pop() ?? "";
      for (const line of lines) {
        if (pattern.test(line)) matches.push(line);
      }
    });
    child.stderr.setEncoding("utf8");
    child.stderr.on("data", (chunk) => {
      if (stderr.length < 8192) stderr += chunk;
    });
    child.on("error", reject);
    child.on("close", (code) => {
      if (pending && pattern.test(pending)) matches.push(pending);
      if (code !== 0) {
        reject(new Error(`objdump -p exited with code ${code}: ${stderr.trim()}`));
        return;
      }
      resolve(matches);
    });
  });
}

export async function runStandaloneDesktopCheck() {
  const exeName = process.platform === "win32" ? "vectocode-desktop.exe" : "vectocode-desktop";
  const deskPath = process.env.VECTOCODE_DESKTOP_BIN || path.join(ROOT, "target", "release", exeName);
  assert.ok(fs.existsSync(deskPath), `Missing release desktop binary: ${deskPath}`);

  const stat = fs.statSync(deskPath);
  const deskMb = (stat.size / (1024 * 1024)).toFixed(2);
  logStep(`Found release desktop binary: ${deskMb} MB (${stat.size} bytes)`);

  // 1. Verify objdump -p shows 0 WebView2Loader.dll import lines on Windows
  if (process.platform === "win32") {
    const objdump = findObjdump();
    assert.ok(objdump, "objdump.exe not found on host; set OBJDUMP or install mingw64 objdump");
    const wv2Imports = await collectObjdumpMatches(objdump, deskPath, /webview2loader\.dll/i);
    assert.equal(
      wv2Imports.length,
      0,
      `vectocode-desktop.exe still imports WebView2Loader.dll in PE headers:\n${wv2Imports.join("\n")}`
    );
    logStep("PE import check passed: 0 WebView2Loader.dll references in objdump -p.");
  }

  // 2. Copy ONLY vectocode-desktop.exe into an empty temp dir (no DLLs, no ui/ folder)
  const tempRoot = fs.mkdtempSync(path.join(os.tmpdir(), "vectocode-standalone-"));
  const isolatedDir = path.join(tempRoot, "isolated-app");
  const dataDir = path.join(tempRoot, "data");
  const localAppDataDir = path.join(tempRoot, "localappdata");
  const wv2UserDataDir = path.join(tempRoot, "wv2-userdata");
  fs.mkdirSync(isolatedDir, { recursive: true });
  fs.mkdirSync(dataDir, { recursive: true });
  fs.mkdirSync(localAppDataDir, { recursive: true });
  fs.mkdirSync(wv2UserDataDir, { recursive: true });

  const copiedExe = path.join(isolatedDir, exeName);
  fs.copyFileSync(deskPath, copiedExe);
  assert.deepEqual(
    fs.readdirSync(isolatedDir),
    [exeName],
    "Isolated directory must contain ONLY the single desktop executable"
  );

  const port = await getFreePort();
  const baseUrl = `http://127.0.0.1:${port}`;
  let exited = false;
  let exitCode = null;
  let exitSignal = null;

  const proc = spawn(copiedExe, [], {
    cwd: isolatedDir,
    env: {
      ...process.env,
      VECTOCODE_PORT: String(port),
      VECTOCODE_DATA_DIR: dataDir,
      LOCALAPPDATA: localAppDataDir,
      WEBVIEW2_USER_DATA_FOLDER: wv2UserDataDir,
      VECTOCODE_TEST_ADAPTER: "1",
    },
    stdio: "ignore",
  });

  proc.once("exit", (code, signal) => {
    exited = true;
    exitCode = code;
    exitSignal = signal;
  });

  try {
    // 3. Assert health 200 OK, process stays alive, and real embedded UI is served
    const health = await waitForHealth(baseUrl, proc);
    assert.equal(health.ok, true, `Unexpected /api/health payload: ${JSON.stringify(health)}`);

    // Give WebView2 startup a moment to ensure no delayed loader failure crashes the app
    await new Promise((r) => setTimeout(r, 1500));
    assert.equal(
      exited,
      false,
      `Standalone vectocode-desktop exited after startup (code=${exitCode}, signal=${exitSignal})`
    );

    const rootRes = await fetch(`${baseUrl}/`);
    assert.equal(rootRes.status, 200, `GET / returned ${rootRes.status}`);
    const html = await rootRes.text();
    assert.ok(html.includes("VectoCode"), "GET / HTML must contain 'VectoCode'");
    assert.ok(
      !/ui\/dist not found|placeholder|UI bundle missing/i.test(html),
      `GET / served placeholder instead of embedded built UI: ${html.slice(0, 300)}`
    );

    const scriptMatches = [...html.matchAll(/<script[^>]+src=["']([^"']+)["']/gi)].map((m) => m[1]);
    const cssMatches = [
      ...html.matchAll(/<link[^>]+rel=["']stylesheet["'][^>]+href=["']([^"']+)["']/gi),
      ...html.matchAll(/<link[^>]+href=["']([^"']+)["'][^>]+rel=["']stylesheet["']/gi),
    ].map((m) => m[1]);
    const jsAssets = [...new Set(scriptMatches)];
    const cssAssets = [...new Set(cssMatches)];

    assert.ok(jsAssets.length >= 1, `Expected built JS asset link in GET / HTML:\n${html}`);
    assert.ok(cssAssets.length >= 1, `Expected built CSS asset link in GET / HTML:\n${html}`);

    for (const assetPath of [...jsAssets, ...cssAssets]) {
      const assetUrl = new URL(assetPath, baseUrl).toString();
      const assetRes = await fetch(assetUrl);
      assert.equal(assetRes.status, 200, `Embedded asset ${assetPath} returned ${assetRes.status}`);
      const body = await assetRes.text();
      assert.ok(body.length > 100, `Embedded asset ${assetPath} unexpectedly small (${body.length} bytes)`);
    }

    assert.equal(
      exited,
      false,
      `Standalone vectocode-desktop exited during asset verification (code=${exitCode}, signal=${exitSignal})`
    );
    logStep(
      `Standalone launch OK at ${baseUrl}: alive=true, /api/health=200, / HTML=200, assets=${jsAssets.length} JS + ${cssAssets.length} CSS (200 OK).`
    );
    return { deskMb, deskBytes: stat.size, jsCount: jsAssets.length, cssCount: cssAssets.length };
  } finally {
    killProcessTree(proc);
    await new Promise((r) => setTimeout(r, 400));
    fs.rmSync(tempRoot, { recursive: true, force: true, maxRetries: 6, retryDelay: 250 });
  }
}

const isEntry =
  process.argv[1] && import.meta.url === pathToFileURL(path.resolve(process.argv[1])).href;

if (isEntry) {
  runStandaloneDesktopCheck()
    .then((info) => {
      logStep(`STANDALONE DESKTOP CHECK PASSED (${info.deskMb} MB / ${info.deskBytes} bytes).`);
    })
    .catch((err) => {
      console.error(`[standalone-desktop] FAILED: ${err.stack || err.message}`);
      process.exit(1);
    });
}
