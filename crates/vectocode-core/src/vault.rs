use base64::{Engine as _, engine::general_purpose::STANDARD as B64};
use chacha20poly1305::{
    KeyInit, XChaCha20Poly1305, XNonce,
    aead::{Aead, OsRng},
};
use chrono::Utc;
use rand_core::RngCore;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, RwLock};
use thiserror::Error;

const KEYRING_SERVICE: &str = "vectocode-vault";
pub const MASKED_PLACEHOLDER: &str = "***";

#[derive(Debug, Error)]
pub enum VaultError {
    #[error("invalid secret key name: {0}")]
    InvalidKey(String),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("serialization error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("vault backend error: {0}")]
    Backend(String),
}

pub type VaultResult<T> = Result<T, VaultError>;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SecretMetadata {
    pub name: String,
    pub scope: String,
    pub project_id: Option<String>,
    pub set: bool,
    pub updated_at: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct VaultIndex {
    entries: BTreeMap<String, SecretIndexEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct SecretIndexEntry {
    name: String,
    scope: String,
    project_id: Option<String>,
    updated_at: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct EncryptedVaultFile {
    items: BTreeMap<String, String>,
}

/// Secret vault backed by OS Keychain (`keyring`), with an XChaCha20Poly1305 encrypted
/// file backend when `VECTOCODE_DATA_DIR` is overridden or in isolated tests so tests
/// never touch the user's real OS Credential Manager.
/// NEVER stores plaintext secrets in `.env` or settings JSON, and NEVER returns plaintext
/// values from GET APIs.
#[derive(Clone)]
pub struct SecretVault {
    data_dir: PathBuf,
    use_file_fallback: bool,
    masker: SecretMasker,
    lock: Arc<RwLock<()>>,
}

impl SecretVault {
    pub fn new(data_dir: PathBuf, force_file_fallback: bool) -> Self {
        let env_isolated = std::env::var("VECTOCODE_DATA_DIR")
            .ok()
            .is_some_and(|v| !v.trim().is_empty());
        let use_file_fallback = force_file_fallback
            || env_isolated
            || crate::adapters::is_test_adapter_mode()
            || cfg!(test);
        let vault = Self {
            data_dir,
            use_file_fallback,
            masker: SecretMasker::new(),
            lock: Arc::new(RwLock::new(())),
        };
        vault.refresh_masker();
        vault
    }

    pub fn masker(&self) -> SecretMasker {
        self.masker.clone()
    }

    pub fn validate_name(name: &str) -> VaultResult<String> {
        let k = name.trim();
        if k.is_empty()
            || k.len() > 128
            || !k
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
        {
            return Err(VaultError::InvalidKey(name.to_string()));
        }
        Ok(k.to_string())
    }

    fn storage_key(name: &str, scope: &str, project_id: Option<&str>) -> String {
        match (scope, project_id) {
            ("project" | "local", Some(pid)) if !pid.trim().is_empty() => {
                format!("{scope}:{pid}:{name}")
            }
            _ => format!("global::{name}"),
        }
    }

    pub fn set_secret(
        &self,
        name: &str,
        value: &str,
        scope: Option<&str>,
        project_id: Option<&str>,
    ) -> VaultResult<SecretMetadata> {
        let name = Self::validate_name(name)?;
        if value.is_empty() {
            return Err(VaultError::Backend("Secret value cannot be empty.".into()));
        }
        let scope_str = match scope.unwrap_or("global") {
            "project" => "project",
            "local" => "local",
            _ => "global",
        };
        let pid = project_id
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let skey = Self::storage_key(&name, scope_str, pid.as_deref());

        let _guard = self.lock.write().unwrap_or_else(|e| e.into_inner());
        std::fs::create_dir_all(&self.data_dir)?;

        if self.use_file_fallback {
            self.file_set(&skey, value)?;
        } else {
            let stored_in_keyring = keyring::Entry::new(KEYRING_SERVICE, &skey)
                .and_then(|entry| {
                    entry.set_password(value)?;
                    let read_back = entry.get_password()?;
                    Ok(read_back == value)
                })
                .unwrap_or(false);
            if !stored_in_keyring {
                self.file_set(&skey, value)?;
            }
        }

        let mut idx = self.load_index()?;
        let now = Utc::now().to_rfc3339();
        let entry = SecretIndexEntry {
            name: name.clone(),
            scope: scope_str.to_string(),
            project_id: pid.clone(),
            updated_at: now.clone(),
        };
        idx.entries.insert(skey, entry);
        self.save_index(&idx)?;
        drop(_guard);

        self.masker.add_secret(value);

        Ok(SecretMetadata {
            name,
            scope: scope_str.to_string(),
            project_id: pid,
            set: true,
            updated_at: now,
        })
    }

    pub fn delete_secret(&self, name: &str, project_id: Option<&str>) -> VaultResult<bool> {
        self.delete_secret_scoped(name, None, project_id)
    }

    pub fn delete_secret_scoped(
        &self,
        name: &str,
        scope: Option<&str>,
        project_id: Option<&str>,
    ) -> VaultResult<bool> {
        let name = Self::validate_name(name)?;
        let _guard = self.lock.write().unwrap_or_else(|e| e.into_inner());
        let mut idx = self.load_index()?;
        let pid_clean = project_id.map(str::trim).filter(|s| !s.is_empty());
        let scope_clean = scope
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_ascii_lowercase);

        let matching_keys: Vec<String> = idx
            .entries
            .iter()
            .filter(|(_, e)| {
                if e.name != name {
                    return false;
                }
                match scope_clean.as_deref() {
                    Some("global") => e.scope == "global",
                    Some(sc @ ("project" | "local")) => {
                        e.scope == sc
                            && match pid_clean {
                                Some(pid) => e.project_id.as_deref() == Some(pid),
                                None => true,
                            }
                    }
                    Some(other) => e.scope == other,
                    None => match pid_clean {
                        Some(pid) => e.project_id.as_deref() == Some(pid),
                        None => true,
                    },
                }
            })
            .map(|(k, _)| k.clone())
            .collect();

        let mut removed = false;
        for skey in matching_keys {
            if idx.entries.remove(&skey).is_some() {
                removed = true;
            }
            if !self.use_file_fallback
                && let Ok(entry) = keyring::Entry::new(KEYRING_SERVICE, &skey)
            {
                let _ = entry.delete_credential();
            }
            let _ = self.file_delete(&skey);
        }
        self.save_index(&idx)?;
        drop(_guard);

        self.refresh_masker();
        Ok(removed)
    }

    /// Lists secret metadata only — NEVER returns plaintext values.
    pub fn list_secrets(&self, project_id: Option<&str>) -> VaultResult<Vec<SecretMetadata>> {
        let _guard = self.lock.read().unwrap_or_else(|e| e.into_inner());
        let idx = self.load_index()?;
        let pid_clean = project_id.map(str::trim).filter(|s| !s.is_empty());
        Ok(idx
            .entries
            .into_values()
            .filter(|e| match pid_clean {
                Some(pid) => e.scope == "global" || e.project_id.as_deref() == Some(pid),
                None => true,
            })
            .map(|e| SecretMetadata {
                name: e.name,
                scope: e.scope,
                project_id: e.project_id,
                set: true,
                updated_at: e.updated_at,
            })
            .collect())
    }

    /// Internal runtime-only retrieval for injecting into child process env / outbound HTTP.
    pub fn get_runtime_secret(
        &self,
        name: &str,
        project_id: Option<&str>,
    ) -> VaultResult<Option<String>> {
        self.get_runtime_secret_scoped(name, None, project_id)
    }

    /// Runtime-only retrieval optionally restricted to an explicit scope (`global`, `project`, `local`).
    pub fn get_runtime_secret_scoped(
        &self,
        name: &str,
        scope: Option<&str>,
        project_id: Option<&str>,
    ) -> VaultResult<Option<String>> {
        let name = Self::validate_name(name)?;
        let _guard = self.lock.read().unwrap_or_else(|e| e.into_inner());
        let idx = self.load_index()?;
        let pid_clean = project_id.map(str::trim).filter(|s| !s.is_empty());
        let scope_clean = scope
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_ascii_lowercase);

        let candidates = match scope_clean.as_deref() {
            Some("global") => vec![Self::storage_key(&name, "global", None)],
            Some("project") => match pid_clean {
                Some(pid) => vec![Self::storage_key(&name, "project", Some(pid))],
                None => Vec::new(),
            },
            Some("local") => match pid_clean {
                Some(pid) => vec![Self::storage_key(&name, "local", Some(pid))],
                None => Vec::new(),
            },
            Some(_) => Vec::new(),
            None => {
                if let Some(pid) = pid_clean {
                    vec![
                        Self::storage_key(&name, "local", Some(pid)),
                        Self::storage_key(&name, "project", Some(pid)),
                        Self::storage_key(&name, "global", None),
                    ]
                } else {
                    vec![Self::storage_key(&name, "global", None)]
                }
            }
        };
        for skey in candidates {
            if !idx.entries.contains_key(&skey) {
                continue;
            }
            if let Some(val) = self.read_raw_locked(&skey)? {
                return Ok(Some(val));
            }
        }
        Ok(None)
    }

    /// Looks up a secret by name across global, project, and local scopes (preferring global,
    /// then the most recently updated scoped entry). Case-insensitive fallback if needed.
    pub fn get_runtime_secret_any_scope(&self, name: &str) -> VaultResult<Option<String>> {
        if let Some(v) = self.get_runtime_secret(name, None)? {
            return Ok(Some(v));
        }
        let target = Self::validate_name(name)?;
        let _guard = self.lock.read().unwrap_or_else(|e| e.into_inner());
        let idx = self.load_index()?;
        let mut matches: Vec<(&String, &SecretIndexEntry)> = idx
            .entries
            .iter()
            .filter(|(_, e)| e.name.eq_ignore_ascii_case(&target))
            .collect();
        matches.sort_by(|(_, a), (_, b)| {
            let rank = |s: &str| match s {
                "global" => 0u8,
                "local" => 1u8,
                _ => 2u8,
            };
            rank(&a.scope)
                .cmp(&rank(&b.scope))
                .then_with(|| b.updated_at.cmp(&a.updated_at))
        });
        for (skey, _) in matches {
            if let Some(val) = self.read_raw_locked(skey)? {
                return Ok(Some(val));
            }
        }
        Ok(None)
    }

    pub fn runtime_env_map(&self, project_id: Option<&str>) -> Vec<(String, String)> {
        let Ok(metas) = self.list_secrets(project_id) else {
            return Vec::new();
        };
        let mut by_name: BTreeMap<String, String> = BTreeMap::new();
        for m in metas {
            if let Ok(Some(val)) = self.get_runtime_secret(&m.name, project_id) {
                by_name.insert(m.name, val);
            }
        }
        by_name.into_iter().collect()
    }

    /// Internal subsystem secret storage (e.g. GitHub App/OAuth blobs): encrypted in the OS keychain
    /// or XChaCha20Poly1305 vault, excluded from user-visible `list_secrets()`.
    pub fn set_internal_secret(&self, key: &str, value: &str) -> VaultResult<()> {
        let name = Self::validate_name(key)?;
        if value.is_empty() {
            return Err(VaultError::Backend("Secret value cannot be empty.".into()));
        }
        let skey = format!("internal::{name}");
        let _guard = self.lock.write().unwrap_or_else(|e| e.into_inner());
        std::fs::create_dir_all(&self.data_dir)?;
        if self.use_file_fallback {
            self.file_set(&skey, value)?;
        } else {
            let stored_in_keyring = keyring::Entry::new(KEYRING_SERVICE, &skey)
                .and_then(|entry| {
                    entry.set_password(value)?;
                    let read_back = entry.get_password()?;
                    Ok(read_back == value)
                })
                .unwrap_or(false);
            if !stored_in_keyring {
                self.file_set(&skey, value)?;
            }
        }
        drop(_guard);
        self.masker.add_secret(value);
        Ok(())
    }

    pub fn get_internal_secret(&self, key: &str) -> VaultResult<Option<String>> {
        let name = Self::validate_name(key)?;
        let skey = format!("internal::{name}");
        let _guard = self.lock.read().unwrap_or_else(|e| e.into_inner());
        self.read_raw_locked(&skey)
    }

    pub fn delete_internal_secret(&self, key: &str) -> VaultResult<bool> {
        let name = Self::validate_name(key)?;
        let skey = format!("internal::{name}");
        let _guard = self.lock.write().unwrap_or_else(|e| e.into_inner());
        let existed = self.read_raw_locked(&skey)?.is_some();
        if !self.use_file_fallback
            && let Ok(entry) = keyring::Entry::new(KEYRING_SERVICE, &skey)
        {
            let _ = entry.delete_credential();
        }
        let _ = self.file_delete(&skey);
        Ok(existed)
    }

    pub fn backend_kind(&self) -> &'static str {
        if self.use_file_fallback {
            "encrypted-file-fallback"
        } else {
            "os-keychain"
        }
    }

    pub fn refresh_masker(&self) {
        let _guard = self.lock.read().unwrap_or_else(|e| e.into_inner());
        let mut vals = Vec::new();
        if let Ok(idx) = self.load_index() {
            for skey in idx.entries.keys() {
                if let Ok(Some(v)) = self.read_raw_locked(skey) {
                    vals.push(v);
                }
            }
        }
        drop(_guard);
        self.masker.replace_secrets(vals);
    }

    fn read_raw_locked(&self, skey: &str) -> VaultResult<Option<String>> {
        if self.use_file_fallback {
            return self.file_get(skey);
        }
        if let Ok(entry) = keyring::Entry::new(KEYRING_SERVICE, skey)
            && let Ok(val) = entry.get_password()
        {
            return Ok(Some(val));
        }
        self.file_get(skey)
    }

    fn index_path(&self) -> PathBuf {
        self.data_dir.join("vault-index.json")
    }

    fn enc_path(&self) -> PathBuf {
        self.data_dir.join("vault.enc")
    }

    fn key_path(&self) -> PathBuf {
        self.data_dir.join("vault.key")
    }

    fn load_index(&self) -> VaultResult<VaultIndex> {
        let p = self.index_path();
        if !p.exists() {
            return Ok(VaultIndex::default());
        }
        let raw = std::fs::read_to_string(&p)?;
        if raw.trim().is_empty() {
            return Ok(VaultIndex::default());
        }
        serde_json::from_str(&raw)
            .map_err(|e| VaultError::Backend(format!("corrupt vault index ({}): {e}", p.display())))
    }

    fn save_index(&self, idx: &VaultIndex) -> VaultResult<()> {
        std::fs::create_dir_all(&self.data_dir)?;
        let body = serde_json::to_string_pretty(idx)?;
        std::fs::write(self.index_path(), body)?;
        Ok(())
    }

    fn load_or_create_master_key(&self) -> VaultResult<[u8; 32]> {
        std::fs::create_dir_all(&self.data_dir)?;
        let kp = self.key_path();
        if kp.exists() {
            let raw = std::fs::read_to_string(&kp)?;
            if !raw.trim().is_empty() {
                let bytes = B64
                    .decode(raw.trim())
                    .map_err(|e| VaultError::Backend(format!("corrupt vault key: {e}")))?;
                if bytes.len() != 32 {
                    return Err(VaultError::Backend(format!(
                        "corrupt vault key: expected 32 bytes, found {}",
                        bytes.len()
                    )));
                }
                let mut key = [0u8; 32];
                key.copy_from_slice(&bytes);
                return Ok(key);
            }
            if self.enc_path().metadata().is_ok_and(|m| m.len() > 0) {
                return Err(VaultError::Backend(
                    "vault.key is empty while vault.enc exists".into(),
                ));
            }
        }
        let mut key = [0u8; 32];
        OsRng.fill_bytes(&mut key);
        write_private_file(&kp, B64.encode(key).as_bytes())?;
        Ok(key)
    }

    fn file_set(&self, key: &str, value: &str) -> VaultResult<()> {
        let master = self.load_or_create_master_key()?;
        let cipher = XChaCha20Poly1305::new((&master).into());
        let mut nonce_bytes = [0u8; 24];
        OsRng.fill_bytes(&mut nonce_bytes);
        let nonce = XNonce::from_slice(&nonce_bytes);
        let ciphertext = cipher
            .encrypt(nonce, value.as_bytes())
            .map_err(|e| VaultError::Backend(format!("encrypt failed: {e}")))?;
        let mut combined = Vec::with_capacity(24 + ciphertext.len());
        combined.extend_from_slice(&nonce_bytes);
        combined.extend_from_slice(&ciphertext);

        let mut file = self.load_enc_file()?;
        file.items.insert(key.to_string(), B64.encode(combined));
        let body = serde_json::to_string_pretty(&file)?;
        write_private_file(&self.enc_path(), body.as_bytes())?;
        Ok(())
    }

    fn file_get(&self, key: &str) -> VaultResult<Option<String>> {
        let file = self.load_enc_file()?;
        let Some(encoded) = file.items.get(key) else {
            return Ok(None);
        };
        let master = self.load_or_create_master_key()?;
        let cipher = XChaCha20Poly1305::new((&master).into());
        let bytes = B64
            .decode(encoded)
            .map_err(|e| VaultError::Backend(format!("decode failed: {e}")))?;
        if bytes.len() < 25 {
            return Err(VaultError::Backend("corrupt ciphertext".into()));
        }
        let (nonce_bytes, ct) = bytes.split_at(24);
        let pt = cipher
            .decrypt(XNonce::from_slice(nonce_bytes), ct)
            .map_err(|e| VaultError::Backend(format!("decrypt failed: {e}")))?;
        let text = String::from_utf8(pt)
            .map_err(|e| VaultError::Backend(format!("utf8 decode failed: {e}")))?;
        Ok(Some(text))
    }

    fn file_delete(&self, key: &str) -> VaultResult<()> {
        if !self.enc_path().exists() {
            return Ok(());
        }
        let mut file = self.load_enc_file()?;
        file.items.remove(key);
        let body = serde_json::to_string_pretty(&file)?;
        write_private_file(&self.enc_path(), body.as_bytes())?;
        Ok(())
    }

    fn load_enc_file(&self) -> VaultResult<EncryptedVaultFile> {
        let p = self.enc_path();
        if !p.exists() {
            return Ok(EncryptedVaultFile::default());
        }
        let raw = std::fs::read_to_string(&p)?;
        if raw.trim().is_empty() {
            return Ok(EncryptedVaultFile::default());
        }
        serde_json::from_str(&raw).map_err(|e| {
            VaultError::Backend(format!("corrupt encrypted vault ({}): {e}", p.display()))
        })
    }
}

fn write_private_file(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(path)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        Ok(())
    }
    #[cfg(not(unix))]
    {
        std::fs::write(path, bytes)
    }
}

