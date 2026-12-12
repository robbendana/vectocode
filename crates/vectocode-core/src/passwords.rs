//! Encrypted local Password Vault stored in its own `<data_dir>/passwords.sqlite` database.
//! Every entry (name, site, username, password, note) is sealed with XChaCha20-Poly1305 AEAD
//! bound to its row ID via AAD so ciphertexts cannot be relocated across rows.
//! Master key material lives inside OS Keychain / encrypted internal vault storage,
//! never in plaintext config files, logs, or regular settings endpoints.

use crate::db::now_ms;
use crate::vault::SecretVault;
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use chrono::{DateTime, Utc};
use rand_core::{OsRng, RngCore};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;
use thiserror::Error;
use url::Url;

const DB_FILE: &str = "passwords.sqlite";
const VAULT_KEY_NAME: &str = "passwords_master_key";
const FIELD_MAX: usize = 20_000;
const ROWS_MAX: usize = 20_000;

#[derive(Debug, Error)]
pub enum PasswordError {
    #[error("validation error: {0}")]
    Invalid(String),
    #[error("password entry not found: {0}")]
    NotFound(String),
    #[error("sqlite error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("vault error: {0}")]
    Vault(String),
}

pub type PasswordResult<T> = Result<T, PasswordError>;

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PasswordEntry {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub site: String,
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub password: String,
    #[serde(default)]
    pub note: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PasswordSummary {
    pub id: String,
    pub name: String,
    pub site: String,
    pub host: String,
    pub username: String,
    pub note: String,
    pub has_password: bool,
    pub source: String,
    pub reviewed: bool,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PasswordSecret {
    pub id: String,
    pub name: String,
    pub site: String,
    pub host: String,
    pub username: String,
    pub password: String,
    pub note: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PasswordInput {
    pub name: Option<String>,
    pub site: Option<String>,
    pub username: Option<String>,
    pub password: Option<String>,
    pub note: Option<String>,
    pub keep_password: Option<bool>,
    pub generate_password: Option<bool>,
    pub source: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PasswordStatus {
    pub unlocked: bool,
    pub count: usize,
    pub storage: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CsvImportResult {
    pub imported: usize,
    pub skipped: usize,
}

fn ts_to_iso(ms: i64) -> String {
    DateTime::<Utc>::from_timestamp_millis(ms)
        .map(|d| d.to_rfc3339())
        .unwrap_or_default()
}

pub fn db_path(data_dir: &Path) -> PathBuf {
    data_dir.join(DB_FILE)
}

static INIT_PASSWORD_DBS: OnceLock<Mutex<HashSet<PathBuf>>> = OnceLock::new();

fn open_db(data_dir: &Path) -> PasswordResult<Connection> {
    let path = db_path(data_dir);
    let cache_key = std::fs::canonicalize(data_dir)
        .unwrap_or_else(|_| data_dir.to_path_buf())
        .join(DB_FILE);
    let initialized = path.is_file()
        && INIT_PASSWORD_DBS
            .get_or_init(|| Mutex::new(HashSet::new()))
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .contains(&cache_key);
    if initialized {
        let conn = Connection::open(&path)?;
        conn.busy_timeout(Duration::from_millis(5000))?;
        return Ok(conn);
    }

    std::fs::create_dir_all(data_dir)?;
    let conn = Connection::open(&path)?;
    conn.execute_batch(
        "PRAGMA journal_mode = WAL;
         PRAGMA busy_timeout = 5000;
         CREATE TABLE IF NOT EXISTS entries (
             id TEXT PRIMARY KEY,
             blob BLOB NOT NULL,
             source TEXT NOT NULL DEFAULT 'you',
             reviewed INTEGER NOT NULL DEFAULT 1,
             created INTEGER NOT NULL,
             updated INTEGER NOT NULL
         );
         CREATE TABLE IF NOT EXISTS meta (
             k TEXT PRIMARY KEY,
             v BLOB NOT NULL
         );",
    )?;
    let cache_key = std::fs::canonicalize(data_dir)
        .unwrap_or_else(|_| data_dir.to_path_buf())
        .join(DB_FILE);
    INIT_PASSWORD_DBS
        .get_or_init(|| Mutex::new(HashSet::new()))
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(cache_key);
    Ok(conn)
}

fn derive_key(raw: &[u8]) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(b"vectocode-passwords-v1\0");
    h.update(raw);
    h.finalize().into()
}

fn load_or_create_key(vault: &SecretVault) -> PasswordResult<[u8; 32]> {
    if let Some(existing) = vault
        .get_internal_secret(VAULT_KEY_NAME)
        .map_err(|e| PasswordError::Vault(e.to_string()))?
    {
        let trimmed = existing.trim();
        if !trimmed.is_empty() {
            return Ok(derive_key(trimmed.as_bytes()));
        }
    }
    let mut raw = [0u8; 32];
    OsRng.fill_bytes(&mut raw);
    let hex: String = raw.iter().map(|b| format!("{b:02x}")).collect();
    vault
        .set_internal_secret(VAULT_KEY_NAME, &hex)
        .map_err(|e| PasswordError::Vault(e.to_string()))?;
    Ok(derive_key(hex.as_bytes()))
}

pub(crate) fn seal_entry(
    key: &[u8; 32],
    id: &str,
    entry: &PasswordEntry,
) -> PasswordResult<Vec<u8>> {
    let plain = serde_json::to_vec(entry).map_err(|e| PasswordError::Vault(e.to_string()))?;
    let mut nonce = [0u8; 24];
    OsRng.fill_bytes(&mut nonce);
    let cipher = XChaCha20Poly1305::new(key.into())
        .encrypt(
            XNonce::from_slice(&nonce),
            Payload {
                msg: &plain,
                aad: id.as_bytes(),
            },
        )
        .map_err(|e| PasswordError::Vault(format!("failed to seal password entry: {e}")))?;
    let mut out = Vec::with_capacity(1 + 24 + cipher.len());
    out.push(1u8);
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&cipher);
    Ok(out)
}

pub(crate) fn open_entry(key: &[u8; 32], id: &str, blob: &[u8]) -> Option<PasswordEntry> {
    if blob.len() < 25 || blob[0] != 1 {
        return None;
    }
    let plain = XChaCha20Poly1305::new(key.into())
        .decrypt(
            XNonce::from_slice(&blob[1..25]),
            Payload {
                msg: &blob[25..],
                aad: id.as_bytes(),
            },
        )
        .ok()?;
    serde_json::from_slice::<PasswordEntry>(&plain).ok()
}

pub fn generate_password(len: usize) -> String {
    const ALPHABET: &[u8] =
        b"ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz23456789!@#$%^&*-_=+";
    let n = len.clamp(12, 64);
    let mut buf = vec![0u8; n];
    OsRng.fill_bytes(&mut buf);
    buf.into_iter()
        .map(|b| ALPHABET[(b as usize) % ALPHABET.len()] as char)
        .collect()
}

/// Normalized lowercase host without leading `www.` or port.
pub fn host_of(site: &str) -> String {
    let s = site.trim();
    if s.is_empty() {
        return String::new();
    }
    let candidate = if s.contains("://") {
        s.to_string()
    } else {
        format!("https://{s}")
    };
    let raw_host = Url::parse(&candidate)
        .ok()
        .and_then(|u| u.host_str().map(str::to_string))
        .unwrap_or_else(|| {
            s.split(['/', '?', '#'])
                .next()
                .unwrap_or("")
                .split('@')
                .next_back()
                .unwrap_or("")
                .split(':')
                .next()
                .unwrap_or("")
                .to_string()
        });
    let lower = raw_host
        .trim()
        .trim_matches(['[', ']'])
        .to_ascii_lowercase();
    lower.strip_prefix("www.").unwrap_or(&lower).to_string()
}

fn is_multi_label_tld(host: &str) -> bool {
    matches!(
        host,
        "co.uk"
            | "org.uk"
            | "ac.uk"
            | "com.au"
            | "net.au"
            | "com.br"
            | "com.mx"
            | "co.jp"
            | "co.kr"
    )
}

/// Strict same-host or same-registrable-subdomain matching for credential autofill.
pub fn host_matches_url(entry_site: &str, page_url: &str) -> bool {
    let entry_host = host_of(entry_site);
    let page_host = host_of(page_url);
    if entry_host.is_empty() || page_host.is_empty() {
        return false;
    }
    if entry_host == page_host {
        return true;
    }
    let entry_parts = entry_host.split('.').count();
    let page_parts = page_host.split('.').count();
    if entry_parts < 2
        || page_parts < 2
        || is_multi_label_tld(&entry_host)
        || is_multi_label_tld(&page_host)
    {
        return false;
    }
    page_host.ends_with(&format!(".{entry_host}")) || entry_host.ends_with(&format!(".{page_host}"))
}

fn sanitize_entry(mut e: PasswordEntry) -> PasswordResult<PasswordEntry> {
    for f in [&e.name, &e.site, &e.username, &e.password, &e.note] {
        if f.len() > FIELD_MAX {
            return Err(PasswordError::Invalid(
                "One of the fields is too long.".into(),
            ));
        }
    }
    e.name = e.name.trim().to_string();
    e.site = e.site.trim().to_string();
    e.username = e.username.trim().to_string();
    if e.name.is_empty() {
        e.name = host_of(&e.site);
    }
    if e.name.is_empty() && e.site.is_empty() {
        return Err(PasswordError::Invalid(
            "Give this login a site address or a name.".into(),
        ));
    }
    if e.name.is_empty() {
        e.name = e.site.clone();
    }
    Ok(e)
}

fn to_summary(
    id: String,
    entry: &PasswordEntry,
    source: String,
    reviewed: bool,
    created: i64,
    updated: i64,
) -> PasswordSummary {
    PasswordSummary {
        id,
        name: entry.name.clone(),
        site: entry.site.clone(),
        host: host_of(&entry.site),
        username: entry.username.clone(),
        note: entry.note.clone(),
        has_password: !entry.password.is_empty(),
        source,
        reviewed,
        created_at: ts_to_iso(created),
        updated_at: ts_to_iso(updated),
    }
}

fn register_password_mask(vault: &SecretVault, pw: &str) {
    if pw.trim().chars().count() >= 6 {
        vault.masker().add_secret(pw);
    }
}

/// Registers every stored login password with the global SecretMasker on boot
/// and rebuilds from Vault secrets so deleted/replaced passwords are no longer masked.
pub fn sync_masker(vault: &SecretVault, data_dir: &Path) -> PasswordResult<()> {
    vault.refresh_masker();
    if !db_path(data_dir).exists() {
        return Ok(());
    }
    let key = load_or_create_key(vault)?;
    let conn = open_db(data_dir)?;
    let mut stmt = conn.prepare("SELECT id, blob FROM entries")?;
    let rows = stmt
        .query_map([], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, Vec<u8>>(1)?))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    for (id, blob) in rows {
        if let Some(entry) = open_entry(&key, &id, &blob) {
            register_password_mask(vault, &entry.password);
        }
    }
    Ok(())
}

pub fn status(vault: &SecretVault, data_dir: &Path) -> PasswordResult<PasswordStatus> {
    let _ = load_or_create_key(vault)?;
    let conn = open_db(data_dir)?;
    let count: i64 = conn.query_row("SELECT COUNT(*) FROM entries", [], |r| r.get(0))?;
    Ok(PasswordStatus {
        unlocked: true,
        count: count.max(0) as usize,
        storage: "Encrypted vault + keychain".into(),
    })
}

pub fn list(vault: &SecretVault, data_dir: &Path) -> PasswordResult<Vec<PasswordSummary>> {
    let key = load_or_create_key(vault)?;
    let conn = open_db(data_dir)?;
    let mut stmt = conn.prepare(
        "SELECT id, blob, source, reviewed, created, updated FROM entries ORDER BY updated DESC, created DESC",
    )?;
    let rows = stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, Vec<u8>>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, i64>(3)? != 0,
                r.get::<_, i64>(4)?,
                r.get::<_, i64>(5)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let mut out = Vec::new();
    for (id, blob, source, reviewed, created, updated) in rows {
        if let Some(entry) = open_entry(&key, &id, &blob) {
            out.push(to_summary(id, &entry, source, reviewed, created, updated));
        }
    }
    Ok(out)
}

pub fn match_for_url(
    vault: &SecretVault,
    data_dir: &Path,
    page_url: &str,
) -> PasswordResult<Vec<PasswordSummary>> {
    let all = list(vault, data_dir)?;
    Ok(all
        .into_iter()
        .filter(|e| host_matches_url(&e.site, page_url))
        .collect())
}

pub fn reveal_secret(
    vault: &SecretVault,
    data_dir: &Path,
    id: &str,
) -> PasswordResult<PasswordSecret> {
    let key = load_or_create_key(vault)?;
    let conn = open_db(data_dir)?;
    let blob: Option<Vec<u8>> = conn
        .query_row("SELECT blob FROM entries WHERE id = ?1", [id], |r| r.get(0))
        .optional()?;
    let Some(blob) = blob else {
        return Err(PasswordError::NotFound(id.to_string()));
    };
    let entry = open_entry(&key, id, &blob)
        .ok_or_else(|| PasswordError::Vault("Could not decrypt this login entry.".into()))?;
    Ok(PasswordSecret {
        id: id.to_string(),
        name: entry.name,
        host: host_of(&entry.site),
        site: entry.site,
        username: entry.username,
        password: entry.password,
        note: entry.note,
    })
}

pub fn add(
    vault: &SecretVault,
    data_dir: &Path,
    input: PasswordInput,
) -> PasswordResult<PasswordSummary> {
    let key = load_or_create_key(vault)?;
    let conn = open_db(data_dir)?;
    let total: i64 = conn.query_row("SELECT COUNT(*) FROM entries", [], |r| r.get(0))?;
    if total as usize >= ROWS_MAX {
        return Err(PasswordError::Invalid(
            "Password vault entry limit reached.".into(),
        ));
    }
    let source = input
        .source
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("you")
        .to_string();
    let raw_pw = input.password.unwrap_or_default();
    let password =
        if input.generate_password == Some(true) || (raw_pw.is_empty() && source == "agent") {
            generate_password(24)
        } else {
            raw_pw
        };
    let entry = sanitize_entry(PasswordEntry {
        name: input.name.unwrap_or_default(),
        site: input.site.unwrap_or_default(),
        username: input.username.unwrap_or_default(),
        password,
        note: input.note.unwrap_or_default(),
    })?;
    let id = format!("pw_{}", &uuid::Uuid::new_v4().simple().to_string()[..10]);
    let blob = seal_entry(&key, &id, &entry)?;
    let now = now_ms();
    let reviewed = source == "you";
    conn.execute(
        "INSERT INTO entries (id, blob, source, reviewed, created, updated) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![id, blob, source, if reviewed { 1 } else { 0 }, now, now],
    )?;
    register_password_mask(vault, &entry.password);
    Ok(to_summary(id, &entry, source, reviewed, now, now))
}

pub fn update(
    vault: &SecretVault,
    data_dir: &Path,
    id: &str,
    input: PasswordInput,
) -> PasswordResult<PasswordSummary> {
    let key = load_or_create_key(vault)?;
    let conn = open_db(data_dir)?;
    let row: Option<(Vec<u8>, String, i64)> = conn
        .query_row(
            "SELECT blob, source, created FROM entries WHERE id = ?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    let Some((old_blob, source, created)) = row else {
        return Err(PasswordError::NotFound(id.to_string()));
    };
    let old = open_entry(&key, id, &old_blob)
        .ok_or_else(|| PasswordError::Vault("Could not decrypt this login entry.".into()))?;

    let password = if input.generate_password == Some(true) {
        generate_password(24)
    } else if let Some(pw) = input.password {
        if pw.is_empty() && input.keep_password.unwrap_or(true) {
            old.password
        } else {
            pw
        }
    } else {
        old.password
    };

    let updated_entry = sanitize_entry(PasswordEntry {
        name: input.name.unwrap_or(old.name),
        site: input.site.unwrap_or(old.site),
        username: input.username.unwrap_or(old.username),
        password,
        note: input.note.unwrap_or(old.note),
    })?;
    let blob = seal_entry(&key, id, &updated_entry)?;
    let now = now_ms();
    conn.execute(
        "UPDATE entries SET blob = ?2, reviewed = 1, updated = ?3 WHERE id = ?1",
        params![id, blob, now],
    )?;
    let _ = sync_masker(vault, data_dir);
    Ok(to_summary(
        id.to_string(),
        &updated_entry,
        source,
        true,
        created,
        now,
    ))
}

pub fn remove(vault: &SecretVault, data_dir: &Path, id: &str) -> PasswordResult<bool> {
    if !db_path(data_dir).exists() {
        return Ok(false);
    }
    let conn = open_db(data_dir)?;
    let n = conn.execute("DELETE FROM entries WHERE id = ?1", [id])?;
    if n > 0 {
        let _ = sync_masker(vault, data_dir);
    }
    Ok(n > 0)
}

fn parse_csv_records(text: &str) -> Vec<Vec<String>> {
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut cell = String::new();
    let mut in_quotes = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if in_quotes {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    cell.push('"');
                    chars.next();
                } else {
                    in_quotes = false;
                }
            } else {
                cell.push(c);
            }
        } else {
            match c {
                '"' if cell.is_empty() => in_quotes = true,
                ',' => {
                    row.push(std::mem::take(&mut cell));
                }
                '\r' => {
                    if chars.peek() == Some(&'\n') {
                        chars.next();
                    }
                    row.push(std::mem::take(&mut cell));
                    if row.iter().any(|s| !s.trim().is_empty()) {
                        rows.push(std::mem::take(&mut row));
                    } else {
                        row.clear();
                    }
                }
                '\n' => {
                    row.push(std::mem::take(&mut cell));
                    if row.iter().any(|s| !s.trim().is_empty()) {
                        rows.push(std::mem::take(&mut row));
                    } else {
                        row.clear();
                    }
                }
                _ => cell.push(c),
            }
        }
    }
    if !cell.is_empty() || !row.is_empty() {
        row.push(cell);
        if row.iter().any(|s| !s.trim().is_empty()) {
            rows.push(row);
        }
    }
    rows
}

