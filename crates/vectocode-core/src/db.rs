use chrono::Utc;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum DbError {
    #[error("sqlite error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("database error: {0}")]
    Other(String),
}

pub type DbResult<T> = Result<T, DbError>;

pub fn now_ms() -> i64 {
    Utc::now().timestamp_millis()
}

pub fn resolve_data_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("VECTOCODE_DATA_DIR") {
        let trimmed = dir.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    home_dir().join(".vectocode")
}

pub fn home_dir() -> PathBuf {
    if let Ok(h) = std::env::var("USERPROFILE")
        && !h.trim().is_empty()
    {
        return PathBuf::from(h);
    }
    if let Ok(h) = std::env::var("HOME")
        && !h.trim().is_empty()
    {
        return PathBuf::from(h);
    }
    std::env::temp_dir().join("vectocode-home")
}

/// Normalizes an optional project ID (`None`, empty, whitespace, or `"default"`) to `"default"`.
pub fn normalize_project_id(raw: Option<&str>) -> String {
    match raw.map(str::trim) {
        Some(s) if !s.is_empty() && s != "default" => s.to_string(),
        _ => "default".to_string(),
    }
}

/// Returns a dedicated, neutral workspace directory (`<data_dir>/general`) for project-free
/// chats, commands, terminals, and hooks so callers never fall back to `std::env::current_dir()`.
pub fn general_workspace_dir(data_dir: &Path) -> PathBuf {
    let dir = data_dir.join("general");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

#[derive(Clone)]
pub struct Db {
    conn: Arc<Mutex<Connection>>,
    pub data_dir: PathBuf,
}

impl Db {
    pub fn open_default() -> DbResult<Self> {
        let dir = resolve_data_dir();
        Self::open_in_dir(&dir)
    }

    pub fn open_in_dir(data_dir: &Path) -> DbResult<Self> {
        std::fs::create_dir_all(data_dir)?;
        let db_path = data_dir.join("vectocode.sqlite");
        let conn = Connection::open(&db_path)?;
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             PRAGMA foreign_keys = ON;
             PRAGMA busy_timeout = 5000;",
        )?;
        migrate(&conn)?;
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
            data_dir: data_dir.to_path_buf(),
        })
    }

    pub fn open_in_memory(data_dir: &Path) -> DbResult<Self> {
        let conn = Connection::open_in_memory()?;
        conn.execute_batch("PRAGMA foreign_keys = ON;")?;
        migrate(&conn)?;
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
            data_dir: data_dir.to_path_buf(),
        })
    }

    pub fn with<F, R>(&self, f: F) -> DbResult<R>
    where
        F: FnOnce(&Connection) -> DbResult<R>,
    {
        let guard = self
            .conn
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        f(&guard)
    }

    pub fn table_names(&self) -> DbResult<Vec<String>> {
        self.with(|c| {
            let mut stmt = c.prepare(
                "SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%' ORDER BY name",
            )?;
            let rows = stmt
                .query_map([], |r| r.get::<_, String>(0))?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }
}

/// Additive-only migrations: only CREATE TABLE IF NOT EXISTS, CREATE INDEX IF NOT EXISTS,
/// and safe ALTER TABLE ADD COLUMN (never DROP or RENAME).
pub fn migrate(c: &Connection) -> DbResult<()> {
    c.execute_batch(
        "CREATE TABLE IF NOT EXISTS schema_migrations (
            version INTEGER PRIMARY KEY,
            applied_at INTEGER NOT NULL
        );

        CREATE TABLE IF NOT EXISTS projects (
            id TEXT PRIMARY KEY,
            name TEXT NOT NULL,
            path TEXT NOT NULL,
            repo_url TEXT NOT NULL DEFAULT '',
            default_branch TEXT NOT NULL DEFAULT 'main',
            protected_branch TEXT NOT NULL DEFAULT 'main',
            environment TEXT NOT NULL DEFAULT 'local',
            archived INTEGER NOT NULL DEFAULT 0,
            pinned INTEGER NOT NULL DEFAULT 0,
            inherit_cli_connectors INTEGER NOT NULL DEFAULT 0,
            worktree_include TEXT NOT NULL DEFAULT '',
            shared_cache_paths TEXT NOT NULL DEFAULT '[]',
            created_at INTEGER NOT NULL,
            updated_at INTEGER NOT NULL
        );

        CREATE TABLE IF NOT EXISTS prompt_plugins (
            project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
            plugin_id TEXT NOT NULL,
            manifest_json TEXT NOT NULL,
            enabled INTEGER NOT NULL DEFAULT 0,
            revision TEXT NOT NULL,
            PRIMARY KEY (project_id, plugin_id)
        );

        CREATE TABLE IF NOT EXISTS workspace_prompt_plugins (
            plugin_id TEXT PRIMARY KEY,
            manifest_json TEXT NOT NULL,
            enabled INTEGER NOT NULL DEFAULT 0,
            revision TEXT NOT NULL
        );

        CREATE TABLE IF NOT EXISTS prompt_plugin_exclusions (
            project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
            plugin_id TEXT NOT NULL REFERENCES workspace_prompt_plugins(plugin_id) ON DELETE CASCADE,
            PRIMARY KEY (project_id, plugin_id)
        );

        CREATE TABLE IF NOT EXISTS desktop_guard (
            id INTEGER PRIMARY KEY CHECK(id=1), enabled INTEGER NOT NULL
        );
        CREATE TABLE IF NOT EXISTS desktop_guard_log (
            id INTEGER PRIMARY KEY, at INTEGER NOT NULL, tool TEXT NOT NULL, decision TEXT NOT NULL
        );
        CREATE TABLE IF NOT EXISTS project_checks (
            id INTEGER PRIMARY KEY,
            project_id TEXT NOT NULL,
            worktree TEXT NOT NULL,
            kind TEXT NOT NULL,
            report TEXT NOT NULL
        );
        CREATE INDEX IF NOT EXISTS project_check_scope ON project_checks(project_id,worktree,kind,id);
        CREATE TABLE IF NOT EXISTS threads (
            id TEXT PRIMARY KEY,
            project_id TEXT NOT NULL,
            title TEXT NOT NULL,
            mode TEXT NOT NULL DEFAULT 'VectoFlow',
            model TEXT NOT NULL DEFAULT 'claude-sonnet-4-5',
            effort TEXT NOT NULL DEFAULT 'medium',
            shield_mode TEXT NOT NULL DEFAULT 'Balanced',
            worktree_path TEXT NOT NULL DEFAULT '',
            branch TEXT NOT NULL DEFAULT 'main',
            status TEXT NOT NULL DEFAULT 'idle',
            triage_status TEXT NOT NULL DEFAULT 'Active',
            provider TEXT NOT NULL DEFAULT 'claude',
            pinned INTEGER NOT NULL DEFAULT 0,
            archived INTEGER NOT NULL DEFAULT 0,
            unread INTEGER NOT NULL DEFAULT 0,
            tokens_used INTEGER NOT NULL DEFAULT 0,
            context_window INTEGER NOT NULL DEFAULT 200000,
            created_at INTEGER NOT NULL,
            updated_at INTEGER NOT NULL,
            last_prompt_at INTEGER NOT NULL DEFAULT 0
        );
        CREATE INDEX IF NOT EXISTS idx_threads_project ON threads(project_id, updated_at DESC);

        CREATE TABLE IF NOT EXISTS messages (
            id TEXT PRIMARY KEY,
            thread_id TEXT NOT NULL,
            role TEXT NOT NULL,
            author TEXT NOT NULL DEFAULT 'user',
            content TEXT NOT NULL,
            kind TEXT NOT NULL DEFAULT 'chat',
            metadata_json TEXT NOT NULL DEFAULT '{}',
            tokens INTEGER NOT NULL DEFAULT 0,
            created_at INTEGER NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_messages_thread ON messages(thread_id, created_at ASC);

        CREATE TABLE IF NOT EXISTS checkpoints (
            id TEXT PRIMARY KEY,
            thread_id TEXT NOT NULL,
            turn INTEGER NOT NULL,
            ref_name TEXT NOT NULL,
            commit_sha TEXT NOT NULL,
            label TEXT NOT NULL DEFAULT '',
            summary TEXT NOT NULL DEFAULT '',
            files_json TEXT NOT NULL DEFAULT '[]',
            created_at INTEGER NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_checkpoints_thread ON checkpoints(thread_id, turn DESC);

        CREATE TABLE IF NOT EXISTS hive_posts (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            project_id TEXT NOT NULL,
            thread_id TEXT NOT NULL DEFAULT '',
            author TEXT NOT NULL,
            mentions_json TEXT NOT NULL DEFAULT '[]',
            body TEXT NOT NULL,
            kind TEXT NOT NULL DEFAULT 'update',
            created_at INTEGER NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_hive_posts_project ON hive_posts(project_id, id ASC);

        CREATE TABLE IF NOT EXISTS folder_leases (
            id TEXT PRIMARY KEY,
            project_id TEXT NOT NULL,
            thread_id TEXT NOT NULL DEFAULT '',
            worker TEXT NOT NULL,
            glob_path TEXT NOT NULL,
            worktree_path TEXT NOT NULL DEFAULT '',
            active INTEGER NOT NULL DEFAULT 1,
            created_at INTEGER NOT NULL,
            released_at INTEGER
        );
        CREATE INDEX IF NOT EXISTS idx_folder_leases_project ON folder_leases(project_id, active);

        CREATE TABLE IF NOT EXISTS schedules (
            id TEXT PRIMARY KEY,
            project_id TEXT NOT NULL,
            name TEXT NOT NULL,
            cron_expr TEXT NOT NULL DEFAULT '',
            cron_tz TEXT NOT NULL DEFAULT 'UTC',
            prompt TEXT NOT NULL,
            mode TEXT NOT NULL DEFAULT 'Quick',
            worktree_branch TEXT NOT NULL DEFAULT '',
            paused INTEGER NOT NULL DEFAULT 1,
            max_iterations INTEGER NOT NULL DEFAULT 0,
            run_count INTEGER NOT NULL DEFAULT 0,
            kind TEXT NOT NULL DEFAULT 'cron',
            interval_secs INTEGER NOT NULL DEFAULT 0,
            last_run_at INTEGER,
            next_run_at INTEGER,
            created_at INTEGER NOT NULL,
            updated_at INTEGER NOT NULL
        );

        CREATE TABLE IF NOT EXISTS schedule_runs (
            run_id TEXT PRIMARY KEY,
            schedule_id TEXT NOT NULL,
            started_at INTEGER NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_schedule_runs ON schedule_runs(schedule_id, started_at DESC);

        CREATE TABLE IF NOT EXISTS artifacts (
            id TEXT PRIMARY KEY,
            project_id TEXT NOT NULL,
            thread_id TEXT NOT NULL DEFAULT '',
            title TEXT NOT NULL,
            kind TEXT NOT NULL DEFAULT 'markdown',
            path TEXT NOT NULL DEFAULT '',
            mime_type TEXT NOT NULL DEFAULT 'text/markdown',
            content TEXT NOT NULL DEFAULT '',
            preview_url TEXT NOT NULL DEFAULT '',
            created_at INTEGER NOT NULL,
            updated_at INTEGER NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_artifacts_project ON artifacts(project_id, updated_at DESC);

        CREATE TABLE IF NOT EXISTS compactions (
            id TEXT PRIMARY KEY,
            thread_id TEXT NOT NULL,
            before_tokens INTEGER NOT NULL,
            after_tokens INTEGER NOT NULL,
            trigger_reason TEXT NOT NULL DEFAULT 'auto',
            pinned_plan_json TEXT NOT NULL DEFAULT '[]',
            pinned_rules_json TEXT NOT NULL DEFAULT '[]',
            modified_files_json TEXT NOT NULL DEFAULT '[]',
            pending_approvals_json TEXT NOT NULL DEFAULT '[]',
            test_status TEXT NOT NULL DEFAULT '',
            summary TEXT NOT NULL DEFAULT '',
            created_at INTEGER NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_compactions_thread ON compactions(thread_id, created_at DESC);

        CREATE TABLE IF NOT EXISTS triage_items (
            id TEXT PRIMARY KEY,
            project_id TEXT NOT NULL,
            thread_id TEXT NOT NULL DEFAULT '',
            worker TEXT NOT NULL,
            provider TEXT NOT NULL DEFAULT 'claude',
            worktree_path TEXT NOT NULL DEFAULT '',
            branch TEXT NOT NULL DEFAULT '',
            title TEXT NOT NULL,
            summary TEXT NOT NULL DEFAULT '',
            status TEXT NOT NULL DEFAULT 'Active',
            diff_summary TEXT NOT NULL DEFAULT '',
            decision TEXT NOT NULL DEFAULT '',
            decision_note TEXT NOT NULL DEFAULT '',
            created_at INTEGER NOT NULL,
            updated_at INTEGER NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_triage_project ON triage_items(project_id, updated_at DESC);

        CREATE TABLE IF NOT EXISTS quota_readings (
            provider TEXT PRIMARY KEY,
            billing TEXT NOT NULL DEFAULT 'subscription',
            status TEXT NOT NULL DEFAULT 'unknown',
            plan_type TEXT NOT NULL DEFAULT '',
            five_hour_used REAL,
            five_hour_resets_at INTEGER,
            weekly_used REAL,
            weekly_resets_at INTEGER,
            byok_cost_usd REAL NOT NULL DEFAULT 0.0,
            raw_json TEXT NOT NULL DEFAULT '{}',
            note TEXT NOT NULL DEFAULT '',
            read_at INTEGER NOT NULL
        );

        CREATE TABLE IF NOT EXISTS quota_history (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            provider TEXT NOT NULL,
            window_key TEXT NOT NULL,
            used REAL NOT NULL,
            resets_at INTEGER NOT NULL DEFAULT 0,
            recorded_at INTEGER NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_quota_history ON quota_history(provider, window_key, recorded_at);

        CREATE TABLE IF NOT EXISTS steering_queue (
            id TEXT PRIMARY KEY,
            thread_id TEXT NOT NULL,
            content TEXT NOT NULL,
            target TEXT NOT NULL DEFAULT '@coordinator',
            delivered INTEGER NOT NULL DEFAULT 0,
            created_at INTEGER NOT NULL
        );

        CREATE TABLE IF NOT EXISTS project_memory (
            project_id TEXT PRIMARY KEY,
            content TEXT NOT NULL DEFAULT '',
            updated_at INTEGER NOT NULL
        );

        CREATE TABLE IF NOT EXISTS hook_logs (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            project_id TEXT NOT NULL DEFAULT '',
            event TEXT NOT NULL,
            command TEXT NOT NULL,
            exit_code INTEGER NOT NULL,
            stdout TEXT NOT NULL DEFAULT '',
            stderr TEXT NOT NULL DEFAULT '',
            blocked INTEGER NOT NULL DEFAULT 0,
            created_at INTEGER NOT NULL
        );",
    )?;

    // Record migration version 1 idempotently
    let applied: Option<i64> = c
        .query_row(
            "SELECT version FROM schema_migrations WHERE version = 1",
            [],
            |r| r.get(0),
        )
        .optional()?;
    if applied.is_none() {
        c.execute(
            "INSERT OR IGNORE INTO schema_migrations (version, applied_at) VALUES (1, ?1)",
            params![now_ms()],
        )?;
    }

    // Approvals stay on this computer, outside every project configuration.
    c.execute_batch(
        "CREATE TABLE IF NOT EXISTS connector_grants (
            scope_id TEXT NOT NULL,
            connector_id TEXT NOT NULL,
            fingerprint TEXT NOT NULL,
            mode TEXT NOT NULL,
            models TEXT NOT NULL,
            PRIMARY KEY(scope_id, connector_id)
        );",
    )?;

    // Additive column helper example for forward compatibility
    ensure_column(c, "projects", "pinned", "INTEGER NOT NULL DEFAULT 0")?;
    ensure_column(c, "threads", "sort_order", "INTEGER NOT NULL DEFAULT 0")?;
    ensure_column(
        c,
        "threads",
        "plan_checklist_json",
        "TEXT NOT NULL DEFAULT '[]'",
    )?;
    ensure_column(
        c,
        "threads",
        "test_status",
        "TEXT NOT NULL DEFAULT 'unknown'",
    )?;
    ensure_column(c, "threads", "executor_model", "TEXT NOT NULL DEFAULT ''")?;
    ensure_column(c, "threads", "executor_effort", "TEXT NOT NULL DEFAULT ''")?;
    ensure_column(c, "threads", "parent_thread_id", "TEXT NOT NULL DEFAULT ''")?;
    ensure_column(
        c,
        "threads",
        "forked_from_message_id",
        "TEXT NOT NULL DEFAULT ''",
    )?;
    ensure_column(c, "threads", "fork_label", "TEXT NOT NULL DEFAULT ''")?;

    // Phase 2 additive migrations: artifact review status/version + review_comments + review_decisions
    ensure_column(c, "artifacts", "status", "TEXT NOT NULL DEFAULT 'pending'")?;
    ensure_column(c, "artifacts", "version", "INTEGER NOT NULL DEFAULT 1")?;

    c.execute_batch(
        "CREATE TABLE IF NOT EXISTS review_comments (
            id TEXT PRIMARY KEY,
            project_id TEXT NOT NULL,
            thread_id TEXT NOT NULL DEFAULT '',
            target_kind TEXT NOT NULL,
            artifact_id TEXT,
            file_path TEXT,
            hunk_id TEXT,
            line_start INTEGER,
            line_end INTEGER,
            quote_text TEXT,
            x_pct REAL,
            y_pct REAL,
            viewport TEXT,
            pin_number INTEGER,
            version INTEGER NOT NULL DEFAULT 1,
            body TEXT NOT NULL,
            voice_transcript TEXT,
            status TEXT NOT NULL DEFAULT 'draft',
            created_at INTEGER NOT NULL,
            updated_at INTEGER NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_review_comments_filter
            ON review_comments(project_id, thread_id, artifact_id, status);

        CREATE TABLE IF NOT EXISTS review_decisions (
            id TEXT PRIMARY KEY,
            artifact_id TEXT NOT NULL,
            project_id TEXT NOT NULL,
            thread_id TEXT NOT NULL DEFAULT '',
            decision TEXT NOT NULL,
            note TEXT NOT NULL DEFAULT '',
            decided_by TEXT NOT NULL DEFAULT 'user',
            created_at INTEGER NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_review_decisions_artifact
            ON review_decisions(artifact_id, created_at DESC);

        CREATE TABLE IF NOT EXISTS browser_sessions (
            id TEXT PRIMARY KEY,
            project_id TEXT NOT NULL,
            url TEXT NOT NULL,
            task TEXT NOT NULL DEFAULT '',
            viewport TEXT NOT NULL DEFAULT 'desktop',
            isolated_profile_dir TEXT NOT NULL DEFAULT '',
            downloads_path TEXT NOT NULL DEFAULT '',
            save_history INTEGER NOT NULL DEFAULT 1,
            status TEXT NOT NULL DEFAULT 'running',
            dry_run INTEGER NOT NULL DEFAULT 0,
            created_at INTEGER NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_browser_sessions_project
            ON browser_sessions(project_id, created_at DESC);",
    )?;

    // Old drafts have no recorded working copy. Do not guess one during upgrade.
    ensure_column(c, "review_comments", "worktree", "TEXT")?;
    ensure_column(c, "review_comments", "anchor_json", "TEXT")?;
    ensure_column(c, "review_comments", "reply_to", "TEXT")?;
    ensure_column(c, "review_comments", "request_id", "TEXT")?;
    c.execute_batch(
        "CREATE UNIQUE INDEX IF NOT EXISTS idx_review_requests ON review_comments(request_id)
             WHERE request_id IS NOT NULL;
         CREATE TABLE IF NOT EXISTS review_versions (
             artifact_id TEXT NOT NULL, version INTEGER NOT NULL, title TEXT NOT NULL,
             kind TEXT NOT NULL, source TEXT NOT NULL, content TEXT NOT NULL,
             worktree TEXT NOT NULL, created_at INTEGER NOT NULL,
             PRIMARY KEY(artifact_id,version)
         );
         CREATE TABLE IF NOT EXISTS review_voice_requests (
             request_id TEXT PRIMARY KEY, session_id TEXT NOT NULL, signature TEXT NOT NULL,
             active INTEGER NOT NULL, created_at INTEGER NOT NULL
         );
         CREATE TABLE IF NOT EXISTS review_sources (
             artifact_id TEXT NOT NULL, version INTEGER NOT NULL, file_name TEXT NOT NULL,
             bytes BLOB NOT NULL, total INTEGER NOT NULL, PRIMARY KEY(artifact_id,version)
         );
         CREATE TABLE IF NOT EXISTS review_pages (
             artifact_id TEXT NOT NULL, version INTEGER NOT NULL, page INTEGER NOT NULL,
             mime TEXT NOT NULL, bytes BLOB NOT NULL, extracted_text TEXT NOT NULL,
             PRIMARY KEY(artifact_id,version,page)
         );",
    )?;
    ensure_column(c, "review_decisions", "version", "INTEGER")?;

    let v2_applied: Option<i64> = c
        .query_row(
            "SELECT version FROM schema_migrations WHERE version = 2",
            [],
            |r| r.get(0),
        )
        .optional()?;
    if v2_applied.is_none() {
        c.execute(
            "INSERT OR IGNORE INTO schema_migrations (version, applied_at) VALUES (2, ?1)",
            params![now_ms()],
        )?;
    }

    // Phase 3 additive migrations: Live Voice Command Center tables
    c.execute_batch(
        "CREATE TABLE IF NOT EXISTS voice_config (
            id INTEGER PRIMARY KEY CHECK (id = 1),
            config_json TEXT NOT NULL,
            updated_at INTEGER NOT NULL
        );

        CREATE TABLE IF NOT EXISTS voice_sessions (
            id TEXT PRIMARY KEY,
            project_id TEXT NOT NULL DEFAULT '',
            provider TEXT NOT NULL,
            speaker TEXT NOT NULL DEFAULT 'Kore',
            speed REAL NOT NULL DEFAULT 1.0,
            duplex INTEGER NOT NULL DEFAULT 1,
            status TEXT NOT NULL DEFAULT 'listening',
            barge_in_count INTEGER NOT NULL DEFAULT 0,
            started_at INTEGER NOT NULL,
            ended_at INTEGER
        );
        CREATE INDEX IF NOT EXISTS idx_voice_sessions_started
            ON voice_sessions(started_at DESC);

        CREATE TABLE IF NOT EXISTS voice_events (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            session_id TEXT NOT NULL DEFAULT '',
            project_id TEXT NOT NULL DEFAULT '',
            kind TEXT NOT NULL,
            payload_json TEXT NOT NULL DEFAULT '{}',
            created_at INTEGER NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_voice_events_session
            ON voice_events(session_id, id ASC);",
    )?;

    let v3_applied: Option<i64> = c
        .query_row(
            "SELECT version FROM schema_migrations WHERE version = 3",
            [],
            |r| r.get(0),
        )
        .optional()?;
    if v3_applied.is_none() {
        c.execute(
            "INSERT OR IGNORE INTO schema_migrations (version, applied_at) VALUES (3, ?1)",
            params![now_ms()],
        )?;
    }

    // Phase 4 additive migrations: Phone Companion hashed pairing tokens
    c.execute_batch(
        "CREATE TABLE IF NOT EXISTS companion_tokens (
            id TEXT PRIMARY KEY,
            label TEXT NOT NULL DEFAULT '',
            pairing_code TEXT NOT NULL,
            token_hash TEXT NOT NULL UNIQUE,
            revoked INTEGER NOT NULL DEFAULT 0,
            expires_at INTEGER NOT NULL,
            created_at INTEGER NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_companion_tokens_active
            ON companion_tokens(revoked, expires_at);",
    )?;

    let v4_applied: Option<i64> = c
        .query_row(
            "SELECT version FROM schema_migrations WHERE version = 4",
            [],
            |r| r.get(0),
        )
        .optional()?;
    if v4_applied.is_none() {
        c.execute(
            "INSERT OR IGNORE INTO schema_migrations (version, applied_at) VALUES (4, ?1)",
            params![now_ms()],
        )?;
    }

    // Phase 5 additive migrations: live streaming runs, CLI session resume id, & voice transcripts
    ensure_column(c, "threads", "cli_checkout_key", "TEXT")?;
    // Older checkpoints did not record the checkout they came from.
    ensure_column(c, "checkpoints", "project_id", "TEXT")?;
    ensure_column(c, "checkpoints", "checkout_key", "TEXT")?;
    ensure_column(c, "threads", "cli_session_id", "TEXT NOT NULL DEFAULT ''")?;
    // Keep the last turn's actual target separate from the user's next model choice.
    ensure_column(c, "threads", "context_model", "TEXT")?;
    ensure_column(c, "threads", "context_provider", "TEXT")?;
    ensure_column(c, "threads", "compaction_error", "TEXT")?;
    ensure_column(c, "threads", "atlas_digest", "TEXT NOT NULL DEFAULT ''")?;
    // Only turns with known provider and checkout provenance can enter a future prompt.
    ensure_column(c, "messages", "context_key", "TEXT")?;
    ensure_column(
        c,
        "voice_sessions",
        "duration_sec",
        "INTEGER NOT NULL DEFAULT 0",
    )?;
    ensure_column(
        c,
        "voice_sessions",
        "summary_title",
        "TEXT NOT NULL DEFAULT ''",
    )?;
    ensure_column(
        c,
        "voice_sessions",
        "bullets_json",
        "TEXT NOT NULL DEFAULT '[]'",
    )?;
    ensure_column(
        c,
        "voice_sessions",
        "turns_json",
        "TEXT NOT NULL DEFAULT '[]'",
    )?;
    ensure_column(c, "voice_sessions", "thread_id", "TEXT NOT NULL DEFAULT ''")?;
    c.execute_batch(
        "CREATE TABLE IF NOT EXISTS work_goals (
            id TEXT PRIMARY KEY, project_id TEXT NOT NULL, thread_id TEXT NOT NULL, wt TEXT NOT NULL,
            objective TEXT NOT NULL, hours INTEGER NOT NULL, model TEXT NOT NULL, provider TEXT NOT NULL,
            gear TEXT NOT NULL, shield TEXT NOT NULL, effort TEXT NOT NULL, proof TEXT NOT NULL, expires INTEGER NOT NULL,
            run_id TEXT UNIQUE, visible INTEGER NOT NULL DEFAULT 1,
            progress TEXT NOT NULL DEFAULT '', outcome TEXT NOT NULL DEFAULT ''
        );
        CREATE INDEX IF NOT EXISTS work_goals_chat ON work_goals(thread_id,visible);
        CREATE TABLE IF NOT EXISTS runs (
            id TEXT PRIMARY KEY,
            project_id TEXT NOT NULL DEFAULT '',
            thread_id TEXT NOT NULL,
            gear TEXT NOT NULL DEFAULT 'Quick',
            provider TEXT NOT NULL DEFAULT 'claude',
            model TEXT NOT NULL DEFAULT '',
            status TEXT NOT NULL DEFAULT 'running',
            output_text TEXT NOT NULL DEFAULT '',
            tool_events_json TEXT NOT NULL DEFAULT '[]',
            worker_events_json TEXT NOT NULL DEFAULT '[]',
            tokens_estimate INTEGER NOT NULL DEFAULT 0,
            elapsed_ms INTEGER NOT NULL DEFAULT 0,
            final_message_id TEXT,
            started_at INTEGER NOT NULL,
            finished_at INTEGER
        );
        CREATE INDEX IF NOT EXISTS idx_runs_thread ON runs(thread_id, started_at DESC);

        CREATE TABLE IF NOT EXISTS run_token_usage (
            run_id TEXT NOT NULL REFERENCES runs(id) ON DELETE CASCADE,
            step TEXT NOT NULL,
            provider TEXT NOT NULL,
            started_at INTEGER NOT NULL,
            finished_at INTEGER,
            input_tokens INTEGER,
            output_tokens INTEGER,
            estimated_tokens INTEGER,
            PRIMARY KEY (run_id, step)
        );",
    )?;

    let v5_applied: Option<i64> = c
        .query_row(
            "SELECT version FROM schema_migrations WHERE version = 5",
            [],
            |r| r.get(0),
        )
        .optional()?;
    if v5_applied.is_none() {
        c.execute(
            "INSERT OR IGNORE INTO schema_migrations (version, applied_at) VALUES (5, ?1)",
            params![now_ms()],
        )?;
    }

    // Migration v6: additive tables for GitHub App connector, lease-protected pushes, and quota history
    c.execute_batch(
        "CREATE TABLE IF NOT EXISTS github_repos (
            full_name TEXT PRIMARY KEY,
            repo_id INTEGER NOT NULL DEFAULT 0,
            private INTEGER NOT NULL DEFAULT 0,
            default_branch TEXT NOT NULL DEFAULT 'main',
            pushed_at TEXT NOT NULL DEFAULT '',
            installation_id INTEGER NOT NULL DEFAULT 0,
            seen INTEGER NOT NULL
        );

        CREATE TABLE IF NOT EXISTS github_work_sent (
            repo TEXT NOT NULL,
            branch TEXT NOT NULL,
            sha TEXT NOT NULL,
            PRIMARY KEY (repo, branch)
        );

        CREATE TABLE IF NOT EXISTS github_pending_links (
            project_id TEXT PRIMARY KEY,
            full_name TEXT NOT NULL,
            login TEXT NOT NULL DEFAULT '',
            created INTEGER NOT NULL
        );

        CREATE TABLE IF NOT EXISTS github_project_links (
            project_id TEXT PRIMARY KEY,
            repo TEXT NOT NULL,
            default_branch TEXT NOT NULL DEFAULT 'main',
            status TEXT NOT NULL DEFAULT 'ready',
            error TEXT NOT NULL DEFAULT '',
            updated_at INTEGER NOT NULL
        );

        CREATE TABLE IF NOT EXISTS quota_pace_history (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            provider TEXT NOT NULL,
            window_key TEXT NOT NULL,
            used_pct REAL NOT NULL,
            resets_at_ms INTEGER NOT NULL,
            read_at INTEGER NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_quota_pace_history_lookup
            ON quota_pace_history(provider, window_key, read_at DESC);

        CREATE TABLE IF NOT EXISTS quota_checks (
            provider TEXT PRIMARY KEY,
            checked_at INTEGER NOT NULL,
            ok INTEGER NOT NULL,
            note TEXT NOT NULL DEFAULT ''
        );",
    )?;
    let v6_applied: Option<i64> = c
        .query_row(
            "SELECT version FROM schema_migrations WHERE version = 6",
            [],
            |r| r.get(0),
        )
        .optional()?;
    if v6_applied.is_none() {
        c.execute(
            "INSERT OR IGNORE INTO schema_migrations (version, applied_at) VALUES (6, ?1)",
            params![now_ms()],
        )?;
    }

    ensure_column(c, "steering_queue", "worktree_label", "TEXT")?;
    ensure_column(c, "steering_queue", "checkout_key", "TEXT")?;
    ensure_column(c, "steering_queue", "delivered_run_id", "TEXT")?;
    ensure_column(c, "steering_queue", "auto_drain", "INTEGER NOT NULL DEFAULT 0")?;
    ensure_column(c, "folder_leases", "run_id", "TEXT")?;
    ensure_column(c, "github_pending_links", "repo_id", "INTEGER")?;
    ensure_column(c, "triage_items", "run_id", "TEXT")?;
    ensure_column(c, "runs", "handoff_source_id", "TEXT")?;
    ensure_column(c, "runs", "git_evidence_json", "TEXT")?;
    ensure_column(c, "runs", "handoff_request_id", "TEXT")?;
    ensure_column(c, "runs", "worktree_label", "TEXT")?;
    ensure_column(c, "runs", "execution_owner", "TEXT")?;
    ensure_column(c, "runs", "checkpoint_at", "INTEGER")?;
    ensure_column(c, "runs", "checkpoint_stage", "TEXT")?;
    ensure_column(c, "runs", "request_message_id", "TEXT")?;
    ensure_column(c, "runs", "provider_pid", "INTEGER")?;
    ensure_column(c, "runs", "checkout_key", "TEXT")?;
    ensure_column(c, "runs", "routing_json", "TEXT")?;
    ensure_column(c, "runs", "base_commit", "TEXT")?;
    ensure_column(c, "runs", "resumed_from", "TEXT")?;
    c.execute_batch(
        "CREATE UNIQUE INDEX IF NOT EXISTS idx_run_continuation
         ON runs(resumed_from) WHERE resumed_from IS NOT NULL;",
    )?;
    c.execute_batch(
        "CREATE INDEX IF NOT EXISTS idx_running_run_owner
         ON runs(execution_owner) WHERE status = 'running';",
    )?;
    c.execute_batch(
        "CREATE UNIQUE INDEX IF NOT EXISTS idx_runs_handoff_request
         ON runs(thread_id, handoff_request_id) WHERE handoff_request_id IS NOT NULL;",
    )?;

    // Idempotent startup cleanup for stale pre-Wave-5.1 Decisions cards caused by
    // guided setup prompts or non-Git folder diff warnings.
    c.execute(
        "UPDATE triage_items
         SET status = 'Dismissed', decision = 'dismissed', updated_at = ?1
         WHERE decision IN ('', 'pending')
           AND (
             title LIKE 'Review needed: [guided:%'
             OR title LIKE 'Ready for review: [guided:%'
             OR summary LIKE 'Git diff check unavailable%'
           )",
        params![now_ms()],
    )?;

    Ok(())
}

/// Safely adds a column if it does not yet exist (additive-only guarantee).
pub fn ensure_column(c: &Connection, table: &str, col: &str, def: &str) -> DbResult<()> {
    let mut stmt = c.prepare(&format!("PRAGMA table_info({table})"))?;
    let existing: Vec<String> = stmt
        .query_map([], |r| r.get::<_, String>(1))?
        .collect::<Result<Vec<_>, _>>()?;
    if !existing.iter().any(|name| name == col) {
        c.execute(&format!("ALTER TABLE {table} ADD COLUMN {col} {def}"), [])?;
    }
    Ok(())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Project {
    pub id: String,
    pub name: String,
    pub path: String,
    pub repo_url: String,
    pub default_branch: String,
    pub protected_branch: String,
    pub environment: String,
    pub archived: bool,
    pub pinned: bool,
    pub inherit_cli_connectors: bool,
    pub worktree_include: String,
    pub shared_cache_paths: Vec<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Thread {
    pub id: String,
    pub project_id: String,
    pub title: String,
    pub mode: String,
    pub model: String,
    pub effort: String,
    #[serde(default)]
    pub executor_model: String,
    #[serde(default)]
    pub executor_effort: String,
    #[serde(default)]
    pub parent_thread_id: String,
    #[serde(default)]
    pub forked_from_message_id: String,
    #[serde(default)]
    pub fork_label: String,
    pub shield_mode: String,
    pub worktree_path: String,
    pub branch: String,
    pub status: String,
    pub triage_status: String,
    pub provider: String,
    pub pinned: bool,
    pub archived: bool,
    pub unread: bool,
    pub tokens_used: i64,
    pub context_window: i64,
    pub sort_order: i64,
    pub plan_checklist: Vec<String>,
    pub test_status: String,
    pub created_at: i64,
    pub updated_at: i64,
    pub last_prompt_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatMessage {
    pub id: String,
    pub thread_id: String,
    pub role: String,
    pub author: String,
    pub content: String,
    pub kind: String,
    pub metadata: serde_json::Value,
    pub tokens: i64,
    pub created_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Checkpoint {
    pub id: String,
    pub thread_id: String,
    pub turn: i64,
    pub ref_name: String,
    pub commit_sha: String,
    pub label: String,
    pub summary: String,
    pub files: Vec<String>,
    pub created_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Artifact {
    pub id: String,
    pub project_id: String,
    pub thread_id: String,
    pub title: String,
    pub kind: String,
    pub path: String,
    pub mime_type: String,
    pub content: String,
    pub preview_url: String,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompactionRecord {
    pub id: String,
    pub thread_id: String,
    pub before_tokens: i64,
    pub after_tokens: i64,
    pub trigger_reason: String,
    pub pinned_plan: Vec<String>,
    pub pinned_rules: Vec<String>,
    pub modified_files: Vec<String>,
    pub pending_approvals: Vec<String>,
    pub test_status: String,
    pub summary: String,
    pub created_at: i64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migrations_are_idempotent_and_create_all_tables() {
        let dir = std::env::temp_dir().join(format!("vc-db-test-{}", uuid::Uuid::new_v4()));
        let db = Db::open_in_dir(&dir).unwrap();
        // Run migrations a second time to verify additive idempotency
        db.with(migrate).unwrap();
        let tables = db.table_names().unwrap();
        for expected in [
            "projects",
            "threads",
            "messages",
            "checkpoints",
            "hive_posts",
            "folder_leases",
            "schedules",
            "artifacts",
            "compactions",
            "triage_items",
        ] {
            assert!(
                tables.iter().any(|t| t == expected),
                "missing table {expected}, found: {tables:?}"
            );
        }
        // Verify WAL mode is active
        let mode: String = db
            .with(|c| Ok(c.query_row("PRAGMA journal_mode", [], |r| r.get(0))?))
            .unwrap();
        assert_eq!(mode.to_lowercase(), "wal");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn additive_migration_adds_projects_pinned_column_to_legacy_db() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE projects (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                path TEXT NOT NULL,
                default_branch TEXT NOT NULL DEFAULT 'main',
                archived INTEGER NOT NULL DEFAULT 0,
                created_at INTEGER NOT NULL,
                updated_at INTEGER NOT NULL
            );
            INSERT INTO projects (id, name, path, created_at, updated_at)
            VALUES ('proj_legacy', 'Legacy', '/tmp/legacy', 1, 1);",
        )
        .unwrap();
        migrate(&conn).unwrap();
        let pinned: i64 = conn
            .query_row(
                "SELECT pinned FROM projects WHERE id = 'proj_legacy'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(pinned, 0);
    }

    #[test]
    fn additive_migration_adds_thread_executor_columns_to_legacy_db() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE threads (
                id TEXT PRIMARY KEY,
                project_id TEXT NOT NULL,
                title TEXT NOT NULL,
                mode TEXT NOT NULL DEFAULT 'Quick',
                model TEXT NOT NULL DEFAULT 'claude-sonnet-4-6',
                effort TEXT NOT NULL DEFAULT 'medium',
                shield_mode TEXT NOT NULL DEFAULT 'Balanced',
                worktree_path TEXT NOT NULL DEFAULT 'main',
                branch TEXT NOT NULL DEFAULT 'main',
                status TEXT NOT NULL DEFAULT 'idle',
                triage_status TEXT NOT NULL DEFAULT 'Active',
                provider TEXT NOT NULL DEFAULT 'claude',
                pinned INTEGER NOT NULL DEFAULT 0,
                archived INTEGER NOT NULL DEFAULT 0,
                unread INTEGER NOT NULL DEFAULT 0,
                tokens_used INTEGER NOT NULL DEFAULT 0,
                context_window INTEGER NOT NULL DEFAULT 200000,
                created_at INTEGER NOT NULL,
                updated_at INTEGER NOT NULL,
                last_prompt_at INTEGER NOT NULL DEFAULT 0
            );
            INSERT INTO threads (id, project_id, title, created_at, updated_at)
            VALUES ('thr_legacy', 'default', 'Legacy Chat', 1, 1);",
        )
        .unwrap();
        migrate(&conn).unwrap();
        let (exec_model, exec_effort, parent_id, fork_msg, fork_label): (
            String,
            String,
            String,
            String,
            String,
        ) = conn
            .query_row(
                "SELECT executor_model, executor_effort, parent_thread_id, forked_from_message_id, fork_label FROM threads WHERE id = 'thr_legacy'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )
            .unwrap();
        assert_eq!(exec_model, "");
        assert_eq!(exec_effort, "");
        assert_eq!(parent_id, "");
        assert_eq!(fork_msg, "");
        assert_eq!(fork_label, "");
    }

    #[test]
    fn migrate_auto_dismisses_stale_guided_and_non_git_triage_cards() {
        let conn = Connection::open_in_memory().unwrap();
        migrate(&conn).unwrap();
        conn.execute_batch(
            "INSERT INTO triage_items (id, project_id, thread_id, worker, title, summary, status, decision, created_at, updated_at)
             VALUES
               ('tri_guided_1', 'default', 'thr_1', 'orchestrator.verify', 'Review needed: [guided:/lead-setup]', 'ok', 'Needs OK', 'pending', 1, 1),
               ('tri_guided_2', 'default', 'thr_1', 'orchestrator.verify', 'Ready for review: [guided:/fleet]', 'ok', 'Active', '', 1, 1),
               ('tri_nongit', 'default', 'thr_1', 'orchestrator.verify', 'Review needed: Build game', 'Git diff check unavailable: not a git repo', 'Needs OK', 'pending', 1, 1),
               ('tri_real', 'default', 'thr_1', 'orchestrator.verify', 'Review needed: Production deploy', '2 tracked files changed', 'Needs OK', 'pending', 1, 1);",
        )
        .unwrap();
        migrate(&conn).unwrap();
        let state = |id: &str| -> (String, String) {
            conn.query_row(
                "SELECT status, decision FROM triage_items WHERE id = ?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap()
        };
        assert_eq!(state("tri_guided_1"), ("Dismissed".into(), "dismissed".into()));
        assert_eq!(state("tri_guided_2"), ("Dismissed".into(), "dismissed".into()));
        assert_eq!(state("tri_nongit"), ("Dismissed".into(), "dismissed".into()));
        assert_eq!(state("tri_real"), ("Needs OK".into(), "pending".into()));
    }
}