static BEARER_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)(Bearer\s+)[A-Za-z0-9._\-]{20,}").unwrap());

static TOKEN_PATTERNS: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    [
        r"sk-ant-[A-Za-z0-9_\-]{12,}",
        r"sk-proj-[A-Za-z0-9_\-]{12,}",
        r"sk-[A-Za-z0-9_\-]{20,}",
        r"gh[pousr]_[A-Za-z0-9_]{20,}",
        r"github_pat_[A-Za-z0-9_]{20,}",
        r"AIza[A-Za-z0-9_\-]{24,}",
        r"AKIA[0-9A-Z]{16}",
        r"xox[baprs]-[A-Za-z0-9\-]{12,}",
        r"eyJ[A-Za-z0-9_\-]{10,}\.[A-Za-z0-9_\-]{10,}\.[A-Za-z0-9_\-]{10,}",
    ]
    .into_iter()
    .filter_map(|p| Regex::new(p).ok())
    .collect()
});

/// Dynamically scrubs all active vault secret values AND common token/credential patterns
/// from terminal output, logs, diffs, and transcripts.
#[derive(Clone, Default)]
pub struct SecretMasker {
    secrets: Arc<RwLock<Vec<String>>>,
}

impl SecretMasker {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add_secret(&self, secret: &str) {
        let mut g = self.secrets.write().unwrap_or_else(|e| e.into_inner());
        push_secret_variants(&mut g, secret);
        g.sort_by_key(|s| std::cmp::Reverse(s.len()));
        g.dedup();
    }

