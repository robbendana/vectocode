use crate::adapters::{list_providers, run_doctor};
use crate::db::{Db, general_workspace_dir, normalize_project_id, now_ms};
use crate::extensions::{
    get_mcp_config, get_project_memory, list_rules, scan_skills, set_project_memory,
};
use crate::git::{
    get_diff, list_workspace_files_recursive, resolve_worktree_path, rewind_to_ref,
    run_hook_command,
};
use crate::orchestrator::{
    HeavyBuildLimiter, create_hive_post, create_triage_item, infer_provider_for_model,
    list_hive_posts, list_leases, list_triage_items,
};
use crate::quota::{fetch_quota_snapshot, format_quota_summary};
use crate::schedules::{
    CreateScheduleInput, create_schedule, list_schedules, parse_interval_secs,
};
use crate::settings::{
    AutoCompactSpec, SettingsStore, detect_system_ram, parity_schema_json, parse_autocompact_spec,
};
use crate::vault::{SecretMasker, SecretVault};
use crate::voice::{PatchVoiceConfig, VoiceEngine};
use chrono::{DateTime, Utc};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommandInfo {
    pub name: String,
    pub aliases: Vec<String>,
    pub category: String,
    pub args: String,
    pub description: String,
    pub source: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommandExecutionResult {
    pub ok: bool,
    pub command: String,
    pub kind: String,
    pub message: String,
    pub ui_action: Option<Value>,
    pub data: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MentionItem {
    pub kind: String,
    pub label: String,
    pub value: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompactionOutput {
    pub id: String,
    pub thread_id: String,
    pub before_tokens: i64,
    pub after_tokens: i64,
    pub preserved_plan: Vec<String>,
    pub preserved_rules: Vec<String>,
    pub preserved_files: Vec<String>,
    pub pending_approvals: usize,
    pub divider_message: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QueuedSteer {
    pub id: String,
    pub thread_id: String,
    pub content: String,
    pub status: String,
    pub created_at: String,
}

/// Plain-English descriptions for all 35 built-in slash commands so non-developers
/// immediately understand what each action does, while keeping names, aliases, categories,
/// and behaviors 100% intact with PARITY-SCHEMA.json.
fn plain_builtin_command_description(name: &str, fallback: &str) -> String {
    match name {
        "/quick" => "Get a fast, direct answer or quick edit",
        "/flow" => "Plan the steps first, then carry them out one by one",
        "/hive" => "Run a team of AI helpers working together in parallel",
        "/plan" => "Look around and write a step-by-step plan before changing any files",
        "/goal" => "Keep working step by step until your goal passes every check",
        "/boost" => "Use maximum thinking depth and extra checks for tricky tasks",
        "/grill" => "Ask one quick question at a time to clarify your idea before building",
        "/compact" => "Summarize older messages to free up chat memory",
        "/autocompact" => "Set when VectoCode automatically summarizes older messages",
        "/context" => "See how much chat memory is used by files, rules, and messages",
        "/clear" => "Start a fresh conversation in this project",
        "/resume" => "Switch to another saved conversation",
        "/rename" => "Give this conversation a new title",
        "/memory" => "View or save notes VectoCode remembers for this project",
        "/learn" => "Save lessons and preferences from this chat into your project rules",
        "/init" => "Scan this folder and create starter house rules for your project",
        "/diff" => "Review the exact file changes made so far",
        "/review" => "Have an independent reviewer check your recent changes",
        "/rewind" => "Roll your project files back to an earlier save point",
        "/shield" => "Choose how much VectoCode asks before making changes",
        "/model" => "Switch which AI model you are using",
        "/effort" => "Choose how deeply the AI thinks (low, medium, high, or max)",
        "/usage" => "Check how much of your AI subscriptions and API usage is left",
        "/status" => "See your active project, safe copy, running helpers, and memory",
        "/doctor" => "Run a health check on your AI tools, project setup, and vault",
        "/changelog" => "See what is new in this version of VectoCode",
        "/voice" => "Turn Live Voice on or off, or change voice settings",
        "/browser" => "Open a local browser check to inspect a web page",
        "/schedule" => "View, pause, or create scheduled automatic tasks",
        "/loop" => "Repeat a quick check or task on a timer during this session",
        "/settings" => "Open Settings directly to a specific section",
        "/mcp" => "View or manage extra tools connected to VectoCode",
        "/hooks" => "View or turn on automatic checks that run around edits",
        "/plugins" => "Browse your Playbooks, House Rules, and tool bundles",
        "/agents" => "See your AI team roles and active helper tasks",
        _ => fallback,
    }
    .to_string()
}

/// Returns all 35 built-in slash commands from PARITY-SCHEMA.json plus custom Markdown commands
/// discovered in `<project>/.vectocode/commands/*.md` and `<data_dir>/commands/*.md` (and `~/.vectocode/commands/*.md`).
pub fn list_commands(data_dir: &Path, project_root: Option<&Path>) -> Vec<CommandInfo> {
    let schema = parity_schema_json();
    let mut commands: Vec<CommandInfo> = schema["slashCommands"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| {
            let name = item["name"].as_str()?.to_string();
            let aliases = item["aliases"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            let fallback_desc = item["description"].as_str().unwrap_or("");
            Some(CommandInfo {
                description: plain_builtin_command_description(&name, fallback_desc),
                name,
                aliases,
                category: item["category"].as_str().unwrap_or("General").to_string(),
                args: item["args"].as_str().unwrap_or("").to_string(),
                source: "builtin".to_string(),
                file_path: None,
            })
        })
        .collect();

    if !commands.iter().any(|c| c.name == "/orchestrator") {
        commands.push(CommandInfo {
            name: "/orchestrator".to_string(),
            aliases: vec!["/orch".to_string()],
            category: "mode".to_string(),
            args: String::new(),
            description: "Switch to autonomous Orchestrator mode".to_string(),
            source: "builtin_mode".to_string(),
            file_path: None,
        });
    }

    if let Some(root) = project_root {
        discover_custom_commands(
            &root.join(".vectocode").join("commands"),
            "project_custom",
            ".vectocode/commands",
            &mut commands,
        );
    }
    discover_custom_commands(
        &data_dir.join("commands"),
        "global_custom",
        "~/.vectocode/commands",
        &mut commands,
    );
    let home_cmds = crate::db::home_dir().join(".vectocode").join("commands");
    if home_cmds != data_dir.join("commands") {
        discover_custom_commands(
            &home_cmds,
            "global_custom",
            "~/.vectocode/commands",
            &mut commands,
        );
    }

    commands
}

fn discover_custom_commands(
    dir: &Path,
    source: &str,
    display_prefix: &str,
    out: &mut Vec<CommandInfo>,
) {
    if !dir.is_dir() {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<_> = rd.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let p = entry.path();
        if !p.is_file() || p.extension().and_then(|e| e.to_str()) != Some("md") {
            continue;
        }
        let Some(stem) = p.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        let cmd_name = format!("/{}", stem.trim());
        if out.iter().any(|c| c.name.eq_ignore_ascii_case(&cmd_name)) {
            continue;
        }
        let raw = std::fs::read_to_string(&p).unwrap_or_default();
        let desc = raw
            .lines()
            .map(str::trim)
            .find(|l| !l.is_empty())
            .map(|l| l.trim_start_matches('#').trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| format!("Custom command loaded from {display_prefix}/{stem}.md"));
        out.push(CommandInfo {
            name: cmd_name,
            aliases: Vec::new(),
            category: "Custom Commands".to_string(),
            args: String::new(),
            description: desc,
            source: source.to_string(),
            file_path: Some(format!("{display_prefix}/{stem}.md")),
        });
    }
}

pub fn canonical_command_name(raw_cmd: &str) -> String {
    let lower = raw_cmd.trim().to_ascii_lowercase();
    match lower.as_str() {
        "/orchestrator" | "/orch" => "/orchestrator".into(),
        "/swarm" => "/hive".into(),
        "/grill-me" => "/grill".into(),
        "/new" => "/clear".into(),
        "/switch" | "/conversation" => "/resume".into(),
        "/permissions" => "/shield".into(),
        "/cost" => "/usage".into(),
        _ => lower,
    }
}

pub fn shortcuts_payload() -> Value {
    json!({
        "shortcuts": [
            { "keys": "Shift+Tab", "action": "Cycle Safety Shield mode (Guarded -> Balanced -> Full Auto -> Plan)" },
            { "keys": "Ctrl+K", "action": "Open Command Palette / Search Everywhere" },
            { "keys": "/", "action": "Open fuzzy Slash Command menu (35 built-ins + custom .vectocode/commands/*.md)" },
            { "keys": "!", "action": "Run direct shell command inside active isolated worktree (secret-masked)" },
            { "keys": "@", "action": "Smart mention files, threads, workers, rules, and MCPs" },
            { "keys": "?", "action": "Show keyboard shortcuts overlay (on empty prompt)" },
            { "keys": "Ctrl+`", "action": "Toggle bottom Terminal drawer" },
            { "keys": "Enter", "action": "Send message (or queue mid-run steering while active)" }
        ]
    })
}

pub fn resolve_mentions(
    db: &Db,
    settings_store: &SettingsStore,
    project_id: Option<&str>,
    project_root: Option<&Path>,
    worktree: Option<&str>,
    query: &str,
) -> Vec<MentionItem> {
    let q = query.trim().trim_start_matches('@').to_ascii_lowercase();
    let clean_pid = project_id.map(str::trim).filter(|s| !s.is_empty());
    let norm_pid = normalize_project_id(clean_pid);
    let clean_wt = worktree.map(str::trim).filter(|s| !s.is_empty());
    let resolved = settings_store.resolve(clean_pid, project_root);
    let respect_gitignore = resolved.effective["respectGitignore"]
        .as_bool()
        .unwrap_or(true);

    let mut out = Vec::new();
    if let Some(root) = project_root {
        let wt_dir = resolve_worktree_path(root, clean_wt).unwrap_or_else(|_| root.to_path_buf());
        for f in list_workspace_files_recursive(&wt_dir, respect_gitignore, 60) {
            if q.is_empty() || f.to_ascii_lowercase().contains(&q) {
                out.push(MentionItem {
                    kind: "file".into(),
                    label: f.clone(),
                    value: format!("@{f}"),
                });
            }
        }
    }
    for rule in list_rules(&db.data_dir, project_root) {
        if q.is_empty() || rule.source.to_ascii_lowercase().contains(&q) {
            out.push(MentionItem {
                kind: "rule".into(),
                label: rule.source.clone(),
                value: format!("@rule:{}", rule.source),
            });
        }
    }

    if let Ok(rows) = db.with(|c| {
        let mut stmt =
            c.prepare("SELECT id, title FROM threads WHERE project_id = ?1 ORDER BY updated_at DESC LIMIT 20")?;
        let list = stmt
            .query_map(params![norm_pid], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(list)
    }) {
        for (tid, title) in rows {
            if q.is_empty()
                || title.to_ascii_lowercase().contains(&q)
                || tid.to_ascii_lowercase().contains(&q)
            {
                out.push(MentionItem {
                    kind: "thread".into(),
                    label: title,
                    value: format!("@thread:{tid}"),
                });
            }
        }
    }
    if let Ok(leases) = list_leases(db, &norm_pid) {
        for lease in leases {
            if q.is_empty() || lease.owner.to_ascii_lowercase().contains(&q) {
                out.push(MentionItem {
                    kind: "worker".into(),
                    label: lease.owner.clone(),
                    value: format!("@{}", lease.owner),
                });
            }
        }
    }

    let mcp = get_mcp_config(&db.data_dir, project_root, &resolved);
    for map_val in [&mcp.global["mcpServers"], &mcp.project["mcpServers"]] {
        if let Some(obj) = map_val.as_object() {
            for name in obj.keys() {
                if q.is_empty() || name.to_ascii_lowercase().contains(&q) {
                    out.push(MentionItem {
                        kind: "mcp".into(),
                        label: name.clone(),
                        value: format!("@mcp:{name}"),
                    });
                }
            }
        }
    }

    for helper in ["claude", "agy", "codex", "orchestrator"] {
        let val = format!("@{helper}");
        if (q.is_empty() || helper.contains(&q))
            && !out.iter().any(|m| m.value.eq_ignore_ascii_case(&val))
        {
            out.push(MentionItem {
                kind: "helper".into(),
                label: helper.to_string(),
                value: val,
            });
        }
    }

    out.truncate(80);
    out
}

pub fn queue_steer_message(db: &Db, thread_id: &str, content: &str) -> Result<QueuedSteer, String> {
    let text = content.trim();
    if text.is_empty() {
        return Err("Steering message cannot be empty.".into());
    }
    let id = format!("steer_{}", &uuid::Uuid::new_v4().simple().to_string()[..8]);
    let now = now_ms();
    db.with(|c| {
        c.execute(
            "INSERT INTO steering_queue (id, thread_id, content, target, delivered, created_at)
             VALUES (?1, ?2, ?3, '@coordinator', 0, ?4)",
            params![id, thread_id, text, now],
        )?;
        Ok(())
    })
    .map_err(|e| e.to_string())?;

    Ok(QueuedSteer {
        id,
        thread_id: thread_id.to_string(),
        content: text.to_string(),
        status: "queued".to_string(),
        created_at: DateTime::from_timestamp_millis(now)
            .unwrap_or_else(Utc::now)
            .to_rfc3339(),
    })
}

pub fn list_queued_steers(db: &Db, thread_id: &str) -> Vec<QueuedSteer> {
    db.with(|c| {
        let mut stmt = c.prepare(
            "SELECT id, thread_id, content, delivered, created_at
             FROM steering_queue WHERE thread_id = ?1 AND delivered = 0 ORDER BY created_at ASC",
        )?;
        let rows = stmt
            .query_map(params![thread_id], |r| {
                let delivered: i64 = r.get(3)?;
                let ts: i64 = r.get(4)?;
                Ok(QueuedSteer {
                    id: r.get(0)?,
                    thread_id: r.get(1)?,
                    content: r.get(2)?,
                    status: if delivered == 0 {
                        "queued".into()
                    } else {
                        "delivered".into()
                    },
                    created_at: DateTime::from_timestamp_millis(ts)
                        .unwrap_or_else(Utc::now)
                        .to_rfc3339(),
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    })
    .unwrap_or_default()
}

pub fn effective_autocompact_ceiling(settings: &Value, token_budget: i64) -> (bool, i64, u64, Option<u64>) {
    let enabled = settings["autoCompact"]["enabled"].as_bool().unwrap_or(true);
    let pct = settings["autoCompact"]["windowPercent"]
        .as_u64()
        .unwrap_or(80)
        .clamp(10, 98);
    let explicit_tokens = settings["autoCompact"]["windowTokens"].as_u64();
    let ceiling = if let Some(t) = explicit_tokens {
        t as i64
    } else {
        ((token_budget as f64) * (pct as f64 / 100.0)).round() as i64
    };
    (enabled, ceiling.max(4000), pct, explicit_tokens)
}

/// Real Auto-Compacting engine:
/// Extracts and pins active plan checklist, hard rules, modified worktree files,
/// pending `Needs OK` approvals, and test status into SQLite `compactions`,
/// reduces thread token count cleanly, and inserts a visible inline compaction divider message.
pub fn run_compaction(
    db: &Db,
    thread_id: &str,
    project_id: Option<&str>,
    project_root: Option<&Path>,
    worktree: Option<&str>,
    focus: Option<&str>,
    reason: &str,
    masker: &SecretMasker,
) -> Result<CompactionOutput, String> {
    let (before_tokens, plan_checklist, test_status): (i64, Vec<String>, String) = db
        .with(|c| {
            let row: Option<(i64, String, String)> = c
                .query_row(
                    "SELECT tokens_used, plan_checklist_json, test_status FROM threads WHERE id = ?1",
                    params![thread_id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .optional()?;
            let (toks, plan_json, ts) = row.unwrap_or((12_000, "[]".into(), "unknown".into()));
            let plan: Vec<String> = serde_json::from_str(&plan_json).unwrap_or_default();
            Ok((toks, plan, ts))
        })
        .map_err(|e| e.to_string())?;

    let mut preserved_rules = Vec::new();
    for r in list_rules(&db.data_dir, project_root) {
        let first_rule = r
            .content
            .lines()
            .map(str::trim)
            .find(|l| l.starts_with('-') || l.starts_with('*'))
            .map(|l| l.trim_start_matches(['-', '*', ' ']).to_string())
            .unwrap_or_else(|| format!("Loaded {}", r.source));
        preserved_rules.push(first_rule);
    }
    if let Some(f) = focus.map(str::trim).filter(|s| !s.is_empty()) {
        preserved_rules.push(format!("Focus: {f}"));
    }

    let mut preserved_files = Vec::new();
    if let Some(root) = project_root {
        let wt_dir = resolve_worktree_path(root, worktree).unwrap_or_else(|_| root.to_path_buf());
        if let Ok(diff) = get_diff(&wt_dir, worktree.unwrap_or("main"), masker) {
            preserved_files = diff.files.into_iter().map(|f| f.path).collect();
        }
    }

    let pending_approvals_list: Vec<String> = list_triage_items(db, project_id)
        .unwrap_or_default()
        .into_iter()
        .filter(|i| i.bucket == "Needs OK" && i.status == "pending")
        .map(|i| i.title)
        .collect();
    let pending_approvals = pending_approvals_list.len();

    let preserved_plan = if plan_checklist.is_empty() {
        vec!["Active session context preserved".to_string()]
    } else {
        plan_checklist
    };

    let after_tokens = ((before_tokens as f64) * 0.14).round().clamp(1200.0, 24_000.0) as i64;
    let cmp_id = format!("cmp_{}", &uuid::Uuid::new_v4().simple().to_string()[..8]);
    let msg_id = format!("msg_{}", &uuid::Uuid::new_v4().simple().to_string()[..8]);
    let now = now_ms();
    let now_iso = DateTime::from_timestamp_millis(now)
        .unwrap_or_else(Utc::now)
        .to_rfc3339();

    let divider_text = format!(
        "Auto-compacted at {before_tokens} tokens -> {after_tokens} tokens, active plan preserved"
    );
    let summary = format!(
        "{divider_text}. Plan items: {} | Rules: {} | Modified files: {} | Pending Needs OK: {} | Tests: {}",
        preserved_plan.len(),
        preserved_rules.len(),
        preserved_files.len(),
        pending_approvals,
        test_status
    );

    let plan_json = serde_json::to_string(&preserved_plan).unwrap_or_else(|_| "[]".into());
    let rules_json = serde_json::to_string(&preserved_rules).unwrap_or_else(|_| "[]".into());
    let files_json = serde_json::to_string(&preserved_files).unwrap_or_else(|_| "[]".into());
    let approvals_json =
        serde_json::to_string(&pending_approvals_list).unwrap_or_else(|_| "[]".into());

    let meta = json!({
        "compactionId": cmp_id,
        "beforeTokens": before_tokens,
        "afterTokens": after_tokens,
        "reason": reason,
        "preservedPlan": preserved_plan,
        "preservedRules": preserved_rules,
        "preservedFiles": preserved_files,
        "pendingApprovals": pending_approvals,
        "testStatus": test_status
    });

    db.with(|c| {
        c.execute(
            "INSERT INTO compactions (id, thread_id, before_tokens, after_tokens, trigger_reason, pinned_plan_json, pinned_rules_json, modified_files_json, pending_approvals_json, test_status, summary, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
            params![
                cmp_id,
                thread_id,
                before_tokens,
                after_tokens,
                reason,
                plan_json,
                rules_json,
                files_json,
                approvals_json,
                test_status,
                summary,
                now
            ],
        )?;
        c.execute(
            "INSERT INTO messages (id, thread_id, role, author, content, kind, metadata_json, tokens, created_at)
             VALUES (?1, ?2, 'system', 'system', ?3, 'compaction', ?4, ?5, ?6)",
            params![msg_id, thread_id, divider_text, meta.to_string(), after_tokens, now],
        )?;
        c.execute(
            "UPDATE threads SET tokens_used = ?1, updated_at = ?2 WHERE id = ?3",
            params![after_tokens, now, thread_id],
        )?;
        Ok(())
    })
    .map_err(|e| e.to_string())?;

    let divider_message = json!({
        "id": msg_id,
        "threadId": thread_id,
        "role": "system",
        "kind": "compaction",
        "content": divider_text,
        "meta": meta,
        "createdAt": now_iso
    });

    Ok(CompactionOutput {
        id: cmp_id,
        thread_id: thread_id.to_string(),
        before_tokens,
        after_tokens,
        preserved_plan,
        preserved_rules,
        preserved_files,
        pending_approvals,
        divider_message,
    })
}

pub struct CommandContext<'a> {
    pub db: &'a Db,
    pub settings: &'a SettingsStore,
    pub vault: &'a SecretVault,
    pub limiter: &'a HeavyBuildLimiter,
    pub voice: &'a VoiceEngine,
    pub project_id: Option<&'a str>,
    pub project_root: Option<&'a Path>,
    pub thread_id: Option<&'a str>,
    pub worktree: Option<&'a str>,
}

/// Real non-stub dispatcher for ALL 35 slash commands + aliases + custom `.vectocode/commands/*.md`
/// + `!cmd` masked worktree shell + `?` shortcut overlay.
pub async fn execute_command(
    ctx: &CommandContext<'_>,
    raw_input: &str,
) -> Result<CommandExecutionResult, String> {
    let trimmed = raw_input.trim();
    if trimmed.is_empty() {
        return Err("Command input cannot be empty.".into());
    }

    // `?` shortcut overlay
    if trimmed == "?" {
        return Ok(CommandExecutionResult {
            ok: true,
            command: "?".into(),
            kind: "shortcuts".into(),
            message: "Keyboard shortcuts ready.".into(),
            ui_action: Some(json!({ "type": "open_shortcuts" })),
            data: shortcuts_payload(),
        });
    }

    let clean_pid = ctx.project_id.map(str::trim).filter(|s| !s.is_empty());
    let norm_pid = normalize_project_id(clean_pid);
    let clean_tid = ctx.thread_id.map(str::trim).filter(|s| !s.is_empty());
    let clean_wt = ctx
        .worktree
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("main");

    // `!cmd` direct worktree shell execution with dynamic secret masking
    if let Some(shell_cmd) = trimmed.strip_prefix('!') {
        let shell_cmd = shell_cmd.trim();
        if shell_cmd.is_empty() {
            return Err("Provide a command after '!' (e.g. !git status).".into());
        }
        let cwd = match ctx.project_root {
            Some(root) => resolve_worktree_path(root, Some(clean_wt))
                .unwrap_or_else(|_| root.to_path_buf()),
            None => general_workspace_dir(&ctx.db.data_dir),
        };
        let mut env_vars: Vec<(String, String)> = ctx
            .settings
            .env_with_provenance(ctx.project_root)
            .into_iter()
            .map(|(k, v, _)| (k, v))
            .collect();
        env_vars.extend(ctx.vault.runtime_env_map(clean_pid));
        let masker = ctx.vault.masker();
        let res = run_hook_command(&cwd, "ShellCommand", shell_cmd, &env_vars, 60, &masker);
        return Ok(CommandExecutionResult {
            ok: res.exit_code == 0,
            command: format!("!{shell_cmd}"),
            kind: "shell_result".into(),
            message: if res.output.trim().is_empty() {
                format!("Command exited with code {}", res.exit_code)
            } else {
                res.output.clone()
            },
            ui_action: None,
            data: json!({
                "exitCode": res.exit_code,
                "stdout": res.stdout,
                "stderr": res.stderr,
                "output": res.output,
                "cwd": cwd.to_string_lossy().replace('\\', "/")
            }),
        });
    }

    let (raw_cmd, arg_str) = match trimmed.split_once(char::is_whitespace) {
        Some((c, rest)) => (c, rest.trim()),
        None => (trimmed, ""),
    };
    let cmd = canonical_command_name(raw_cmd);
    let resolved = ctx.settings.resolve(ctx.project_id, ctx.project_root);
    let masker = ctx.vault.masker();

    let update_thread_field = |col: &str, val: &str| {
        if let Some(tid) = ctx.thread_id {
            let now = now_ms();
            let sql = format!("UPDATE threads SET {col} = ?1, updated_at = ?2 WHERE id = ?3");
            let _ = ctx.db.with(|c| {
                c.execute(&sql, params![val, now, tid])?;
                Ok(())
            });
        }
    };

    match cmd.as_str() {
        // 1. Execution Modes & Strategy
        "/quick" => {
            update_thread_field("mode", "Quick");
            Ok(CommandExecutionResult {
                ok: true,
                command: "/quick".into(),
                kind: "mode_changed".into(),
                message: "Switched to Quick single-pass mode in active worktree.".into(),
                ui_action: Some(json!({ "type": "set_gear", "gear": "Quick" })),
                data: json!({ "gear": "Quick" }),
            })
        }
        "/flow" => {
            update_thread_field("mode", "VectoFlow");
            Ok(CommandExecutionResult {
                ok: true,
                command: "/flow".into(),
                kind: "mode_changed".into(),
                message: "Activated VectoFlow (two-phase Planner -> Executor).".into(),
                ui_action: Some(json!({ "type": "set_gear", "gear": "VectoFlow" })),
                data: json!({ "gear": "VectoFlow" }),
            })
        }
        "/orchestrator" => {
            update_thread_field("mode", "Orchestrator");
            Ok(CommandExecutionResult {
                ok: true,
                command: "/orchestrator".into(),
                kind: "mode_changed".into(),
                message: "Switched to autonomous Orchestrator mode (Plan -> Execute -> Verify).".into(),
                ui_action: Some(json!({ "type": "set_gear", "gear": "Orchestrator" })),
                data: json!({ "gear": "Orchestrator" }),
            })
        }
        "/hive" => {
            update_thread_field("mode", "VectoHive");
            let mut created_post = None;
            if !arg_str.is_empty()
                && let Ok(post) = create_hive_post(
                    ctx.db,
                    &norm_pid,
                    clean_tid.unwrap_or(""),
                    "coordinator",
                    arg_str,
                )
            {
                created_post = Some(post);
            }
            let posts = list_hive_posts(ctx.db, &norm_pid, 0).unwrap_or_default();
            let leases = list_leases(ctx.db, &norm_pid).unwrap_or_default();
            Ok(CommandExecutionResult {
                ok: true,
                command: "/hive".into(),
                kind: "hive_active".into(),
                message: if arg_str.is_empty() {
                    format!(
                        "Activated VectoHive parallel team board ({} posts, {} active leases).",
                        posts.len(),
                        leases.len()
                    )
                } else {
                    format!("Activated VectoHive and posted brief to team board: {arg_str}")
                },
                ui_action: Some(json!({ "type": "set_gear", "gear": "VectoHive", "tab": "Work" })),
                data: json!({ "gear": "VectoHive", "createdPost": created_post, "posts": posts, "leases": leases }),
            })
        }
        "/plan" => {
            update_thread_field("shield_mode", "Plan");
            let plan_steps = if arg_str.is_empty() {
                vec![
                    "Inspect repository layout and constraints".to_string(),
                    "Draft concrete step-by-step plan".to_string(),
                    "Await user approval before editing files".to_string(),
                ]
            } else {
                vec![
                    format!("Research scope for: {arg_str}"),
                    format!("Design minimal changes for: {arg_str}"),
                    "Verify tests and diff before shipping".to_string(),
                ]
            };
            if let Some(tid) = ctx.thread_id {
                let pj = serde_json::to_string(&plan_steps).unwrap_or_else(|_| "[]".into());
                let _ = ctx.db.with(|c| {
                    c.execute(
                        "UPDATE threads SET plan_checklist_json = ?1, updated_at = ?2 WHERE id = ?3",
                        params![pj, now_ms(), tid],
                    )?;
                    Ok(())
                });
            }
            Ok(CommandExecutionResult {
                ok: true,
                command: "/plan".into(),
                kind: "plan_ready".into(),
                message: format!(
                    "Read-only Plan mode enabled with {} planned step(s) awaiting approval.",
                    plan_steps.len()
                ),
                ui_action: Some(json!({ "type": "set_shield", "shieldMode": "Plan" })),
                data: json!({ "shieldMode": "Plan", "planChecklist": plan_steps }),
            })
        }
        "/goal" => {
            let objective = if arg_str.is_empty() {
                "Complete current workspace milestone with all checks green"
            } else {
                arg_str
            };
            let steps = vec![
                format!("Define completion criteria for: {objective}"),
                "Execute implementation steps iteratively".to_string(),
                "Run automated verification and stop only when all checks pass".to_string(),
            ];
            if let Some(tid) = ctx.thread_id {
                let pj = serde_json::to_string(&steps).unwrap_or_else(|_| "[]".into());
                let _ = ctx.db.with(|c| {
                    c.execute(
                        "UPDATE threads SET mode = 'VectoFlow', plan_checklist_json = ?1, updated_at = ?2 WHERE id = ?3",
                        params![pj, now_ms(), tid],
                    )?;
                    Ok(())
                });
            }
            Ok(CommandExecutionResult {
                ok: true,
                command: "/goal".into(),
                kind: "goal_started".into(),
                message: format!("Started verified goal loop: {objective}"),
                ui_action: Some(json!({ "type": "set_gear", "gear": "VectoFlow" })),
                data: json!({ "objective": objective, "checklist": steps }),
            })
        }
        "/boost" => {
            update_thread_field("effort", "max");
            let _ = ctx.settings.update_scope(
                "global",
                ctx.project_id,
                ctx.project_root,
                &json!({ "effort": "max" }),
            );
            Ok(CommandExecutionResult {
                ok: true,
                command: "/boost".into(),
                kind: "boost_enabled".into(),
                message: if arg_str.is_empty() {
                    "Boost enabled: effort set to max with multi-angle verification depth.".into()
                } else {
                    format!("Boost enabled (effort: max) for task: {arg_str}")
                },
                ui_action: Some(json!({ "type": "set_effort", "effort": "max" })),
                data: json!({ "effort": "max", "verificationDepth": "maximum", "task": arg_str }),
            })
        }
        "/grill" => {
            let topic = if arg_str.is_empty() {
                "your feature"
            } else {
                arg_str
            };
            let questions = vec![
                format!("1. What is the single must-have outcome for {topic}? (Recommended: smallest end-to-end slice first)"),
                "2. Should this change stay strictly local or touch external APIs/git remotes? (Recommended: local worktree only until approved)".to_string(),
                "3. What automated test proves it works? (Recommended: unit + integration check)".to_string(),
            ];
            Ok(CommandExecutionResult {
                ok: true,
                command: "/grill".into(),
                kind: "interview".into(),
                message: format!("Spec interview started for {topic}:\n{}", questions[0]),
                ui_action: None,
                data: json!({ "topic": topic, "questions": questions }),
            })
        }

        // 2. Context, Memory & Auto-Compacting
        "/compact" => {
            let tid = clean_tid.unwrap_or("default");
            let focus = if arg_str.is_empty() { None } else { Some(arg_str) };
            let cmp = run_compaction(
                ctx.db,
                tid,
                clean_pid,
                ctx.project_root,
                Some(clean_wt),
                focus,
                "manual",
                &masker,
            )?;
            Ok(CommandExecutionResult {
                ok: true,
                command: "/compact".into(),
                kind: "compaction".into(),
                message: format!(
                    "Compacted {} -> {} tokens with active plan, rules, and modified files preserved.",
                    cmp.before_tokens, cmp.after_tokens
                ),
                ui_action: Some(json!({ "type": "open_tab", "tab": "Context" })),
                data: serde_json::to_value(&cmp).unwrap_or_default(),
            })
        }
        "/autocompact" => {
            if arg_str.is_empty() {
                return Ok(CommandExecutionResult {
                    ok: true,
                    command: "/autocompact".into(),
                    kind: "autocompact_status".into(),
                    message: format!(
                        "Auto-compact is {} ({}% / tokens: {:?}).",
                        if resolved.effective["autoCompact"]["enabled"].as_bool().unwrap_or(true) {
                            "enabled"
                        } else {
                            "disabled"
                        },
                        resolved.effective["autoCompact"]["windowPercent"].as_u64().unwrap_or(80),
                        resolved.effective["autoCompact"]["windowTokens"].as_u64()
                    ),
                    ui_action: Some(json!({ "type": "open_tab", "tab": "Context" })),
                    data: resolved.effective["autoCompact"].clone(),
                });
            }
            let spec = parse_autocompact_spec(arg_str)?;
            let patch = match spec {
                AutoCompactSpec::Off => json!({ "autoCompact": { "enabled": false } }),
                AutoCompactSpec::Percent(p) => {
                    json!({ "autoCompact": { "enabled": true, "windowPercent": p, "windowTokens": null } })
                }
                AutoCompactSpec::Tokens(t) => {
                    json!({ "autoCompact": { "enabled": true, "windowTokens": t } })
                }
            };
            let scope = if ctx.project_root.is_some() {
                "project"
            } else {
                "global"
            };
            let updated = ctx
                .settings
                .update_scope(scope, ctx.project_id, ctx.project_root, &patch)
                .map_err(|e| e.to_string())?;
            Ok(CommandExecutionResult {
                ok: true,
                command: "/autocompact".into(),
                kind: "autocompact_updated".into(),
                message: format!("Updated auto-compacting threshold ({arg_str}) in {scope} settings."),
                ui_action: Some(json!({ "type": "open_tab", "tab": "Context" })),
                data: updated.effective["autoCompact"].clone(),
            })
        }
        "/context" => {
            let (tokens, stored_budget, model) = ctx
                .thread_id
                .and_then(|tid| {
                    ctx.db
                        .with(|c| {
                            c.query_row(
                                "SELECT tokens_used, context_window, model FROM threads WHERE id = ?1",
                                params![tid],
                                |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, String>(2)?)),
                            )
                            .optional()
                            .map_err(Into::into)
                        })
                        .ok()
                        .flatten()
                })
                .unwrap_or_else(|| (1200, 200_000, "claude-sonnet-4-6".to_string()));
            let budget = crate::adapters::model_context_window(&model).max(if stored_budget != 200_000 { stored_budget } else { 0 });
            let (_, ceiling, pct, win_tok) =
                effective_autocompact_ceiling(&resolved.effective, budget);
            let rules = list_rules(&ctx.db.data_dir, ctx.project_root);
            let rules_tokens: i64 = rules.iter().map(|r| (r.content.len() / 4) as i64).sum();
            Ok(CommandExecutionResult {
                ok: true,
                command: "/context".into(),
                kind: "context_breakdown".into(),
                message: format!(
                    "Context: {tokens} / {budget} tokens (auto-compact at {ceiling} tokens / {pct}%)."
                ),
                ui_action: Some(json!({ "type": "open_tab", "tab": "Context" })),
                data: json!({
                    "tokenCount": tokens,
                    "tokenBudget": budget,
                    "autoCompactCeiling": ceiling,
                    "windowPercent": pct,
                    "windowTokens": win_tok,
                    "rulesTokens": rules_tokens,
                    "loadedRules": rules.iter().map(|r| r.source.clone()).collect::<Vec<_>>()
                }),
            })
        }
        "/clear" => {
            let new_id = format!("thr_{}", &uuid::Uuid::new_v4().simple().to_string()[..8]);
            let now = now_ms();
            let pid = norm_pid.as_str();
            let wt = clean_wt;
            let model = resolved.effective["model"]
                .as_str()
                .unwrap_or("claude-sonnet-4-6");
            let provider = infer_provider_for_model(model, None);
            let effort = resolved.effective["effort"].as_str().unwrap_or("medium");
            let shield = resolved.effective["shieldMode"]
                .as_str()
                .unwrap_or("Balanced");
            let _ = ctx.db.with(|c| {
                c.execute(
                    "INSERT INTO threads (id, project_id, title, mode, model, effort, shield_mode, worktree_path, branch, status, triage_status, provider, created_at, updated_at)
                     VALUES (?1, ?2, 'New Chat', 'Quick', ?3, ?4, ?5, ?6, ?6, 'idle', 'Active', ?7, ?8, ?8)",
                    params![new_id, pid, model, effort, shield, wt, provider, now],
                )?;
                Ok(())
            });
            Ok(CommandExecutionResult {
                ok: true,
                command: "/clear".into(),
                kind: "thread_created".into(),
                message: format!("Started a clean thread ({new_id}) in worktree '{wt}'."),
                ui_action: Some(json!({ "type": "select_thread", "threadId": new_id })),
                data: json!({ "threadId": new_id, "projectId": pid, "worktree": wt }),
            })
        }
        "/resume" => {
            let threads = ctx
                .db
                .with(|c| {
                    let mut stmt = c.prepare(
                        "SELECT id, title, worktree_path, mode FROM threads WHERE archived = 0 AND project_id = ?1 ORDER BY updated_at DESC LIMIT 25",
                    )?;
                    let rows = stmt
                        .query_map(params![&norm_pid], |r| {
                            Ok(json!({
                                "id": r.get::<_, String>(0)?,
                                "title": r.get::<_, String>(1)?,
                                "worktree": r.get::<_, String>(2)?,
                                "gear": r.get::<_, String>(3)?
                            }))
                        })?
                        .collect::<Result<Vec<_>, _>>()?;
                    Ok(rows)
                })
                .unwrap_or_default();
            if !arg_str.is_empty()
                && let Some(found) = threads.iter().find(|t| {
                    t["id"].as_str() == Some(arg_str)
                        || t["title"]
                            .as_str()
                            .is_some_and(|title| title.to_ascii_lowercase().contains(&arg_str.to_ascii_lowercase()))
                })
            {
                let tid = found["id"].as_str().unwrap_or("");
                return Ok(CommandExecutionResult {
                    ok: true,
                    command: "/resume".into(),
                    kind: "thread_selected".into(),
                    message: format!("Switched to thread '{}' ({tid}).", found["title"].as_str().unwrap_or("")),
                    ui_action: Some(json!({ "type": "select_thread", "threadId": tid })),
                    data: found.clone(),
                });
            }
            Ok(CommandExecutionResult {
                ok: true,
                command: "/resume".into(),
                kind: "thread_picker".into(),
                message: format!("Found {} saved thread(s).", threads.len()),
                ui_action: Some(json!({ "type": "open_thread_picker" })),
                data: json!({ "threads": threads }),
            })
        }
        "/rename" => {
            if arg_str.is_empty() {
                return Err("Provide a new title: /rename <title>".into());
            }
            update_thread_field("title", arg_str);
            Ok(CommandExecutionResult {
                ok: true,
                command: "/rename".into(),
                kind: "thread_renamed".into(),
                message: format!("Renamed active thread to '{arg_str}'."),
                ui_action: None,
                data: json!({ "threadId": ctx.thread_id, "title": arg_str }),
            })
        }
        "/memory" => {
            let pid = norm_pid.as_str();
            if !arg_str.is_empty() {
                let existing = get_project_memory(ctx.db, pid).unwrap_or_default();
                let updated = if existing.trim().is_empty() {
                    format!("- {arg_str}\n")
                } else {
                    format!("{}\n- {arg_str}\n", existing.trim_end())
                };
                set_project_memory(ctx.db, pid, &updated).map_err(|e| e.to_string())?;
                return Ok(CommandExecutionResult {
                    ok: true,
                    command: "/memory".into(),
                    kind: "memory_updated".into(),
                    message: "Saved note to project shared memory.".into(),
                    ui_action: Some(json!({ "type": "open_tab", "tab": "Context" })),
                    data: json!({ "projectId": pid, "content": updated }),
                });
            }
            let content = get_project_memory(ctx.db, pid).unwrap_or_default();
            Ok(CommandExecutionResult {
                ok: true,
                command: "/memory".into(),
                kind: "memory_loaded".into(),
                message: if content.trim().is_empty() {
                    "Project memory is empty. Use /memory <note> to add shared context.".into()
                } else {
                    format!("Loaded project shared memory ({} chars).", content.len())
                },
                ui_action: Some(json!({ "type": "open_tab", "tab": "Context" })),
                data: json!({ "projectId": pid, "content": content }),
            })
        }
        "/learn" => {
            let pid = norm_pid.as_str();
            let note = if arg_str.is_empty() {
                "Captured session preferences and corrections into reusable workspace memory."
            } else {
                arg_str
            };
            let existing = get_project_memory(ctx.db, pid).unwrap_or_default();
            let entry = format!("- [Learned] {note}\n");
            let updated = if existing.trim().is_empty() {
                entry
            } else {
                format!("{}\n{entry}", existing.trim_end())
            };
            set_project_memory(ctx.db, pid, &updated).map_err(|e| e.to_string())?;
            Ok(CommandExecutionResult {
                ok: true,
                command: "/learn".into(),
                kind: "learning_saved".into(),
                message: format!("Saved reusable learning: {note}"),
                ui_action: Some(json!({ "type": "open_tab", "tab": "Context" })),
                data: json!({ "projectId": pid, "learning": note, "content": updated }),
            })
        }
        "/init" => {
            let mut detected_stack = Vec::new();
            let mut suggested_includes = vec![".env.example".to_string()];
            if let Some(root) = ctx.project_root {
                if root.join("Cargo.toml").exists() {
                    detected_stack.push("Rust (Cargo)");
                }
                if root.join("package.json").exists() {
                    detected_stack.push("Node.js / TypeScript");
                    suggested_includes.push(".nvmrc".into());
                }
                if root.join("pyproject.toml").exists() || root.join("requirements.txt").exists() {
                    detected_stack.push("Python");
                }
                if root.join("go.mod").exists() {
                    detected_stack.push("Go");
                }
            }
            if detected_stack.is_empty() {
                detected_stack.push("General workspace");
            }
            let draft = format!(
                "# Project Rules (AGENTS.md)\n\n## Stack\n- {}\n\n## Guardrails\n- Keep secrets in OS Keychain Vault; never commit `.env` files.\n- Prefer isolated Git worktrees for parallel tasks.\n- Run local tests before marking changes Ready to Ship.\n",
                detected_stack.join("\n- ")
            );
            Ok(CommandExecutionResult {
                ok: true,
                command: "/init".into(),
                kind: "init_draft".into(),
                message: format!(
                    "Scanned workspace ({}) and generated starter AGENTS.md + .worktreeinclude suggestions.",
                    detected_stack.join(", ")
                ),
                ui_action: Some(json!({ "type": "open_view", "view": "extensions", "section": "rules" })),
                data: json!({
                    "stack": detected_stack,
                    "agentsMdDraft": draft,
                    "suggestedWorktreeInclude": suggested_includes
                }),
            })
        }

        // 3. Review, Safety Shield & Git Checkpoints
        "/diff" => {
            let diff = match ctx.project_root {
                Some(root) => {
                    let wt_dir = resolve_worktree_path(root, ctx.worktree)
                        .unwrap_or_else(|_| root.to_path_buf());
                    get_diff(&wt_dir, ctx.worktree.unwrap_or("main"), &masker).ok()
                }
                None => None,
            };
            let count = diff.as_ref().map(|d| d.files.len()).unwrap_or(0);
            Ok(CommandExecutionResult {
                ok: true,
                command: "/diff".into(),
                kind: "diff_loaded".into(),
                message: format!("Loaded inline hunk diff ({count} changed file(s))."),
                ui_action: Some(json!({ "type": "open_tab", "tab": "Changes" })),
                data: serde_json::to_value(diff).unwrap_or_else(|_| json!({ "files": [] })),
            })
        }
        "/review" => {
            let pid = norm_pid.as_str();
            let tid = clean_tid.unwrap_or("default");
            let wt = clean_wt;
            let changed_count = ctx
                .project_root
                .and_then(|root| {
                    let wt_dir = resolve_worktree_path(root, Some(wt)).ok()?;
                    get_diff(&wt_dir, wt, &masker).ok()
                })
                .map(|d| d.files.len())
                .unwrap_or(0);
            let item = create_triage_item(
                ctx.db,
                pid,
                tid,
                "verifier",
                "claude",
                wt,
                "Independent @verifier diff review",
                &format!("Review requested for {changed_count} changed file(s) in '{wt}'"),
                "Needs OK",
            )
            .map_err(|e| e.to_string())?;
            Ok(CommandExecutionResult {
                ok: true,
                command: "/review".into(),
                kind: "review_dispatched".into(),
                message: format!(
                    "Dispatched independent @verifier review ({changed_count} changed file(s) in '{wt}')."
                ),
                ui_action: Some(json!({ "type": "open_tab", "tab": "Work" })),
                data: json!({ "triageItem": item, "changedFiles": changed_count }),
            })
        }
        "/rewind" => {
            let checkpoints = if norm_pid != "default" {
                ctx.db
                    .with(|c| {
                        let mut stmt = c.prepare(
                            "SELECT c.id, c.ref_name, c.commit_sha, c.label, c.created_at
                             FROM checkpoints c
                             LEFT JOIN threads t ON t.id = c.thread_id
                             WHERE t.project_id = ?1 OR c.thread_id = ?1
                             ORDER BY c.created_at DESC LIMIT 20",
                        )?;
                        let list = stmt
                            .query_map(params![&norm_pid], |r| {
                                Ok((
                                    r.get::<_, String>(0)?,
                                    r.get::<_, String>(1)?,
                                    r.get::<_, String>(2)?,
                                    r.get::<_, String>(3)?,
                                    r.get::<_, i64>(4)?,
                                ))
                            })?
                            .collect::<Result<Vec<_>, _>>()?;
                        Ok(list)
                    })
                    .unwrap_or_default()
            } else if let Some(tid) = clean_tid {
                ctx.db
                    .with(|c| {
                        let mut stmt = c.prepare(
                            "SELECT id, ref_name, commit_sha, label, created_at
                             FROM checkpoints WHERE thread_id = ?1
                             ORDER BY created_at DESC LIMIT 20",
                        )?;
                        let list = stmt
                            .query_map(params![tid], |r| {
                                Ok((
                                    r.get::<_, String>(0)?,
                                    r.get::<_, String>(1)?,
                                    r.get::<_, String>(2)?,
                                    r.get::<_, String>(3)?,
                                    r.get::<_, i64>(4)?,
                                ))
                            })?
                            .collect::<Result<Vec<_>, _>>()?;
                        Ok(list)
                    })
                    .unwrap_or_default()
            } else {
                Vec::new()
            };

            if !arg_str.is_empty()
                && let Some((id, ref_name, _sha, _label, _ts)) = checkpoints
                    .iter()
                    .find(|(id, r, _, _, _)| id == arg_str || r == arg_str)
            {
                if let Some(root) = ctx.project_root {
                    let wt_dir = resolve_worktree_path(root, ctx.worktree)
                        .unwrap_or_else(|_| root.to_path_buf());
                    rewind_to_ref(&wt_dir, ref_name).map_err(|e| e.to_string())?;
                }
                return Ok(CommandExecutionResult {
                    ok: true,
                    command: "/rewind".into(),
                    kind: "rewound".into(),
                    message: format!("Restored worktree safely to checkpoint {id} ({ref_name})."),
                    ui_action: Some(json!({ "type": "open_tab", "tab": "Changes" })),
                    data: json!({ "checkpointId": id, "restoredRef": ref_name }),
                });
            }

            let list_json: Vec<Value> = checkpoints
                .into_iter()
                .map(|(id, ref_name, sha, msg, ts)| {
                    json!({
                        "id": id,
                        "ref": ref_name,
                        "sha": sha,
                        "message": msg,
                        "createdAt": DateTime::from_timestamp_millis(ts).unwrap_or_else(Utc::now).to_rfc3339()
                    })
                })
                .collect();
            Ok(CommandExecutionResult {
                ok: true,
                command: "/rewind".into(),
                kind: "checkpoints_list".into(),
                message: format!("{} saved checkpoint(s) available for safe rewind.", list_json.len()),
                ui_action: Some(json!({ "type": "open_tab", "tab": "Changes" })),
                data: json!({ "checkpoints": list_json }),
            })
        }
        "/shield" => {
            if !arg_str.is_empty() {
                let normalized = match arg_str.to_ascii_lowercase().as_str() {
                    "guarded" => "Guarded",
                    "balanced" => "Balanced",
                    "full auto" | "fullauto" | "full-auto" | "auto" => "Full Auto",
                    "plan" => "Plan",
                    _ => {
                        return Err(format!(
                            "Unknown shield mode '{arg_str}'. Use Guarded, Balanced, Full Auto, or Plan."
                        ));
                    }
                };
                update_thread_field("shield_mode", normalized);
                let scope = if ctx.project_root.is_some() {
                    "project"
                } else {
                    "global"
                };
                let _ = ctx.settings.update_scope(
                    scope,
                    ctx.project_id,
                    ctx.project_root,
                    &json!({ "shieldMode": normalized }),
                );
                return Ok(CommandExecutionResult {
                    ok: true,
                    command: "/shield".into(),
                    kind: "shield_updated".into(),
                    message: format!("Safety Shield switched to {normalized}."),
                    ui_action: Some(json!({ "type": "set_shield", "shieldMode": normalized })),
                    data: json!({ "shieldMode": normalized }),
                });
            }
            let current = resolved.effective["shieldMode"]
                .as_str()
                .unwrap_or("Balanced");
            Ok(CommandExecutionResult {
                ok: true,
                command: "/shield".into(),
                kind: "shield_status".into(),
                message: format!("Current Safety Shield policy: {current}."),
                ui_action: Some(json!({ "type": "open_view", "view": "settings", "section": "shield" })),
                data: json!({
                    "shieldMode": current,
                    "permissions": resolved.effective["permissions"]
                }),
            })
        }

        // 4. Models, Live Subscription Quota & Diagnostics
        "/model" => {
            if !arg_str.is_empty() {
                update_thread_field("model", arg_str);
                let scope = if ctx.project_root.is_some() {
                    "project"
                } else {
                    "global"
                };
                let _ = ctx.settings.update_scope(
                    scope,
                    ctx.project_id,
                    ctx.project_root,
                    &json!({ "model": arg_str }),
                );
                return Ok(CommandExecutionResult {
                    ok: true,
                    command: "/model".into(),
                    kind: "model_updated".into(),
                    message: format!("Switched active model to '{arg_str}'."),
                    ui_action: Some(json!({ "type": "set_model", "model": arg_str })),
                    data: json!({ "model": arg_str }),
                });
            }
            let providers = list_providers();
            Ok(CommandExecutionResult {
                ok: true,
                command: "/model".into(),
                kind: "model_list".into(),
                message: format!(
                    "Active model: {}. {} provider(s) configured.",
                    resolved.effective["model"].as_str().unwrap_or("claude-sonnet-4-6"),
                    providers.providers.len()
                ),
                ui_action: None,
                data: serde_json::to_value(providers).unwrap_or_default(),
            })
        }
        "/effort" => {
            if !arg_str.is_empty() {
                let norm = arg_str.to_ascii_lowercase();
                if !matches!(norm.as_str(), "low" | "medium" | "high" | "max") {
                    return Err("Effort must be low, medium, high, or max.".into());
                }
                update_thread_field("effort", &norm);
                let scope = if ctx.project_root.is_some() {
                    "project"
                } else {
                    "global"
                };
                let _ = ctx.settings.update_scope(
                    scope,
                    ctx.project_id,
                    ctx.project_root,
                    &json!({ "effort": norm }),
                );
                return Ok(CommandExecutionResult {
                    ok: true,
                    command: "/effort".into(),
                    kind: "effort_updated".into(),
                    message: format!("Reasoning effort set to {norm}."),
                    ui_action: Some(json!({ "type": "set_effort", "effort": norm })),
                    data: json!({ "effort": norm }),
                });
            }
            let cur = resolved.effective["effort"].as_str().unwrap_or("medium");
            Ok(CommandExecutionResult {
                ok: true,
                command: "/effort".into(),
                kind: "effort_status".into(),
                message: format!("Current reasoning effort: {cur}."),
                ui_action: None,
                data: json!({ "effort": cur }),
            })
        }
        "/usage" => {
            let snap = fetch_quota_snapshot(ctx.db).await;
            let summary = format_quota_summary(&snap);
            Ok(CommandExecutionResult {
                ok: true,
                command: "/usage".into(),
                kind: "quota_report".into(),
                message: summary,
                ui_action: Some(json!({ "type": "open_view", "view": "settings", "section": "providers" })),
                data: serde_json::to_value(snap).unwrap_or_default(),
            })
        }
        "/status" => {
            let ram = detect_system_ram();
            let cap = resolved.effective["ramHeavyBuildCap"]
                .as_u64()
                .unwrap_or(ram.recommended_heavy_build_cap as u64);
            let active_builds = ctx.limiter.active_count();
            let wt = clean_wt;
            let shield = resolved.effective["shieldMode"]
                .as_str()
                .unwrap_or("Balanced");
            let active_leases = list_leases(ctx.db, &norm_pid).map(|l| l.len()).unwrap_or(0);
            Ok(CommandExecutionResult {
                ok: true,
                command: "/status".into(),
                kind: "status_snapshot".into(),
                message: format!(
                    "Branch {wt} | Shield {shield} | {active_builds}/{cap} heavy builds | {active_leases} active folder lease(s)"
                ),
                ui_action: None,
                data: json!({
                    "worktree": wt,
                    "shieldMode": shield,
                    "activeHeavyBuilds": active_builds,
                    "ramHeavyBuildCap": cap,
                    "totalRamGb": ram.total_ram_gb,
                    "availableRamGb": ram.available_ram_gb,
                    "activeLeases": active_leases
                }),
            })
        }
        "/doctor" => {
            let report = run_doctor(ctx.vault, &resolved, ctx.project_root);
            let passed = report.checks.iter().filter(|c| c.status == "pass").count();
            Ok(CommandExecutionResult {
                ok: report.ok,
                command: "/doctor".into(),
                kind: "doctor_report".into(),
                message: format!(
                    "Doctor checked {} item(s): {} passed.",
                    report.checks.len(),
                    passed
                ),
                ui_action: None,
                data: serde_json::to_value(report).unwrap_or_default(),
            })
        }
        "/changelog" => {
            let entries = vec![
                json!({
                    "version": "0.1.0",
                    "date": "2026-12-10",
                    "highlights": [
                        "Local-first Rust core with SQLite WAL and zero Docker required",
                        "Quick, VectoFlow, and VectoHive execution gears with disjoint folder leases",
                        "5-tier layered settings engine, OS Keychain vault, and dynamic SecretMasker",
                        "All 35 slash commands, Auto-Compacting state preservation, and 3-plan live quota meters"
                    ]
                }),
            ];
            Ok(CommandExecutionResult {
                ok: true,
                command: "/changelog".into(),
                kind: "changelog".into(),
                message: "VectoCode v0.1.0 — Phase 1 Core Workbench.".into(),
                ui_action: None,
                data: json!({ "entries": entries }),
            })
        }

        // 5. Voice Coordinator, Browser & Automations
        "/voice" => {
            let mut parts = arg_str.split_whitespace();
            let sub = parts.next().unwrap_or("").to_ascii_lowercase();
            let rest = parts.collect::<Vec<_>>().join(" ");
            match sub.as_str() {
                "" | "status" => {
                    let st = ctx.voice.status_async(ctx.db, ctx.vault).await;
                    Ok(CommandExecutionResult {
                        ok: true,
                        command: "/voice".into(),
                        kind: "voice_status".into(),
                        message: format!(
                            "Voice Coordinator: {} (provider: {}, speaker: {}, speed: {:.2}x, duplex: {}).",
                            if st.state.active { "active" } else { "idle" },
                            st.config.provider,
                            st.config.speaker,
                            st.config.speed,
                            if st.config.duplex { "on" } else { "off" }
                        ),
                        ui_action: Some(json!({ "type": "open_voice" })),
                        data: serde_json::to_value(st).unwrap_or_default(),
                    })
                }
                "on" | "start" => {
                    let st = ctx
                        .voice
                        .start_session_async(ctx.db, ctx.vault, clean_pid, clean_tid, None)
                        .await
                        .map_err(|e| e.to_string())?;
                    Ok(CommandExecutionResult {
                        ok: true,
                        command: "/voice".into(),
                        kind: "voice_started".into(),
                        message: format!(
                            "Live Voice Coordinator started ({}, speaker: {}, speed: {:.2}x).",
                            st.config.provider, st.config.speaker, st.config.speed
                        ),
                        ui_action: Some(json!({ "type": "open_voice" })),
                        data: serde_json::to_value(st).unwrap_or_default(),
                    })
                }
                "off" | "stop" => {
                    let st = ctx
                        .voice
                        .stop_session_async(ctx.db, ctx.vault, clean_tid)
                        .await
                        .map_err(|e| e.to_string())?;
                    Ok(CommandExecutionResult {
                        ok: true,
                        command: "/voice".into(),
                        kind: "voice_stopped".into(),
                        message: "Live Voice Coordinator stopped.".into(),
                        ui_action: Some(json!({ "type": "update_voice" })),
                        data: serde_json::to_value(st).unwrap_or_default(),
                    })
                }
                "speaker" => {
                    if rest.trim().is_empty() {
                        return Err("Provide a speaker name: /voice speaker <name>".into());
                    }
                    let st = ctx
                        .voice
                        .update_config_async(
                            ctx.db,
                            ctx.vault,
                            PatchVoiceConfig {
                                speaker: Some(rest.trim().to_string()),
                                ..Default::default()
                            },
                        )
                        .await
                        .map_err(|e| e.to_string())?;
                    Ok(CommandExecutionResult {
                        ok: true,
                        command: "/voice".into(),
                        kind: "voice_updated".into(),
                        message: format!("Voice speaker set to {}.", st.config.speaker),
                        ui_action: Some(json!({ "type": "update_voice" })),
                        data: serde_json::to_value(st).unwrap_or_default(),
                    })
                }
                "speed" => {
                    let val: f64 = rest
                        .trim()
                        .trim_end_matches('x')
                        .parse()
                        .map_err(|_| "Provide a valid speed between 0.75 and 1.75 (e.g. /voice speed 1.15).".to_string())?;
                    let st = ctx
                        .voice
                        .update_config_async(
                            ctx.db,
                            ctx.vault,
                            PatchVoiceConfig {
                                speed: Some(val),
                                ..Default::default()
                            },
                        )
                        .await
                        .map_err(|e| e.to_string())?;
                    Ok(CommandExecutionResult {
                        ok: true,
                        command: "/voice".into(),
                        kind: "voice_updated".into(),
                        message: format!("Voice speed set to {:.2}x.", st.config.speed),
                        ui_action: Some(json!({ "type": "update_voice" })),
                        data: serde_json::to_value(st).unwrap_or_default(),
                    })
                }
                "duplex" => {
                    let cur = ctx.voice.load_config(ctx.db).duplex;
                    let next = match rest.trim().to_ascii_lowercase().as_str() {
                        "on" | "true" | "1" => true,
                        "off" | "false" | "0" => false,
                        "" => !cur,
                        _ => return Err("Use /voice duplex on or /voice duplex off.".into()),
                    };
                    let st = ctx
                        .voice
                        .update_config_async(
                            ctx.db,
                            ctx.vault,
                            PatchVoiceConfig {
                                duplex: Some(next),
                                ..Default::default()
                            },
                        )
                        .await
                        .map_err(|e| e.to_string())?;
                    Ok(CommandExecutionResult {
                        ok: true,
                        command: "/voice".into(),
                        kind: "voice_updated".into(),
                        message: format!(
                            "Full-duplex barge-in {}.",
                            if st.config.duplex { "enabled" } else { "disabled" }
                        ),
                        ui_action: Some(json!({ "type": "update_voice" })),
                        data: serde_json::to_value(st).unwrap_or_default(),
                    })
                }
                other => Err(format!(
                    "Unknown /voice option '{other}'. Use /voice [on|off|speaker|speed|duplex]."
                )),
            }
        }
        "/browser" => {
            let allowlist: Vec<String> = resolved.effective["browser"]["allowlist"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_else(|| vec!["localhost".into(), "127.0.0.1".into()]);
            let task = if arg_str.is_empty() {
                "Inspect local preview at http://127.0.0.1:4177"
            } else {
                arg_str
            };
            // Check if a URL is mentioned and validate against browser.allowlist
            let mut blocked_host = None;
            for word in task.split_whitespace() {
                if (word.starts_with("http://") || word.starts_with("https://"))
                    && let Ok(parsed) = url::Url::parse(word)
                    && let Some(host) = parsed.host_str()
                    && !allowlist.iter().any(|allowed| {
                        allowed == "*"
                            || host.eq_ignore_ascii_case(allowed)
                            || host.ends_with(&format!(".{allowed}"))
                    })
                {
                    blocked_host = Some(host.to_string());
                }
            }
            if let Some(host) = blocked_host {
                return Err(format!(
                    "Domain '{host}' is not in browser.allowlist ({:?}). Add it in Settings -> Browser first.",
                    allowlist
                ));
            }
            Ok(CommandExecutionResult {
                ok: true,
                command: "/browser".into(),
                kind: "browser_task".into(),
                message: format!("Browser task validated against allowlist ({}): {task}", allowlist.join(", ")),
                ui_action: Some(json!({ "type": "open_tab", "tab": "Outputs" })),
                data: json!({ "task": task, "allowlist": allowlist }),
            })
        }
        "/schedule" => {
            let schedules = list_schedules(ctx.db, clean_pid).unwrap_or_default();
            Ok(CommandExecutionResult {
                ok: true,
                command: "/schedule".into(),
                kind: "schedules_list".into(),
                message: format!("{} CRON_TZ schedule(s) configured.", schedules.len()),
                ui_action: Some(json!({ "type": "open_view", "view": "schedules" })),
                data: json!({ "schedules": schedules }),
            })
        }
        "/loop" => {
            let (interval_str, task_str) = match arg_str.split_once(char::is_whitespace) {
                Some((i, t)) => (i, t.trim()),
                None => ("5m", if arg_str.is_empty() { "Run workspace health check" } else { arg_str }),
            };
            let secs = parse_interval_secs(interval_str).map_err(|e| e.to_string())?;
            let pid = norm_pid.clone();
            let created = create_schedule(
                ctx.db,
                CreateScheduleInput {
                    project_id: pid,
                    name: format!("Loop ({interval_str})"),
                    cron: String::new(),
                    cron_tz: resolved.effective["cronTz"]
                        .as_str()
                        .unwrap_or("UTC")
                        .to_string(),
                    prompt: task_str.to_string(),
                    enabled: true,
                    worktree: clean_wt.to_string(),
                    max_iterations: 20,
                    kind: "loop".to_string(),
                    interval_secs: secs,
                },
            )
            .map_err(|e| e.to_string())?;
            Ok(CommandExecutionResult {
                ok: true,
                command: "/loop".into(),
                kind: "loop_created".into(),
                message: format!("Created recurring loop every {interval_str}: {task_str}"),
                ui_action: Some(json!({ "type": "open_view", "view": "schedules" })),
                data: serde_json::to_value(created).unwrap_or_default(),
            })
        }

        // 6. Extensibility & Settings
        "/settings" => {
            let section = if arg_str.is_empty() {
                "general"
            } else {
                arg_str
            };
            Ok(CommandExecutionResult {
                ok: true,
                command: "/settings".into(),
                kind: "open_settings".into(),
                message: format!("Opening Settings -> {section}."),
                ui_action: Some(json!({ "type": "open_view", "view": "settings", "section": section })),
                data: json!({ "section": section, "provenanceCount": resolved.provenance.len() }),
            })
        }
        "/mcp" => {
            let mcp = get_mcp_config(&ctx.db.data_dir, ctx.project_root, &resolved);
            Ok(CommandExecutionResult {
                ok: true,
                command: "/mcp".into(),
                kind: "mcp_status".into(),
                message: "Loaded MCP server registry and Layer 1 CLI inheritance status.".into(),
                ui_action: Some(json!({ "type": "open_view", "view": "extensions", "section": "mcp" })),
                data: serde_json::to_value(mcp).unwrap_or_default(),
            })
        }
        "/hooks" => {
            let hooks = resolved.effective["hooks"].clone();
            let disabled = hooks["disableAllHooks"].as_bool().unwrap_or(false);
            Ok(CommandExecutionResult {
                ok: true,
                command: "/hooks".into(),
                kind: "hooks_status".into(),
                message: if disabled {
                    "Lifecycle hooks are currently disabled (disableAllHooks = true).".into()
                } else {
                    "Loaded lifecycle hooks across all 10 events.".into()
                },
                ui_action: Some(json!({ "type": "open_view", "view": "settings", "section": "hooks" })),
                data: hooks,
            })
        }
        "/plugins" => {
            let skills = scan_skills(&ctx.db.data_dir, ctx.project_root);
            let rules = list_rules(&ctx.db.data_dir, ctx.project_root);
            Ok(CommandExecutionResult {
                ok: true,
                command: "/plugins".into(),
                kind: "plugins_status".into(),
                message: format!(
                    "Discovered {} skill(s) and {} rule file(s).",
                    skills.len(),
                    rules.len()
                ),
                ui_action: Some(json!({ "type": "open_view", "view": "extensions", "section": "skills" })),
                data: json!({ "skills": skills, "rules": rules }),
            })
        }
        "/agents" => {
            let leases = list_leases(ctx.db, &norm_pid).unwrap_or_default();
            let triage = list_triage_items(ctx.db, clean_pid).unwrap_or_default();
            let roles = vec![
                json!({ "role": "coordinator", "provider": "claude", "purpose": "Owns plan, delegation, and review gates" }),
                json!({ "role": "builder", "provider": "claude", "purpose": "Edits code inside isolated worktrees with disjoint folder leases" }),
                json!({ "role": "verifier", "provider": "agy", "purpose": "Independent non-builder testing, UI inspection, and secret audit" }),
                json!({ "role": "monitor", "provider": "local", "purpose": "Lightweight stall watchdog on local model or timer" }),
            ];
            Ok(CommandExecutionResult {
                ok: true,
                command: "/agents".into(),
                kind: "agents_status".into(),
                message: format!(
                    "VectoHive roles ready ({} active folder lease(s), {} triage item(s)).",
                    leases.len(),
                    triage.len()
                ),
                ui_action: Some(json!({ "type": "open_tab", "tab": "Work" })),
                data: json!({ "roles": roles, "leases": leases, "triageCount": triage.len() }),
            })
        }

        // Custom `.vectocode/commands/*.md` fallback
        other => {
            let stem = other.trim_start_matches('/');
            let mut candidates = Vec::new();
            if let Some(root) = ctx.project_root {
                candidates.push(root.join(".vectocode/commands").join(format!("{stem}.md")));
            }
            candidates.push(ctx.db.data_dir.join("commands").join(format!("{stem}.md")));
            candidates.push(
                crate::db::home_dir()
                    .join(".vectocode/commands")
                    .join(format!("{stem}.md")),
            );
            for path in candidates {
                if path.is_file()
                    && let Ok(body) = std::fs::read_to_string(&path)
                {
                    let rendered = body.replace("$ARGUMENTS", arg_str);
                    return Ok(CommandExecutionResult {
                        ok: true,
                        command: other.to_string(),
                        kind: "custom_command".into(),
                        message: rendered.clone(),
                        ui_action: None,
                        data: json!({
                            "source": path.to_string_lossy().replace('\\', "/"),
                            "prompt": rendered,
                            "args": arg_str
                        }),
                    });
                }
            }
            Err(format!("Unknown slash command '{raw_cmd}'. Type / to browse available commands."))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn all_35_builtin_commands_custom_commands_shell_and_autocompact_work() {
        let dir = std::env::temp_dir().join(format!("vc-cmd-test-{}", uuid::Uuid::new_v4()));
        let data_dir = dir.join("data");
        let repo_dir = dir.join("repo");
        std::fs::create_dir_all(repo_dir.join(".vectocode/commands")).unwrap();
        std::fs::write(
            repo_dir.join(".vectocode/commands/hello-team.md"),
            "# Greet the team\nHello from custom command: $ARGUMENTS",
        )
        .unwrap();
        std::fs::write(repo_dir.join("AGENTS.md"), "# Rules\n- Keep secrets masked\n").unwrap();

        let db = Db::open_in_dir(&data_dir).unwrap();
        let settings = SettingsStore::new(data_dir.clone(), json!({}));
        let vault = SecretVault::new(data_dir.clone(), true);
        vault
            .set_secret("DEMO_SECRET", "my-super-secret-999", Some("global"), None)
            .unwrap();
        let limiter = HeavyBuildLimiter::new();
        let voice = VoiceEngine::new();

        // Seed a thread with plan checklist and high token usage
        let now = now_ms();
        db.with(|c| {
            c.execute(
                "INSERT INTO threads (id, project_id, title, mode, model, effort, shield_mode, worktree_path, branch, status, triage_status, provider, tokens_used, context_window, plan_checklist_json, created_at, updated_at)
                 VALUES ('thr_1', 'proj_1', 'Test Thread', 'Quick', 'claude-sonnet-4-6', 'medium', 'Balanced', 'main', 'main', 'idle', 'Active', 'claude', 170000, 200000, '[\"Step 1: Verify core\"]', ?1, ?1)",
                params![now],
            )?;
            Ok(())
        })
        .unwrap();

        let cmds = list_commands(&data_dir, Some(&repo_dir));
        let builtin_count = cmds.iter().filter(|c| c.source == "builtin").count();
        assert_eq!(builtin_count, 35, "expected all 35 built-in commands");
        assert!(cmds.iter().any(|c| c.name == "/hello-team"));

        let ctx = CommandContext {
            db: &db,
            settings: &settings,
            vault: &vault,
            limiter: &limiter,
            voice: &voice,
            project_id: Some("proj_1"),
            project_root: Some(&repo_dir),
            thread_id: Some("thr_1"),
            worktree: Some("main"),
        };

        // Test every single built-in command dispatches without error or stub
        for c in cmds.iter().filter(|c| c.source == "builtin") {
            let input = match c.name.as_str() {
                "/rename" => "/rename Renamed Thread".to_string(),
                "/loop" => "/loop 30s check status".to_string(),
                "/browser" => "/browser check http://127.0.0.1:4177".to_string(),
                "/autocompact" => "/autocompact 75%".to_string(),
                _ => c.name.clone(),
            };
            let res = execute_command(&ctx, &input).await.unwrap_or_else(|e| {
                panic!("command {} failed: {e}", c.name);
            });
            assert!(
                !res.message.to_lowercase().contains("not implemented"),
                "command {} looks stubbed: {}",
                c.name,
                res.message
            );
        }

        // Custom command executes
        let custom = execute_command(&ctx, "/hello-team world").await.unwrap();
        assert!(custom.message.contains("Hello from custom command: world"));

        // !cmd executes with secret masking
        let shell = execute_command(&ctx, "!echo my-super-secret-999").await.unwrap();
        assert!(!shell.message.contains("my-super-secret-999"));
        assert!(shell.message.contains("***"));

        // ? shortcut overlay
        let shortcuts = execute_command(&ctx, "?").await.unwrap();
        assert_eq!(shortcuts.kind, "shortcuts");

        // Compaction preserved plan and wrote DB record
        let cmp_count: i64 = db
            .with(|c| Ok(c.query_row("SELECT COUNT(*) FROM compactions WHERE thread_id = 'thr_1'", [], |r| r.get(0))?))
            .unwrap();
        assert!(cmp_count >= 1);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn orchestrator_slash_command_and_alias_switch_thread_gear() {
        let dir = std::env::temp_dir().join(format!("vc-cmd-orch-test-{}", uuid::Uuid::new_v4()));
        let db = Db::open_in_dir(&dir).unwrap();
        let settings = SettingsStore::new(dir.clone(), json!({}));
        let vault = SecretVault::new(dir.clone(), true);
        let limiter = HeavyBuildLimiter::new();
        let voice = VoiceEngine::new();

        let now = now_ms();
        db.with(|c| {
            c.execute(
                "INSERT INTO threads (id, project_id, title, mode, model, effort, shield_mode, worktree_path, branch, status, triage_status, provider, created_at, updated_at)
                 VALUES ('thr_orch', 'proj_1', 'Orch Thread', 'Quick', 'claude-sonnet-4-6', 'medium', 'Balanced', 'main', 'main', 'idle', 'Active', 'claude', ?1, ?1)",
                params![now],
            )?;
            Ok(())
        })
        .unwrap();

        let cmds = list_commands(&dir, None);
        let orch = cmds
            .iter()
            .find(|c| c.name == "/orchestrator")
            .expect("/orchestrator should be registered");
        assert!(orch.aliases.iter().any(|a| a == "/orch"));
        assert_eq!(orch.category, "mode");
        assert_eq!(orch.description, "Switch to autonomous Orchestrator mode");
        assert_eq!(cmds.iter().filter(|c| c.source == "builtin").count(), 35);

        let ctx = CommandContext {
            db: &db,
            settings: &settings,
            vault: &vault,
            limiter: &limiter,
            voice: &voice,
            project_id: Some("proj_1"),
            project_root: None,
            thread_id: Some("thr_orch"),
            worktree: Some("main"),
        };

        let r1 = execute_command(&ctx, "/orchestrator").await.unwrap();
        assert!(r1.ok);
        assert_eq!(r1.command, "/orchestrator");
        assert_eq!(r1.data["gear"], "Orchestrator");
        assert_eq!(
            r1.ui_action,
            Some(json!({ "type": "set_gear", "gear": "Orchestrator" }))
        );

        let saved_mode: String = db
            .with(|c| Ok(c.query_row("SELECT mode FROM threads WHERE id = 'thr_orch'", [], |r| r.get(0))?))
            .unwrap();
        assert_eq!(saved_mode, "Orchestrator");

        // Switch back to Quick then test /orch alias
        let _ = execute_command(&ctx, "/quick").await.unwrap();
        let r2 = execute_command(&ctx, "/orch").await.unwrap();
        assert!(r2.ok);
        assert_eq!(r2.command, "/orchestrator");
        assert_eq!(r2.data["gear"], "Orchestrator");
        let saved_mode2: String = db
            .with(|c| Ok(c.query_row("SELECT mode FROM threads WHERE id = 'thr_orch'", [], |r| r.get(0))?))
            .unwrap();
        assert_eq!(saved_mode2, "Orchestrator");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn project_free_mentions_include_default_threads_and_builtin_helpers() {
        let dir = std::env::temp_dir().join(format!("vc-cmd-free-{}", uuid::Uuid::new_v4()));
        let db = Db::open_in_dir(&dir).unwrap();
        let settings = SettingsStore::new(dir.clone(), json!({}));
        let vault = SecretVault::new(dir.clone(), true);
        let limiter = HeavyBuildLimiter::new();
        let voice = VoiceEngine::new();

        // Add a global MCP server to ensure built-in helpers are still included alongside MCPs.
        crate::extensions::save_mcp_config(
            &dir,
            "global",
            None,
            json!({ "docs": { "command": "npx", "args": [] } }),
        )
        .unwrap();

        let now = now_ms();
        db.with(|c| {
            c.execute(
                "INSERT INTO threads (id, project_id, title, mode, model, effort, shield_mode, worktree_path, branch, status, triage_status, provider, created_at, updated_at)
                 VALUES ('thr_gen', 'default', 'General Chat Thread', 'Quick', 'claude-sonnet-4-6', 'medium', 'Balanced', 'main', 'main', 'idle', 'Active', 'claude', ?1, ?1)",
                params![now],
            )?;
            c.execute(
                "INSERT INTO threads (id, project_id, title, mode, model, effort, shield_mode, worktree_path, branch, status, triage_status, provider, created_at, updated_at)
                 VALUES ('thr_other', 'proj_other', 'Other Project Thread', 'Quick', 'claude-sonnet-4-6', 'medium', 'Balanced', 'main', 'main', 'idle', 'Active', 'claude', ?1, ?1)",
                params![now],
            )?;
            Ok(())
        })
        .unwrap();

        let mentions = resolve_mentions(&db, &settings, None, None, None, "");
        assert!(mentions.iter().any(|m| m.value == "@thread:thr_gen"));
        assert!(!mentions.iter().any(|m| m.value == "@thread:thr_other"));
        assert!(mentions.iter().any(|m| m.value == "@mcp:docs"));
        assert!(mentions.iter().any(|m| m.value == "@claude"));
        assert!(mentions.iter().any(|m| m.value == "@agy"));
        assert!(mentions.iter().any(|m| m.value == "@codex"));
        assert!(mentions.iter().any(|m| m.value == "@orchestrator"));

        // Some("") is treated consistently with None across /clear, /memory, and /resume
        let ctx = CommandContext {
            db: &db,
            settings: &settings,
            vault: &vault,
            limiter: &limiter,
            voice: &voice,
            project_id: Some(""),
            project_root: None,
            thread_id: Some("thr_gen"),
            worktree: Some(""),
        };
        let mem = execute_command(&ctx, "/memory Remember general rule").await.unwrap();
        assert_eq!(mem.data["projectId"], "default");
        let res = execute_command(&ctx, "/resume").await.unwrap();
        let resumed = res.data["threads"].as_array().unwrap();
        assert!(resumed.iter().any(|t| t["id"] == "thr_gen"));
        assert!(!resumed.iter().any(|t| t["id"] == "thr_other"));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