pub fn import_csv(
    vault: &SecretVault,
    data_dir: &Path,
    csv_text: &str,
) -> PasswordResult<CsvImportResult> {
    let records = parse_csv_records(csv_text);
    if records.len() < 2 {
        return Err(PasswordError::Invalid(
            "CSV needs a header row and at least one login row.".into(),
        ));
    }
    let headers: Vec<String> = records[0]
        .iter()
        .map(|h| h.trim().trim_start_matches('\u{feff}').to_ascii_lowercase())
        .collect();
    let find_col = |names: &[&str]| -> Option<usize> {
        headers.iter().position(|h| names.contains(&h.as_str()))
    };
    let name_col = find_col(&["name", "title", "service"]);
    let url_col = find_col(&["url", "website", "origin", "site", "login_uri"]);
    let user_col = find_col(&["username", "user", "login", "login_username", "email"]);
    let pass_col = find_col(&["password", "pass", "login_password"]);
    let note_col = find_col(&["note", "notes", "extra"]);

    if url_col.is_none() && name_col.is_none() {
        return Err(PasswordError::Invalid(
            "CSV header must contain a url/website or name/title column.".into(),
        ));
    }

    let key = load_or_create_key(vault)?;
    let existing = list(vault, data_dir)?;
    let mut seen: HashSet<(String, String)> = existing
        .iter()
        .map(|e| (e.host.clone(), e.username.to_ascii_lowercase()))
        .collect();
    let mut conn = open_db(data_dir)?;
    let tx = conn.transaction()?;

    let mut imported = 0usize;
    let mut skipped = 0usize;
    let now = now_ms();

    for rec in records.iter().skip(1) {
        let pick = |idx: Option<usize>| -> String {
            idx.and_then(|i| rec.get(i)).cloned().unwrap_or_default()
        };
        let candidate = PasswordEntry {
            name: pick(name_col),
            site: pick(url_col),
            username: pick(user_col),
            password: pick(pass_col),
            note: pick(note_col),
        };
        let Ok(clean) = sanitize_entry(candidate) else {
            skipped += 1;
            continue;
        };
        let dedupe_key = (host_of(&clean.site), clean.username.to_ascii_lowercase());
        if !seen.insert(dedupe_key) {
            skipped += 1;
            continue;
        }
        let id = format!("pw_{}", &uuid::Uuid::new_v4().simple().to_string()[..10]);
        let blob = seal_entry(&key, &id, &clean)?;
        tx.execute(
            "INSERT INTO entries (id, blob, source, reviewed, created, updated) VALUES (?1, ?2, 'import', 1, ?3, ?4)",
            params![id, blob, now, now],
        )?;
        register_password_mask(vault, &clean.password);
        imported += 1;
    }

    tx.commit()?;
    Ok(CsvImportResult { imported, skipped })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn import_rejects_bad_headers_and_preserves_case_insensitive_duplicates() {
        let dir = std::env::temp_dir().join(format!("vc-pw-csv-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let vault = SecretVault::new(dir.clone(), true);
        for bad in [
            "url,username,password\n",
            "user,password\nfixture,placeholder\n",
        ] {
            assert!(import_csv(&vault, &dir, bad).is_err());
            assert!(list(&vault, &dir).unwrap().is_empty());
        }
        let first = import_csv(
            &vault,
            &dir,
            "url,username,password\nhttps://sample.invalid,Test,initial-value",
        )
        .unwrap();
        assert_eq!((first.imported, first.skipped), (1, 0));
        let id = list(&vault, &dir).unwrap()[0].id.clone();
        let next = import_csv(&vault, &dir,
            "url,username,password\nhttps://sample.invalid/login,TEST,replacement-value\nhttps://new.invalid,beta,inert-one\nhttps://new.invalid,BETA,inert-two").unwrap();
        assert_eq!((next.imported, next.skipped), (1, 2));
        assert_eq!(
            reveal_secret(&vault, &dir, &id).unwrap().password,
            "initial-value"
        );
        assert_eq!(list(&vault, &dir).unwrap().len(), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn seal_open_aad_and_masker_work() {
        let dir = std::env::temp_dir().join(format!("vc-pw-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let vault = SecretVault::new(dir.clone(), true);

        let key = load_or_create_key(&vault).unwrap();
        let sample_pw = "Tr0ub4dor&3_VectoSecret!";
        let entry = PasswordEntry {
            name: "GitHub".into(),
            site: "https://github.com/login".into(),
            username: "octocat".into(),
            password: sample_pw.into(),
            note: "Main dev account".into(),
        };
        let blob = seal_entry(&key, "pw_1", &entry).unwrap();
        assert_eq!(open_entry(&key, "pw_1", &blob).unwrap(), entry);
        assert!(
            open_entry(&key, "pw_2", &blob).is_none(),
            "AAD must bind ciphertext to its row id"
        );

        let added = add(
            &vault,
            &dir,
            PasswordInput {
                name: Some("Anthropic".into()),
                site: Some("https://console.anthropic.com".into()),
                username: Some("rob@example.com".into()),
                password: Some(sample_pw.into()),
                note: Some("Console".into()),
                ..Default::default()
            },
        )
        .unwrap();

        assert_eq!(added.host, "console.anthropic.com");
        assert!(added.has_password);

        // Plaintext password never appears inside SQLite file
        let raw_db = std::fs::read(db_path(&dir)).unwrap();
        assert!(
            !String::from_utf8_lossy(&raw_db).contains(sample_pw),
            "password must never be stored in plaintext"
        );

        // Masker automatically redacts saved password
        assert_eq!(
            vault.masker().mask(&format!("password={sample_pw}")),
            "password=***"
        );

        // URL host matcher
        let matches =
            match_for_url(&vault, &dir, "https://docs.console.anthropic.com/settings").unwrap();
        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0].id, added.id);
        assert!(!host_matches_url(
            "https://anthropic.com",
            "https://evil.com"
        ));

        // Reveal secret
        let secret = reveal_secret(&vault, &dir, &added.id).unwrap();
        assert_eq!(secret.password, sample_pw);

        // Update keeps password when empty + keep_password=true
        let updated = update(
            &vault,
            &dir,
            &added.id,
            PasswordInput {
                name: Some("Claude Console".into()),
                password: Some(String::new()),
                keep_password: Some(true),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(updated.name, "Claude Console");
        assert_eq!(
            reveal_secret(&vault, &dir, &added.id).unwrap().password,
            sample_pw
        );

        // CSV import dedupes and imports new rows
        let csv = "name,url,username,password,note\n\
                   Anthropic Dup,https://console.anthropic.com,rob@example.com,ignored,dup\n\
                   OpenAI,https://platform.openai.com,dev@example.com,OpenAiSecret99!,Work\n";
        let res = import_csv(&vault, &dir, csv).unwrap();
        assert_eq!(res.imported, 1);
        assert_eq!(res.skipped, 1);

        assert!(remove(&vault, &dir, &added.id).unwrap());
        assert_eq!(list(&vault, &dir).unwrap().len(), 1);
        assert_eq!(
            vault.masker().mask(&format!("password={sample_pw}")),
            format!("password={sample_pw}")
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}