    pub fn replace_secrets(&self, secrets: Vec<String>) {
        let mut expanded = Vec::new();
        for s in secrets {
            push_secret_variants(&mut expanded, &s);
        }
        expanded.sort_by_key(|s| std::cmp::Reverse(s.len()));
        expanded.dedup();
        *self.secrets.write().unwrap_or_else(|e| e.into_inner()) = expanded;
    }

    pub fn mask(&self, input: &str) -> String {
        if input.is_empty() {
            return String::new();
        }
        let mut out = input.to_string();
        let secrets = self.secrets.read().unwrap_or_else(|e| e.into_inner());
        for secret in secrets.iter() {
            if !secret.is_empty() && out.contains(secret.as_str()) {
                out = out.replace(secret.as_str(), MASKED_PLACEHOLDER);
            }
        }
        drop(secrets);
        if BEARER_RE.is_match(&out) {
            out = BEARER_RE
                .replace_all(&out, |caps: &regex::Captures| {
                    format!("{}{}", &caps[1], MASKED_PLACEHOLDER)
                })
                .into_owned();
        }
        for pat in TOKEN_PATTERNS.iter() {
            if pat.is_match(&out) {
                out = pat.replace_all(&out, MASKED_PLACEHOLDER).into_owned();
            }
        }
        out
    }

    pub fn mask_bytes(&self, bytes: &[u8]) -> Vec<u8> {
        let text = String::from_utf8_lossy(bytes);
        self.mask(&text).into_bytes()
    }
}

fn push_secret_variants(dst: &mut Vec<String>, secret: &str) {
    let trimmed = secret.trim();
    if trimmed.chars().count() >= 4 {
        dst.push(trimmed.to_string());
    }
    if secret.contains('\n') {
        for line in secret.lines() {
            let l = line.trim();
            if l.chars().count() >= 8 {
                dst.push(l.to_string());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vault_stores_encrypted_and_masks_values() {
        let dir = std::env::temp_dir().join(format!("vc-vault-test-{}", uuid::Uuid::new_v4()));
        let vault = SecretVault::new(dir.clone(), true);
        let secret_val = "super-secret-value-123";
        let meta = vault
            .set_secret("TEST_SECRET", secret_val, Some("global"), None)
            .unwrap();
        assert_eq!(meta.name, "TEST_SECRET");
        assert!(meta.set);

        for entry in std::fs::read_dir(&dir).unwrap().flatten() {
            let content = std::fs::read_to_string(entry.path()).unwrap_or_default();
            assert!(
                !content.contains(secret_val),
                "plaintext secret leaked in {:?}",
                entry.path()
            );
        }

        let listed = vault.list_secrets(None).unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].name, "TEST_SECRET");

        assert_eq!(
            vault
                .get_runtime_secret("TEST_SECRET", None)
                .unwrap()
                .as_deref(),
            Some(secret_val)
        );

        let proj_secret = "proj-only-gemini-key";
        vault
            .set_secret(
                "GEMINI_API_KEY",
                proj_secret,
                Some("project"),
                Some("proj_123"),
            )
            .unwrap();
        assert_eq!(
            vault.get_runtime_secret("GEMINI_API_KEY", None).unwrap(),
            None
        );
        assert_eq!(
            vault
                .get_runtime_secret_any_scope("GEMINI_API_KEY")
                .unwrap()
                .as_deref(),
            Some(proj_secret)
        );

        let masker = vault.masker();
        assert_eq!(masker.mask("Bearer super-secret-value-123"), "Bearer ***");
        let synthetic_tok = ["ghp", "_abcdefghijklmnopqrstuvwxyz1234"].concat();
        assert_eq!(masker.mask(&format!("token {synthetic_tok}")), "token ***");

        assert!(vault.delete_secret("TEST_SECRET", None).unwrap());
        assert_eq!(vault.get_runtime_secret("TEST_SECRET", None).unwrap(), None);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn scoped_vault_delete_and_runtime_lookup_do_not_collide() {
        let dir = std::env::temp_dir().join(format!("vc-vault-scope-{}", uuid::Uuid::new_v4()));
        let vault = SecretVault::new(dir.clone(), true);

        vault
            .set_secret("OPENAI_API_KEY", "sk-global-111", Some("global"), None)
            .unwrap();
        vault
            .set_secret(
                "OPENAI_API_KEY",
                "sk-proj-a-222",
                Some("project"),
                Some("proj_a"),
            )
            .unwrap();

        assert_eq!(
            vault
                .get_runtime_secret_scoped("OPENAI_API_KEY", Some("global"), Some("proj_a"))
                .unwrap()
                .as_deref(),
            Some("sk-global-111")
        );
        assert_eq!(
            vault
                .get_runtime_secret_scoped("OPENAI_API_KEY", Some("project"), Some("proj_a"))
                .unwrap()
                .as_deref(),
            Some("sk-proj-a-222")
        );

        // Deleting project-scoped key must NOT delete global key of same name.
        assert!(
            vault
                .delete_secret_scoped("OPENAI_API_KEY", Some("project"), Some("proj_a"))
                .unwrap()
        );
        assert_eq!(
            vault
                .get_runtime_secret_scoped("OPENAI_API_KEY", Some("project"), Some("proj_a"))
                .unwrap(),
            None
        );
        assert_eq!(
            vault
                .get_runtime_secret_scoped("OPENAI_API_KEY", Some("global"), None)
                .unwrap()
                .as_deref(),
            Some("sk-global-111")
        );

        // Deleting with Some("proj_b") must not touch global secret either.
        assert!(
            !vault
                .delete_secret("OPENAI_API_KEY", Some("proj_b"))
                .unwrap()
        );
        assert_eq!(
            vault
                .get_runtime_secret_scoped("OPENAI_API_KEY", Some("global"), None)
                .unwrap()
                .as_deref(),
            Some("sk-global-111")
        );

        // Re-add project secret and delete strictly global scope.
        vault
            .set_secret(
                "OPENAI_API_KEY",
                "sk-proj-a-333",
                Some("project"),
                Some("proj_a"),
            )
            .unwrap();
        assert!(
            vault
                .delete_secret_scoped("OPENAI_API_KEY", Some("global"), None)
                .unwrap()
        );
        assert_eq!(
            vault
                .get_runtime_secret_scoped("OPENAI_API_KEY", Some("global"), None)
                .unwrap(),
            None
        );
        assert_eq!(
            vault
                .get_runtime_secret_scoped("OPENAI_API_KEY", Some("project"), Some("proj_a"))
                .unwrap()
                .as_deref(),
            Some("sk-proj-a-333")
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_vault_files_return_errors_without_overwriting() {
        let dir1 = std::env::temp_dir().join(format!("vc-vault-bad-idx-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir1).unwrap();
        std::fs::write(dir1.join("vault-index.json"), "{not valid json").unwrap();
        let v1 = SecretVault::new(dir1.clone(), true);
        assert!(v1.list_secrets(None).is_err());
        assert!(
            v1.set_secret("KEY_A", "val_a", Some("global"), None)
                .is_err()
        );
        assert_eq!(
            std::fs::read_to_string(dir1.join("vault-index.json")).unwrap(),
            "{not valid json"
        );
        let _ = std::fs::remove_dir_all(&dir1);

        let dir2 = std::env::temp_dir().join(format!("vc-vault-bad-key-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir2).unwrap();
        std::fs::write(dir2.join("vault.key"), "AQID").unwrap(); // valid base64, wrong length (3 bytes)
        let v2 = SecretVault::new(dir2.clone(), true);
        assert!(
            v2.set_secret("KEY_B", "val_b", Some("global"), None)
                .is_err()
        );
        assert_eq!(
            std::fs::read_to_string(dir2.join("vault.key")).unwrap(),
            "AQID"
        );
        let _ = std::fs::remove_dir_all(&dir2);

        let dir3 = std::env::temp_dir().join(format!("vc-vault-bad-enc-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir3).unwrap();
        std::fs::write(dir3.join("vault.enc"), "{bad enc json").unwrap();
        let v3 = SecretVault::new(dir3.clone(), true);
        assert!(
            v3.set_secret("KEY_C", "val_c", Some("global"), None)
                .is_err()
        );
        assert_eq!(
            std::fs::read_to_string(dir3.join("vault.enc")).unwrap(),
            "{bad enc json"
        );
        let _ = std::fs::remove_dir_all(&dir3);
    }
}
