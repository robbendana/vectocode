pub mod context;
mod shell;
mod workbench;

/// Verification approvals never override Plan mode or a user's deny list.
pub(crate) fn verification_blocked(command: &str, shield: &str, rules: &serde_json::Value) -> bool {
    shell::decide(command, shield, rules) == shell::Decision::Blocked
}
use crate::adapters::{list_providers, run_doctor};
use crate::db::{Db, DbError, normalize_project_id, now_ms};
use crate::extensions::{
    get_mcp_config, get_project_memory, list_rules, scan_skills, set_project_memory,
};
use crate::git::{
    Checkpoints, get_diff, list_workspace_files_recursive, resolve_worktree_path, run_hook_command,
};
use crate::orchestrator::{
    HeavyBuildLimiter, create_hive_post, create_triage_item, infer_provider_for_model,
    list_hive_posts, list_leases, list_triage_items,
};
use crate::quota::{fetch_quota_snapshot, format_quota_summary};
use crate::schedules::{
    CreateScheduleInput, PatchScheduleInput, create_schedule, list_schedules, parse_interval_secs,
    update_schedule,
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

/// One catalog drives the composer, aliases and the runtime command list.
fn builtin_commands() -> &'static [CommandInfo] {
    static COMMANDS: std::sync::LazyLock<Vec<CommandInfo>> = std::sync::LazyLock::new(|| {
        parity_schema_json()["slashCommands"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|item| {
                Some(CommandInfo {
                    name: item["name"].as_str()?.to_owned(),
                    aliases: serde_json::from_value(item["aliases"].clone()).ok()?,
                    category: item["category"].as_str()?.to_owned(),
                    args: item["args"].as_str()?.to_owned(),
                    description: item["description"].as_str()?.to_owned(),
                    source: "builtin".into(),
                    file_path: None,
                })
            })
            .collect()
    });
    &COMMANDS
}

fn chat_create_commands() -> &'static [CommandInfo] {
    static COMMANDS: std::sync::LazyLock<Vec<CommandInfo>> = std::sync::LazyLock::new(|| {
        vec![
            // Setup Wizards
            CommandInfo {
                name: "/setup-mcp".into(),
                aliases: vec![
                    "/mcp-setup".into(),
                    "/connect-mcp".into(),
                    "/new-mcp".into(),
                    "/add-mcp".into(),
                    "/mcp".into(),
                ],
                category: "Setup Wizards".into(),
                args: "[server]".into(),
                description: "Connect or configure an MCP server step by step".into(),
                source: "guided".into(),
                file_path: None,
            },
            CommandInfo {
                name: "/install-plugin".into(),
                aliases: vec!["/add-plugin".into()],
                category: "Setup Wizards".into(),
                args: "[plugin]".into(),
                description: "Browse or install a plugin step by step".into(),
                source: "guided".into(),
                file_path: None,
            },
            CommandInfo {
                name: "/create-plugin".into(),
                aliases: vec![
                    "/plugin-setup".into(),
                    "/new-plugin".into(),
                    "/plugin".into(),
                ],
                category: "Setup Wizards".into(),
                args: "[idea]".into(),
                description: "Create or customize a plugin step by step".into(),
                source: "guided".into(),
                file_path: None,
            },
            CommandInfo {
                name: "/setup-connector".into(),
                aliases: vec!["/connect".into(), "/connector".into()],
                category: "Setup Wizards".into(),
                args: "[service]".into(),
                description: "Connect an external service safely step by step".into(),
                source: "guided".into(),
                file_path: None,
            },
            CommandInfo {
                name: "/create-skill".into(),
                aliases: vec![
                    "/skill-setup".into(),
                    "/new-skill".into(),
                    "/skills".into(),
                    "/skill".into(),
                ],
                category: "Setup Wizards".into(),
                args: "[idea]".into(),
                description: "Generate a reusable skill step by step".into(),
                source: "guided".into(),
                file_path: None,
            },
            CommandInfo {
                name: "/setup-agent".into(),
                aliases: vec![
                    "/agent-setup".into(),
                    "/create-agent".into(),
                    "/new-agent".into(),
                    "/agent".into(),
                ],
                category: "Setup Wizards".into(),
                args: "[role]".into(),
                description: "Create a custom agent preset step by step".into(),
                source: "guided".into(),
                file_path: None,
            },
            CommandInfo {
                name: "/automation".into(),
                aliases: vec![
                    "/schedule".into(),
                    "/schedule-setup".into(),
                    "/new-schedule".into(),
                    "/automate".into(),
                ],
                category: "Setup Wizards".into(),
                args: "[task]".into(),
                description: "Set up a recurring automation step by step".into(),
                source: "guided".into(),
                file_path: None,
            },
            // Power Daily Commands
            CommandInfo {
                name: "/fork".into(),
                aliases: vec!["/branch-chat".into()],
                category: "Daily Commands".into(),
                args: "[title]".into(),
                description: "Fork this conversation into a new branch".into(),
                source: "guided".into(),
                file_path: None,
            },
            CommandInfo {
                name: "/grill-me".into(),
                aliases: vec!["/grill".into()],
                category: "Daily Commands".into(),
                args: "[topic]".into(),
                description: "Pressure-test a plan one question at a time".into(),
                source: "guided".into(),
                file_path: None,
            },
            CommandInfo {
                name: "/learn".into(),
                aliases: Vec::new(),
                category: "Daily Commands".into(),
                args: "[note]".into(),
                description: "Distill and save a reusable lesson from this chat".into(),
                source: "guided".into(),
                file_path: None,
            },
            CommandInfo {
                name: "/brief".into(),
                aliases: vec!["/summary".into(), "/recap".into()],
                category: "Daily Commands".into(),
                args: "[focus]".into(),
                description: "Generate a crisp brief of workspace status and next steps".into(),
                source: "guided".into(),
                file_path: None,
            },
            CommandInfo {
                name: "/review-pr".into(),
                aliases: vec!["/pr-review".into()],
                category: "Daily Commands".into(),
                args: "[branch]".into(),
                description: "Walk through a thorough pull-request review".into(),
                source: "guided".into(),
                file_path: None,
            },
            CommandInfo {
                name: "/handoff".into(),
                aliases: vec!["/wrap-up".into()],
                category: "Daily Commands".into(),
                args: "[focus]".into(),
                description: "Write a clean session handoff note for the next run".into(),
                source: "guided".into(),
                file_path: None,
            },
        ]
    });
    &COMMANDS
}

fn guided_interview_result(
    command: &str,
    label: &str,
    kind: &str,
    raw_subject: &str,
    extra_data: Value,
) -> CommandExecutionResult {
    let subject = raw_subject.trim();
    const INTERVIEW_RULES: &str = "Speak in plain, everyday English and ask ONLY one short clarifying question at a time. Never ask me to paste plaintext API keys, tokens, or secrets into chat — direct any credentials to VectoCode Settings -> Vault or CLI sign-in.";
    let prompt = match command {
        "/setup-mcp" => {
            if subject.is_empty() {
                format!(
                    "Walk me through setting up a new MCP server in VectoCode. {INTERVIEW_RULES} Start by asking which tool or service I want to connect."
                )
            } else {
                format!(
                    "Walk me through connecting and configuring the {subject} MCP server in VectoCode. {INTERVIEW_RULES} Start by confirming whether I want it enabled for this project only or across my whole workspace, and explain any safe Vault key setup needed."
                )
            }
        }
        "/install-plugin" => {
            if subject.is_empty() {
                format!(
                    "Help me choose and install a VectoCode plugin. {INTERVIEW_RULES} Start by asking what workflow I want to add so you can recommend the cleanest plugin setup."
                )
            } else {
                format!(
                    "Help me install and configure the {subject} plugin in VectoCode. {INTERVIEW_RULES} Start by confirming whether I want it enabled for this project or globally."
                )
            }
        }
        "/create-plugin" => {
            if subject.is_empty() {
                format!(
                    "Help me build a new VectoCode plugin. {INTERVIEW_RULES} Start by asking what workflow or slash commands I want this plugin to provide."
                )
            } else {
                format!(
                    "Help me build a VectoCode plugin for {subject}. {INTERVIEW_RULES} Start by confirming the first command or skill it should include."
                )
            }
        }
        "/setup-connector" => {
            if subject.is_empty() {
                format!(
                    "Walk me through connecting an external service safely in VectoCode. {INTERVIEW_RULES} Start by asking which service I want to connect (such as GitHub, Notion, Linear, Slack, or a local tool)."
                )
            } else {
                format!(
                    "Walk me through connecting {subject} safely in VectoCode. {INTERVIEW_RULES} Start by confirming whether I want read-only access or write permissions."
                )
            }
        }
        "/create-skill" => {
            if subject.is_empty() {
                format!(
                    "Help me create a reusable VectoCode skill (`SKILL.md`). {INTERVIEW_RULES} Start by asking what repeatable task or playbook I want the agent to follow."
                )
            } else {
                format!(
                    "Help me create a reusable VectoCode skill (`SKILL.md`) for {subject}. {INTERVIEW_RULES} Start by asking whether this skill should live in this project or globally."
                )
            }
        }
        "/setup-agent" => {
            if subject.is_empty() {
                format!(
                    "Help me create a custom agent preset in VectoCode. {INTERVIEW_RULES} Start by asking what specialty or role I want this agent to own."
                )
            } else {
                format!(
                    "Help me create a custom agent preset for {subject}. {INTERVIEW_RULES} Start by confirming its main goal and whether it should be read-only or allowed to edit files."
                )
            }
        }
        "/automation" => {
            if subject.is_empty() {
                format!(
                    "Help me set up a recurring automation in VectoCode. {INTERVIEW_RULES} Start by asking what task I want run automatically and how often. Always save new automations paused first so I can review before turning them on."
                )
            } else {
                format!(
                    "Help me set up a recurring VectoCode automation for: {subject}. {INTERVIEW_RULES} Start by confirming the schedule cadence and safety permissions, then prepare it as a paused schedule for review."
                )
            }
        }
        "/grill-me" => {
            let topic = if subject.is_empty() {
                "our current plan"
            } else {
                subject
            };
            format!(
                "Interview me relentlessly about {topic} until every risky assumption and edge case is resolved. Ask ONE sharp question at a time, give your recommended answer first, and wait for my reply before moving on."
            )
        }
        "/learn" => {
            "Review what we just solved or corrected in this conversation and distill ONE crisp, reusable rule to save in project memory. Ask me one quick confirmation question showing the exact rule you want to save before writing it.".to_string()
        }
        "/brief" => {
            if subject.is_empty() {
                "Give me a crisp, plain-English brief of this workspace right now: what is in progress, what changed recently, any blockers or pending approvals, and the single clearest next step.".to_string()
            } else {
                format!(
                    "Give me a crisp, plain-English brief focused on {subject}: current status, key findings, risks, and the clearest next step."
                )
            }
        }
        "/review-pr" => {
            if subject.is_empty() {
                "Review the current branch changes as a senior engineer: inspect the diff first, highlight any real bugs, security/permission issues, missing tests, or regressions in plain English, and ask one focused question if anything needs clarification.".to_string()
            } else {
                format!(
                    "Review {subject} as a senior engineer: inspect the changes first, call out real bugs, security/permission issues, missing tests, or regressions in plain English, and ask one focused question if anything is unclear."
                )
            }
        }
        "/handoff" => {
            if subject.is_empty() {
                "Write a crisp, complete session handoff summary in plain English covering what we finished, exact files touched, verification results, and the immediate next step so another session can pick up seamlessly.".to_string()
            } else {
                format!(
                    "Write a crisp session handoff summary for {subject} covering completed work, exact files touched, test results, open risks, and the immediate next step."
                )
            }
        }
        _ => format!("Help me with {label}. {INTERVIEW_RULES}"),
    };

    let mut ui_action = json!({
        "type": "chat_guided_interview",
        "command": command,
        "label": label,
        "kind": kind,
        "autoSend": true,
        "prompt": prompt,
    });
    if !subject.is_empty() {
        ui_action["subject"] = json!(subject);
    }
    let message = if subject.is_empty() {
        format!("Starting {label} in chat.")
    } else {
        format!("Starting {label} for “{subject}” in chat.")
    };
    let mut data = match extra_data {
        Value::Object(map) => Value::Object(map),
        other => json!({ "context": other }),
    };
    if let Some(obj) = data.as_object_mut() {
        obj.insert("command".into(), json!(command));
        obj.insert("label".into(), json!(label));
        obj.insert("kind".into(), json!(kind));
        obj.insert("autoSend".into(), json!(true));
        obj.insert("prompt".into(), json!(prompt));
        if !subject.is_empty() {
            obj.insert("subject".into(), json!(subject));
        }
    }
    CommandExecutionResult {
        ok: true,
        command: command.into(),
        kind: format!("guided_{kind}"),
        message,
        ui_action: Some(ui_action),
        data,
    }
}

pub fn list_commands(data_dir: &Path, project_root: Option<&Path>) -> Vec<CommandInfo> {
    let mut commands = builtin_commands().to_vec();
    commands.extend(chat_create_commands().iter().cloned());
    // Keep retired spellings reserved for old workflows. The menu and API
    // publish only active names. Extensions cannot hijack a saved action.
    for compat in compatibility_actions() {
        let already_claimed = commands.iter().any(|existing| {
            existing.name.eq_ignore_ascii_case(&compat.name)
                || existing
                    .aliases
                    .iter()
                    .any(|alias| alias.eq_ignore_ascii_case(&compat.name))
        });
        if !already_claimed {
            commands.push(compat.clone());
        }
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
        if stem.is_empty()
            || stem.contains(char::is_whitespace)
            || p.is_symlink()
            || out.iter().any(|c| {
                c.name.eq_ignore_ascii_case(&cmd_name)
                    || c.aliases
                        .iter()
                        .any(|alias| alias.eq_ignore_ascii_case(&cmd_name))
            })
        {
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

fn compatibility_actions() -> &'static [CommandInfo] {
    static ACTIONS: std::sync::LazyLock<Vec<CommandInfo>> = std::sync::LazyLock::new(|| {
        parity_schema_json()["compatibilityActions"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|item| CommandInfo {
                name: item["name"].as_str().unwrap().to_owned(),
                aliases: serde_json::from_value(item["aliases"].clone()).unwrap(),
                category: String::new(),
                args: String::new(),
                description: String::new(),
                source: "compat".into(),
                file_path: None,
            })
            .collect()
    });
    &ACTIONS
}

pub fn canonical_command_name(raw_cmd: &str) -> String {
    let lower = raw_cmd.trim().to_ascii_lowercase();
    chat_create_commands()
        .iter()
        .chain(compatibility_actions())
        .chain(builtin_commands())
        .find(|item| item.name == lower || item.aliases.contains(&lower))
        .map(|item| item.name.clone())
        .unwrap_or(lower)
}

pub fn shortcuts_payload() -> Value {
    json!({
        "shortcuts": [
            { "keys": "Shift+Tab", "action": "Move focus to the previous control" },
            { "keys": "/shield", "action": "Choose Careful, Balanced, Full Auto, or Plan only" },
            { "keys": "Ctrl+K", "action": "Open Command Palette / Search Everywhere" },
            { "keys": "/", "action": "Browse built-in and custom commands" },
            { "keys": "!", "action": "Run a shell command in the selected folder" },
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
    if let Some(root) = project_root
        && let Ok(wt_dir) = resolve_worktree_path(root, clean_wt)
    {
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
        let mut stmt = c.prepare(
            "SELECT id, title FROM threads WHERE project_id = ?1 ORDER BY updated_at DESC LIMIT 20",
        )?;
        let list = stmt
            .query_map(params![norm_pid], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })?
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
    queue_steer_message_with_mode(db, thread_id, content, false)
}

pub fn queue_steer_message_with_mode(
    db: &Db,
    thread_id: &str,
    content: &str,
    auto_drain: bool,
) -> Result<QueuedSteer, String> {
    let text = content.trim();
    if text.is_empty() {
        return Err("Steering message cannot be empty.".into());
    }
    let id = format!("steer_{}", &uuid::Uuid::new_v4().simple().to_string()[..8]);
    let now = now_ms();
    let drain_flag: i64 = if auto_drain { 1 } else { 0 };
    db.with(|c| {
        let inserted = c.execute(
            "INSERT INTO steering_queue (id, thread_id, content, target, delivered, created_at, worktree_label, checkout_key, auto_drain)
             SELECT ?1, t.id, ?3, '@coordinator', 0, ?4, COALESCE(NULLIF(t.worktree_path, ''), 'main'),
                    (SELECT checkout_key FROM runs WHERE thread_id = t.id AND status = 'running'
                     AND worktree_label = COALESCE(NULLIF(t.worktree_path, ''), 'main')
                     ORDER BY started_at DESC LIMIT 1),
                    ?5
             FROM threads t WHERE t.id = ?2 AND t.archived = 0
               AND (t.project_id = 'default' OR EXISTS (
                 SELECT 1 FROM projects p WHERE p.id = t.project_id AND p.archived = 0
               ))",
            params![id, thread_id, text, now, drain_flag],
        )?;
        if inserted != 1 {
            return Err(crate::db::DbError::Other("Conversation not found.".into()));
        }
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

pub fn delete_queued_steer(db: &Db, thread_id: &str, steer_id: &str) -> Result<bool, String> {
    let deleted = db
        .with(|c| {
            let n = c.execute(
                "DELETE FROM steering_queue WHERE id = ?1 AND thread_id = ?2 AND delivered = 0",
                params![steer_id, thread_id],
            )?;
            Ok(n > 0)
        })
        .map_err(|e| e.to_string())?;
    Ok(deleted)
}

pub const STEER_STATE_QUEUED: i64 = 0;
pub const STEER_STATE_DELIVERED: i64 = 1;
pub const STEER_STATE_CLAIMED: i64 = 2;

/// Recoverable reservation of one or more `steering_queue` rows (`delivered = 2`).
/// Rows are ONLY marked permanently delivered (`delivered = 1`) once the replacement
/// or auto-drained run actually commits; otherwise `release_steer_claim` (or dropping
/// `SteerClaimGuard`) restores them to `delivered = 0` so user notes are never lost.
#[derive(Debug, Clone)]
pub struct SteerClaim {
    pub claim_token: String,
    pub thread_id: String,
    pub items: Vec<QueuedSteer>,
}

impl SteerClaim {
    pub fn combined_content(&self) -> String {
        self.items
            .iter()
            .map(|item| item.content.as_str())
            .collect::<Vec<_>>()
            .join("\n\n")
    }

    pub fn ids(&self) -> Vec<String> {
        self.items.iter().map(|item| item.id.clone()).collect()
    }

    pub fn first_content(&self) -> Option<&str> {
        self.items.first().map(|item| item.content.as_str())
    }
}

/// RAII guard for a `SteerClaim`: automatically restores `delivered = 0` on drop
/// unless `commit(run_id)` succeeds first.
pub struct SteerClaimGuard {
    db: Db,
    claim: Option<SteerClaim>,
}

impl SteerClaimGuard {
    pub fn new(db: Db, claim: SteerClaim) -> Self {
        Self {
            db,
            claim: Some(claim),
        }
    }

    pub fn claim(&self) -> &SteerClaim {
        self.claim
            .as_ref()
            .expect("SteerClaimGuard still holds active claim")
    }

    pub fn commit(mut self, run_id: &str) -> Result<usize, String> {
        let Some(claim) = self.claim.take() else {
            return Ok(0);
        };
        finalize_steer_claim(&self.db, &claim, run_id)
    }

    pub fn release(mut self) -> Result<usize, String> {
        let Some(claim) = self.claim.take() else {
            return Ok(0);
        };
        release_steer_claim(&self.db, &claim)
    }
}

impl Drop for SteerClaimGuard {
    fn drop(&mut self) {
        if let Some(claim) = self.claim.take()
            && let Err(error) = release_steer_claim(&self.db, &claim)
        {
            tracing::warn!(
                %error,
                thread_id = %claim.thread_id,
                claim_token = %claim.claim_token,
                "Could not release uncommitted steering claim."
            );
        }
    }
}

/// Atomically reserves a single queued steer row (`delivered = 0 -> 2`) so no
/// concurrent request can double-claim it, while allowing rollback on cancel/spawn conflict.
pub fn claim_queued_steer(
    db: &Db,
    thread_id: &str,
    steer_id: &str,
) -> Result<Option<SteerClaim>, String> {
    let claim_token = format!("claim_{}", &uuid::Uuid::new_v4().simple().to_string()[..12]);
    db.with(|c| {
        let tx =
            rusqlite::Transaction::new_unchecked(c, rusqlite::TransactionBehavior::Immediate)?;
        let row: Option<(String, String, String, i64)> = tx
            .query_row(
                "SELECT id, thread_id, content, created_at
                 FROM steering_queue
                 WHERE id = ?1 AND thread_id = ?2 AND delivered = 0",
                params![steer_id, thread_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()?;
        let Some((id, tid, content, ts)) = row else {
            return Ok(None);
        };
        let changed = tx.execute(
            "UPDATE steering_queue SET delivered = ?1, delivered_run_id = ?2
             WHERE id = ?3 AND thread_id = ?4 AND delivered = 0",
            params![STEER_STATE_CLAIMED, claim_token, steer_id, thread_id],
        )?;
        tx.commit()?;
        if changed == 0 {
            return Ok(None);
        }
        Ok(Some(SteerClaim {
            claim_token,
            thread_id: tid.clone(),
            items: vec![QueuedSteer {
                id,
                thread_id: tid,
                content,
                status: "claimed".to_string(),
                created_at: DateTime::from_timestamp_millis(ts)
                    .unwrap_or_else(Utc::now)
                    .to_rfc3339(),
            }],
        }))
    })
    .map_err(|e| e.to_string())
}

/// Atomically reserves all pending `auto_drain = 1` rows for `(thread_id, worktree_label)`.
/// Leaves legacy `auto_drain = 0` rows untouched.
pub fn claim_auto_drain_steers(
    db: &Db,
    thread_id: &str,
    worktree_label: &str,
) -> Result<Option<SteerClaim>, String> {
    let wt = if worktree_label.trim().is_empty() {
        "main"
    } else {
        worktree_label.trim()
    };
    let claim_token = format!("claim_{}", &uuid::Uuid::new_v4().simple().to_string()[..12]);
    db.with(|c| {
        let tx =
            rusqlite::Transaction::new_unchecked(c, rusqlite::TransactionBehavior::Immediate)?;
        let rows: Vec<QueuedSteer> = {
            let mut stmt = tx.prepare(
                "SELECT id, thread_id, content, created_at
                 FROM steering_queue
                 WHERE thread_id = ?1
                   AND delivered = 0
                   AND auto_drain = 1
                   AND COALESCE(NULLIF(worktree_label, ''), 'main') = ?2
                 ORDER BY created_at ASC, rowid ASC",
            )?;
            let collected = stmt
                .query_map(params![thread_id, wt], |r| {
                    let ts: i64 = r.get(3)?;
                    Ok(QueuedSteer {
                        id: r.get(0)?,
                        thread_id: r.get(1)?,
                        content: r.get(2)?,
                        status: "claimed".to_string(),
                        created_at: DateTime::from_timestamp_millis(ts)
                            .unwrap_or_else(Utc::now)
                            .to_rfc3339(),
                    })
                })?
                .collect::<Result<Vec<_>, _>>()?;
            collected
        };
        if rows.is_empty() {
            return Ok(None);
        }
        for row in &rows {
            tx.execute(
                "UPDATE steering_queue
                 SET delivered = ?1, delivered_run_id = ?2
                 WHERE id = ?3 AND thread_id = ?4 AND delivered = 0",
                params![STEER_STATE_CLAIMED, claim_token, row.id, thread_id],
            )?;
        }
        tx.commit()?;
        Ok(Some(SteerClaim {
            claim_token,
            thread_id: thread_id.to_string(),
            items: rows,
        }))
    })
    .map_err(|e| e.to_string())
}

/// Permanently marks claimed rows `delivered = 1` attached to `run_id` after the run commits.
pub fn finalize_steer_claim(db: &Db, claim: &SteerClaim, run_id: &str) -> Result<usize, String> {
    if claim.items.is_empty() {
        return Ok(0);
    }
    let target_run = if run_id.trim().is_empty() {
        "promoted"
    } else {
        run_id.trim()
    };
    db.with(|c| {
        let tx =
            rusqlite::Transaction::new_unchecked(c, rusqlite::TransactionBehavior::Immediate)?;
        let mut total = 0usize;
        for item in &claim.items {
            total += tx.execute(
                "UPDATE steering_queue
                 SET delivered = ?1, delivered_run_id = ?2
                 WHERE id = ?3 AND thread_id = ?4 AND delivered = ?5 AND delivered_run_id = ?6",
                params![
                    STEER_STATE_DELIVERED,
                    target_run,
                    item.id,
                    claim.thread_id,
                    STEER_STATE_CLAIMED,
                    claim.claim_token
                ],
            )?;
        }
        tx.commit()?;
        Ok(total)
    })
    .map_err(|e| e.to_string())
}

/// Releases uncommitted claimed rows back to `delivered = 0, delivered_run_id = NULL`.
pub fn release_steer_claim(db: &Db, claim: &SteerClaim) -> Result<usize, String> {
    if claim.items.is_empty() {
        return Ok(0);
    }
    db.with(|c| {
        let tx =
            rusqlite::Transaction::new_unchecked(c, rusqlite::TransactionBehavior::Immediate)?;
        let mut total = 0usize;
        for item in &claim.items {
            total += tx.execute(
                "UPDATE steering_queue
                 SET delivered = ?1, delivered_run_id = NULL
                 WHERE id = ?2 AND thread_id = ?3 AND delivered = ?4 AND delivered_run_id = ?5",
                params![
                    STEER_STATE_QUEUED,
                    item.id,
                    claim.thread_id,
                    STEER_STATE_CLAIMED,
                    claim.claim_token
                ],
            )?;
        }
        tx.commit()?;
        Ok(total)
    })
    .map_err(|e| e.to_string())
}

/// Restores any orphaned in-flight `delivered = 2` claims left behind by a hard crash.
pub fn recover_orphaned_steer_claims(db: &Db) -> Result<usize, String> {
    db.with(|c| {
        let changed = c.execute(
            "UPDATE steering_queue
             SET delivered = ?1, delivered_run_id = NULL
             WHERE delivered = ?2",
            params![STEER_STATE_QUEUED, STEER_STATE_CLAIMED],
        )?;
        Ok(changed)
    })
    .map_err(|e| e.to_string())
}

pub fn take_queued_steer(
    db: &Db,
    thread_id: &str,
    steer_id: &str,
) -> Result<Option<QueuedSteer>, String> {
    let Some(claim) = claim_queued_steer(db, thread_id, steer_id)? else {
        return Ok(None);
    };
    finalize_steer_claim(db, &claim, "promoted")?;
    Ok(claim.items.into_iter().next().map(|mut item| {
        item.status = "delivered".to_string();
        item
    }))
}

pub fn take_all_auto_drain_steers(
    db: &Db,
    thread_id: &str,
    worktree_label: &str,
) -> Result<Vec<QueuedSteer>, String> {
    let Some(claim) = claim_auto_drain_steers(db, thread_id, worktree_label)? else {
        return Ok(Vec::new());
    };
    finalize_steer_claim(db, &claim, "auto_drain")?;
    Ok(claim
        .items
        .into_iter()
        .map(|mut item| {
            item.status = "delivered".to_string();
            item
        })
        .collect())
}

pub fn list_queued_steers(db: &Db, thread_id: &str) -> Vec<QueuedSteer> {
    db.with(|c| {
        let mut stmt = c.prepare(
            "SELECT id, thread_id, content, delivered, created_at
             FROM steering_queue WHERE thread_id = ?1 AND delivered = 0 ORDER BY created_at ASC, rowid ASC",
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

pub fn effective_autocompact_ceiling(
    settings: &Value,
    token_budget: i64,
) -> (bool, i64, u64, Option<u64>) {
    let enabled = settings["autoCompact"]["enabled"].as_bool().unwrap_or(true);
    let pct = settings["autoCompact"]["windowPercent"]
        .as_u64()
        .unwrap_or(80)
        .clamp(10, 98);
    let explicit_tokens = settings["autoCompact"]["windowTokens"].as_u64();
    let budget = i128::from(token_budget.max(1));
    let requested = explicit_tokens.map_or((budget * i128::from(pct) + 50) / 100, i128::from);
    // Leave room for the next request even if a saved absolute threshold
    // exceeds the new model's window. Never wrap a large user-supplied u64.
    let ceiling = requested.clamp(1, (budget * 98 / 100).max(1)) as i64;
    (enabled, ceiling, pct, explicit_tokens)
}

/// Record the active context and an updated token estimate together with its chat divider.
// Preserve the public compaction API used by the desktop and existing integrations.
#[expect(
    clippy::too_many_arguments,
    reason = "Existing public context-checkpoint API"
)]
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
                    "SELECT tokens_used, plan_checklist_json, test_status FROM threads WHERE id = ?1 AND project_id = ?2",
                    params![thread_id, normalize_project_id(project_id)],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .optional()?;
            let (toks, plan_json, ts) = row.ok_or_else(|| DbError::Other("Conversation not found.".into()))?;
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
    if let Some(root) = project_root
        && let Ok(wt_dir) = resolve_worktree_path(root, worktree)
        && let Ok(diff) = get_diff(&wt_dir, worktree.unwrap_or("main"), masker)
    {
        preserved_files = diff.files.into_iter().map(|f| f.path).collect();
    }

    let pending_approvals_list: Vec<String> =
        list_triage_items(db, Some(&normalize_project_id(project_id)))
            .map_err(|error| error.to_string())?
            .into_iter()
            .filter(|i| i.thread_id == thread_id && i.bucket == "Needs OK" && i.status == "pending")
            .map(|i| i.title)
            .collect();
    let pending_approvals = pending_approvals_list.len();

    let preserved_plan: Vec<_> = plan_checklist.iter().map(|s| masker.mask(s)).collect();
    let preserved_rules: Vec<_> = preserved_rules.iter().map(|s| masker.mask(s)).collect();
    let preserved_files: Vec<_> = preserved_files.iter().map(|s| masker.mask(s)).collect();
    let pending_approvals_list: Vec<_> = pending_approvals_list
        .iter()
        .map(|s| masker.mask(s))
        .collect();
    let test_status = masker.mask(&test_status);
    let summary = context::summary(
        db,
        thread_id,
        project_id,
        project_root,
        worktree,
        &preserved_plan,
        &preserved_rules,
        &preserved_files,
        &pending_approvals_list,
        &test_status,
        focus,
        masker,
    )?;
    let after_tokens = context::estimate(&summary);
    let cmp_id = format!("cmp_{}", &uuid::Uuid::new_v4().simple().to_string()[..8]);
    let msg_id = format!("msg_{}", &uuid::Uuid::new_v4().simple().to_string()[..8]);
    let now = now_ms();
    let now_iso = DateTime::from_timestamp_millis(now)
        .unwrap_or_else(Utc::now)
        .to_rfc3339();

    let label = if reason == "manual" {
        "Context checkpoint"
    } else {
        "Automatic context checkpoint"
    };
    let divider_text = format!("{label} · estimated usage {before_tokens} → {after_tokens} tokens");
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
        let tx = c.unchecked_transaction()?;
        let duplicate: bool = tx.query_row(
            "SELECT COALESCE((SELECT kind = 'compaction' FROM messages WHERE thread_id = ?1
                              ORDER BY rowid DESC LIMIT 1), 0)
             AND COALESCE((SELECT summary = ?2 FROM compactions WHERE thread_id = ?1
                           ORDER BY created_at DESC, rowid DESC LIMIT 1), 0)",
            params![thread_id, summary], |row| row.get(0),
        )?;
        if duplicate {
            return Err(DbError::Other("This chat already has a current checkpoint.".into()));
        }
        tx.execute(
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
        tx.execute(
            "INSERT INTO messages (id, thread_id, role, author, content, kind, metadata_json, tokens, created_at)
             VALUES (?1, ?2, 'system', 'system', ?3, 'compaction', ?4, ?5, ?6)",
            params![msg_id, thread_id, divider_text, meta.to_string(), after_tokens, now],
        )?;
        if tx.execute(
            "UPDATE threads SET tokens_used = ?1, updated_at = ?2, compaction_error = NULL,
             cli_session_id = '', cli_checkout_key = NULL
             WHERE id = ?3 AND tokens_used = ?4 AND archived = 0 AND status != 'running'
               AND (?5 IS NULL OR COALESCE(NULLIF(worktree_path,''),'main') = ?5)
               AND NOT EXISTS (SELECT 1 FROM runs WHERE thread_id = ?3 AND status = 'running')",
            params![after_tokens, now, thread_id, before_tokens, worktree.filter(|s| !s.is_empty())],
        )? != 1 {
            return Err(DbError::Other("The conversation changed. Refresh and try again.".into()));
        }
        tx.commit()?;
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

struct CommandThread {
    worktree: String,
    model: String,
    effort: String,
    shield: String,
    tokens: i64,
    budget: i64,
}

fn load_command_thread(db: &Db, project: &str, id: &str) -> Result<CommandThread, String> {
    db.with(|c| {
        Ok(c.query_row(
            "SELECT COALESCE(NULLIF(worktree_path, ''), 'main'), model, effort, shield_mode, tokens_used, context_window
             FROM threads WHERE id = ?1 AND project_id = ?2 AND archived = 0",
            params![id, project],
            |row| Ok(CommandThread {
                worktree: row.get(0)?,
                model: row.get(1)?,
                effort: row.get(2)?,
                shield: row.get(3)?,
                tokens: row.get(4)?,
                budget: row.get(5)?,
            }),
        ).optional()?)
    })
    .map_err(|error| error.to_string())?
    .ok_or_else(|| "Reopen the conversation in its project before running this command.".into())
}

/// Dispatch built-in commands, aliases and custom Markdown commands
/// + `!cmd` masked worktree shell + `?` shortcut overlay.
pub async fn execute_command(
    ctx: &CommandContext<'_>,
    raw_input: &str,
) -> Result<CommandExecutionResult, String> {
    execute_command_with_shell_consent(ctx, raw_input, false, None).await
}

pub async fn execute_command_with_shell_consent(
    ctx: &CommandContext<'_>,
    raw_input: &str,
    shell_confirmed: bool,
    composer_shield: Option<&str>,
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
    let thread = clean_tid
        .map(|tid| load_command_thread(ctx.db, &norm_pid, tid))
        .transpose()?;
    let selected_wt = ctx.worktree.map(str::trim).filter(|s| !s.is_empty());
    let clean_wt = thread
        .as_ref()
        .map(|t| t.worktree.as_str())
        .or(selected_wt)
        .unwrap_or("main");
    if selected_wt.is_some_and(|wt| wt != clean_wt) {
        return Err("The worktree changed. Reopen the conversation before trying again.".into());
    }

    // `!cmd` direct worktree shell execution with dynamic secret masking
    if let Some(shell_cmd) = trimmed.strip_prefix('!') {
        let shell_cmd = shell_cmd.trim();
        if shell_cmd.is_empty() {
            return Err("Provide a command after '!' (e.g. !git status).".into());
        }
        let resolved = ctx.settings.resolve(clean_pid, ctx.project_root);
        let default = resolved.effective["shieldMode"]
            .as_str()
            .unwrap_or("Guarded");
        let pinned = resolved
            .provenance
            .get("shieldMode")
            .is_some_and(|s| matches!(s.as_str(), "managed" | "cli"));
        let saved = thread.as_ref().map(|t| t.shield.as_str());
        let shield = if default == "Plan" && (pinned || saved.is_none())
            || saved == Some("Plan")
            || composer_shield == Some("Plan")
        {
            "Plan"
        } else if pinned {
            default
        } else {
            saved
                .or(composer_shield.filter(|s| *s == "Guarded"))
                .unwrap_or(default)
        };
        match shell::decide(shell_cmd, shield, &resolved.effective["permissions"]) {
            shell::Decision::Blocked => {
                return Err(if shield == "Plan" {
                    "Plan mode blocks direct shell commands. Review permissions before running this command.".into()
                } else {
                    "A permission rule blocks this shell command. Review the deny list in Settings."
                        .into()
                });
            }
            shell::Decision::Confirm if !shell_confirmed => {
                let preview = ctx.vault.masker().mask(shell_cmd);
                return Ok(CommandExecutionResult {
                    ok: true,
                    command: "!".into(),
                    kind: "shell_confirmation_required".into(),
                    message: format!(
                        "Review the command before running it in {clean_wt}.\n{preview}"
                    ),
                    ui_action: None,
                    data: json!({ "worktree": clean_wt }),
                });
            }
            _ => {}
        }
        let cwd = crate::git::execution_dir(
            &ctx.db.data_dir,
            ctx.project_id,
            ctx.project_root,
            Some(clean_wt),
        )
        .map_err(|error| error.to_string())?;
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
            command: masker.mask(&format!("!{shell_cmd}")),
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

    let selection_scope = if thread.is_some() {
        "this chat"
    } else {
        "the next chat"
    };
    let check_setting = |key: &str, value: &str| -> Result<(), String> {
        if let Some(source) = resolved.provenance.get(key)
            && matches!(source.as_str(), "managed" | "cli")
            && resolved.effective[key].as_str() != Some(value)
        {
            return Err(format!(
                "The {source} setting for {key} takes priority. Check Settings."
            ));
        }
        Ok(())
    };
    // A new composer has no row yet. Its selection is applied when the chat is created.
    // For saved conversations match the original checkout again at the time of the write.
    let update_thread =
        |field: &str, value: &str, checklist: Option<&[String]>| -> Result<(), String> {
            let Some(tid) = clean_tid else { return Ok(()) };
            let plan = checklist.map(|steps| json!(steps).to_string());
            let sql = format!(
                "UPDATE threads SET {field} = ?1, updated_at = ?2,
                plan_checklist_json = COALESCE(?3, plan_checklist_json)
             WHERE id = ?4 AND project_id = ?5 AND archived = 0
               AND COALESCE(NULLIF(worktree_path, ''), 'main') = ?6"
            );
            ctx.db
                .with(|c| {
                    if c.execute(
                        &sql,
                        params![value, now_ms(), plan, tid, norm_pid, clean_wt],
                    )? != 1
                    {
                        return Err(DbError::Other(
                            "The conversation changed. Reopen it and try again.".into(),
                        ));
                    }
                    Ok(())
                })
                .map_err(|error| error.to_string())
        };
    let current_shield = thread
        .as_ref()
        .map(|t| t.shield.as_str())
        .or_else(|| resolved.effective["shieldMode"].as_str())
        .unwrap_or("Balanced");

    match cmd.as_str() {
        // 1. Execution Modes & Strategy
        "/quick" | "/flow" | "/orchestrator" => {
            let gear = match cmd.as_str() {
                "/quick" => "Quick",
                "/flow" => "VectoFlow",
                _ => "Orchestrator",
            };
            let label = match gear {
                "Quick" => "VectoSpark",
                "VectoFlow" => "VectoLead · Follow my plan",
                _ => "VectoLead · Adapt as needed",
            };
            update_thread("mode", gear, None)?;
            let mut action = json!({ "type": "set_gear", "gear": gear });
            let detail = if raw_cmd.eq_ignore_ascii_case("/path") && current_shield != "Plan" {
                action["requirePlanApproval"] = json!(true);
                "The composer will request approval before execution."
            } else {
                "Send a message to start work."
            };
            Ok(CommandExecutionResult {
                ok: true,
                command: cmd,
                kind: "mode_changed".into(),
                message: format!("Selected {label} for {selection_scope}. {detail}"),
                ui_action: Some(action),
                data: json!({ "gear": gear, "draft": arg_str }),
            })
        }
        "/hive" => {
            let mut posts = list_hive_posts(ctx.db, &norm_pid, 0).map_err(|e| e.to_string())?;
            let leases = list_leases(ctx.db, &norm_pid).map_err(|e| e.to_string())?;
            let post_brief = matches!(raw_cmd.to_ascii_lowercase().as_str(), "/hive" | "/swarm");
            let created_post = if post_brief
                && !arg_str.is_empty()
                && let Some(tid) = clean_tid
            {
                let post = create_hive_post(ctx.db, &norm_pid, tid, "coordinator", arg_str)
                    .map_err(|e| e.to_string())?;
                posts.push(post.clone());
                Some(post)
            } else {
                None
            };
            update_thread("mode", "VectoHive", None)?;
            let message = if created_post.is_some() {
                "VectoFleet selected. Posted the team brief. No workers started."
            } else {
                "VectoFleet selected. Review the assignments and limits before starting workers."
            };
            Ok(CommandExecutionResult {
                ok: true,
                command: "/hive".into(),
                kind: "hive_active".into(),
                message: message.into(),
                ui_action: Some(json!({ "type": "set_gear", "gear": "VectoHive", "tab": "Work" })),
                data: json!({ "gear": "VectoHive", "createdPost": created_post, "posts": posts,
                              "leases": leases, "draft": arg_str }),
            })
        }
        "/plan" => {
            check_setting("shieldMode", "Plan")?;
            let steps = vec![
                if arg_str.is_empty() {
                    "Identify the scope and constraints".into()
                } else {
                    format!("Identify the scope and constraints for {arg_str}")
                },
                "Prepare a step-by-step plan".into(),
                "Review the plan before editing files".into(),
            ];
            update_thread("shield_mode", "Plan", Some(&steps))?;
            Ok(CommandExecutionResult {
                ok: true,
                command: "/plan".into(),
                kind: "plan_ready".into(),
                message: format!(
                    "Selected Plan only permissions for {selection_scope}. Send the task to request a plan."
                ),
                ui_action: Some(json!({ "type": "set_shield", "shieldMode": "Plan" })),
                data: json!({ "shieldMode": "Plan", "planChecklist": steps, "draft": arg_str }),
            })
        }
        "/goal" | "/checks" | "/pulse" | "/security" | "/code-review" => {
            workbench::execute(ctx, &cmd, arg_str, &norm_pid, clean_tid, clean_wt)
        }
        "/boost" => {
            check_setting("effort", "max")?;
            update_thread("effort", "max", None)?;
            Ok(CommandExecutionResult {
                ok: true,
                command: "/boost".into(),
                kind: "boost_enabled".into(),
                message: format!(
                    "Requested maximum effort for {selection_scope} where supported. No checks started."
                ),
                ui_action: Some(json!({ "type": "set_effort", "effort": "max" })),
                data: json!({ "effort": "max", "task": arg_str, "draft": arg_str }),
            })
        }
        "/grill-me" => Ok(guided_interview_result(
            "/grill-me",
            "Grill Me",
            "grill",
            arg_str,
            json!({ "topic": if arg_str.is_empty() { "your plan" } else { arg_str } }),
        )),

        // 2. Context, Memory & Auto-Compacting
        "/compact" => {
            let tid = clean_tid.ok_or("Open a conversation before saving a context checkpoint.")?;
            let focus = if arg_str.is_empty() {
                None
            } else {
                Some(arg_str)
            };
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
                    "Saved a context checkpoint. Estimated usage changed from {} to {} tokens.",
                    cmp.before_tokens, cmp.after_tokens
                ),
                ui_action: Some(json!({ "type": "open_tab", "tab": "Context" })),
                data: serde_json::to_value(&cmp).unwrap_or_default(),
            })
        }
        "/autocompact" => {
            let describe = |settings: &crate::settings::ResolvedSettings| {
                let auto = &settings.effective["autoCompact"];
                let (key, value) = if auto["enabled"] == false {
                    ("enabled", "off".to_string())
                } else if let Some(tokens) = auto["windowTokens"].as_u64() {
                    ("windowTokens", format!("{tokens} tokens"))
                } else {
                    (
                        "windowPercent",
                        format!("{}%", auto["windowPercent"].as_u64().unwrap_or(80)),
                    )
                };
                let source = settings
                    .provenance
                    .get(&format!("autoCompact.{key}"))
                    .map(String::as_str)
                    .unwrap_or("default");
                format!("Effective threshold is {value} ({source}).")
            };
            if arg_str.is_empty() {
                return Ok(CommandExecutionResult {
                    ok: true,
                    command: "/autocompact".into(),
                    kind: "autocompact_status".into(),
                    message: describe(&resolved),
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
            } else if norm_pid == "default" {
                "global"
            } else {
                return Err("Reopen the project before changing its threshold.".into());
            };
            let updated = ctx
                .settings
                .update_scope(scope, ctx.project_id, ctx.project_root, &patch)
                .map_err(|e| e.to_string())?;
            Ok(CommandExecutionResult {
                ok: true,
                command: "/autocompact".into(),
                kind: "autocompact_updated".into(),
                message: format!(
                    "Saved {arg_str} in {scope} settings. {}",
                    describe(&updated)
                ),
                ui_action: Some(json!({ "type": "open_tab", "tab": "Context" })),
                data: updated.effective["autoCompact"].clone(),
            })
        }
        "/context" => {
            let Some(current) = &thread else {
                return Ok(CommandExecutionResult {
                    ok: true,
                    command: "/context".into(),
                    kind: "context_empty".into(),
                    message: "Open a conversation to see its context usage.".into(),
                    ui_action: Some(json!({ "type": "open_tab", "tab": "Context" })),
                    data: Value::Null,
                });
            };
            let mut data = context::metrics(ctx.db, clean_tid.unwrap(), &resolved)
                .map_err(|e| e.to_string())?;
            let tokens = data["tokenCount"].as_i64().unwrap_or(current.tokens);
            let budget = data["tokenBudget"].as_i64().unwrap_or(current.budget);
            let auto = data["autoCompact"].clone();
            let enabled = auto["enabled"] == true;
            let ceiling = &auto["effectiveCeilingTokens"];
            let limit = if enabled {
                format!("at {ceiling} tokens")
            } else {
                "off".to_owned()
            };
            let source = match data["budgetSource"].as_str() {
                Some("codex_cache") => "model cache",
                Some("model_option") => "model option",
                _ => "local planning budget, provider limit unknown",
            };
            let rules = list_rules(&ctx.db.data_dir, ctx.project_root);
            data["rulesTokens"] = json!(
                rules
                    .iter()
                    .map(|r| context::estimate(&r.content))
                    .sum::<i64>()
            );
            data["loadedRules"] = json!(rules.iter().map(|r| &r.source).collect::<Vec<_>>());
            data["autoCompactCeiling"] = json!(enabled.then_some(ceiling));
            data["windowPercent"] = auto["windowPercent"].clone();
            data["windowTokens"] = auto["windowTokens"].clone();
            Ok(CommandExecutionResult {
                ok: true,
                command: "/context".into(),
                kind: "context_breakdown".into(),
                message: format!(
                    "{} · estimated chat usage {tokens} / {budget} tokens ({source}). Automatic checkpoints {limit}.",
                    data["model"].as_str().unwrap_or(&current.model)
                ),
                ui_action: Some(json!({ "type": "open_tab", "tab": "Context" })),
                data,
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
            let budget = crate::adapters::model_context_window(model);
            ctx.db.with(|c| {
                c.execute(
                    "INSERT INTO threads (id, project_id, title, mode, model, effort, shield_mode, worktree_path, branch, status, triage_status, provider, context_window, created_at, updated_at)
                     VALUES (?1, ?2, 'New Chat', 'Quick', ?3, ?4, ?5, ?6, ?6, 'idle', 'Active', ?7, ?8, ?9, ?9)",
                    params![new_id, pid, model, effort, shield, wt, provider, budget, now],
                )?;
                Ok(())
            }).map_err(|error| error.to_string())?;
            Ok(CommandExecutionResult {
                ok: true,
                command: "/clear".into(),
                kind: "thread_created".into(),
                message: format!("Started a clean thread ({new_id}) in worktree '{wt}'."),
                ui_action: Some(
                    json!({ "type": "select_thread", "threadId": new_id, "projectId": pid }),
                ),
                data: json!({ "threadId": new_id, "projectId": pid, "worktree": wt }),
            })
        }
        "/resume" => {
            let mut threads = ctx
                .db
                .with(|c| {
                    let mut stmt = c.prepare(
                        "SELECT id, title, worktree_path, mode FROM threads WHERE archived = 0 AND project_id = ?1 ORDER BY updated_at DESC, id",
                    )?;
                    let rows = stmt
                        .query_map(params![&norm_pid], |r| {
                            Ok(json!({
                                "id": r.get::<_, String>(0)?,
                                "title": r.get::<_, String>(1)?,
                                "projectId": norm_pid,
                                "worktree": r.get::<_, String>(2)?,
                                "gear": r.get::<_, String>(3)?
                            }))
                        })?
                        .collect::<Result<Vec<_>, _>>()?;
                    Ok(rows)
                })
                .map_err(|e| e.to_string())?;
            if !arg_str.is_empty() {
                let query = arg_str.to_lowercase();
                if let Some(index) = threads.iter().position(|item| item["id"] == arg_str) {
                    threads = vec![threads.swap_remove(index)];
                } else {
                    threads.retain(|item| {
                        item["title"]
                            .as_str()
                            .is_some_and(|title| title.to_lowercase().contains(&query))
                    });
                }
                if threads.is_empty() {
                    return Err("No matching conversation in this project. Use /resume to browse saved chats.".into());
                }
                if let [found] = threads.as_slice() {
                    return Ok(CommandExecutionResult {
                        ok: true,
                        command: "/resume".into(),
                        kind: "thread_selected".into(),
                        message: format!("Opening “{}”.", found["title"].as_str().unwrap_or("")),
                        ui_action: Some(
                            json!({ "type": "select_thread", "threadId": found["id"], "projectId": norm_pid }),
                        ),
                        data: found.clone(),
                    });
                }
            }
            Ok(CommandExecutionResult {
                ok: true,
                command: "/resume".into(),
                kind: "thread_picker".into(),
                message: format!(
                    "{} saved conversations in this project. Choose a chat to open.",
                    threads.len()
                ),
                ui_action: Some(json!({ "type": "open_thread_picker", "projectId": norm_pid })),
                data: json!({ "threads": threads }),
            })
        }
        "/rename" => {
            if arg_str.is_empty() {
                return Err("Provide a new title: /rename <title>".into());
            }
            clean_tid.ok_or("Open the conversation you want to rename.")?;
            update_thread("title", arg_str, None)?;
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
                let existing = get_project_memory(ctx.db, pid).map_err(|e| e.to_string())?;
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
            let content = get_project_memory(ctx.db, pid).map_err(|e| e.to_string())?;
            Ok(CommandExecutionResult {
                ok: true,
                command: "/memory".into(),
                kind: "memory_loaded".into(),
                message: if content.trim().is_empty() {
                    "Project memory is empty. Use /memory <note> to add shared context.".into()
                } else {
                    format!("Project memory\n{}", masker.mask(&content))
                },
                ui_action: Some(json!({ "type": "open_tab", "tab": "Context" })),
                data: json!({ "projectId": pid, "content": content }),
            })
        }
        "/learn" => {
            let pid = norm_pid.as_str();
            if arg_str.is_empty() {
                return Ok(guided_interview_result(
                    "/learn",
                    "Save Learning",
                    "learn",
                    "",
                    json!({ "projectId": pid }),
                ));
            }
            let note = arg_str;
            let existing = get_project_memory(ctx.db, pid).map_err(|e| e.to_string())?;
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
            let project = ctx
                .project_root
                .ok_or("Open a project before preparing project rules.")?;
            let root = resolve_worktree_path(project, Some(clean_wt)).map_err(|e| e.to_string())?;
            {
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
                    "Suggested rules for {clean_wt}. No files changed.\n\n{draft}\nSuggested .worktreeinclude entries\n{}",
                    suggested_includes.join("\n")
                ),
                ui_action: Some(
                    json!({ "type": "open_view", "view": "extensions", "section": "rules" }),
                ),
                data: json!({
                    "stack": detected_stack,
                    "agentsMdDraft": draft,
                    "suggestedWorktreeInclude": suggested_includes
                }),
            })
        }

        // 3. Review, Safety Shield & Git Checkpoints
        "/diff" | "/review" => {
            let pid = norm_pid.as_str();
            let wt = clean_wt;
            let root = ctx
                .project_root
                .ok_or("Open a Git project to inspect changes.")?;
            let dir = resolve_worktree_path(root, Some(wt)).map_err(|e| e.to_string())?;
            if !crate::git::is_git_repo(&dir) {
                return Err("Changes are unavailable. Open a Git project and try again.".into());
            }
            let diff = get_diff(&dir, wt, &masker).map_err(|e| e.to_string())?;
            let changed_count = diff.files.len();
            let untracked = diff.untracked_count;
            if cmd == "/diff" {
                return Ok(CommandExecutionResult {
                    ok: true,
                    command: "/diff".into(),
                    kind: "diff_loaded".into(),
                    message: format!(
                        "{wt} · {changed_count} tracked files changed · {untracked} untracked."
                    ),
                    ui_action: Some(json!({ "type": "open_tab", "tab": "Changes" })),
                    data: json!(diff),
                });
            }
            let tid = clean_tid.ok_or("Open the conversation you want reviewed.")?;
            let summary = format!(
                "Review requested for {wt} · {changed_count} tracked files changed · {untracked} untracked."
            );
            let existing = list_triage_items(ctx.db, Some(pid))
                .map_err(|e| e.to_string())?
                .into_iter()
                .find(|item| {
                    item.thread_id == tid
                        && item.worktree == wt
                        && item.title == "Review requested"
                        && item.status == "pending"
                        && item.summary == summary
                });
            if let Some(item) = existing {
                return Ok(CommandExecutionResult {
                    ok: true,
                    command: "/review".into(),
                    kind: "review_pending".into(),
                    message: format!("A review of {wt} is already in Needs attention."),
                    ui_action: Some(json!({ "type": "open_tab", "tab": "Work" })),
                    data: json!({ "triageItem": item, "changedFiles": changed_count, "untrackedCount": untracked }),
                });
            }
            let item = create_triage_item(
                ctx.db,
                pid,
                tid,
                "review",
                "",
                wt,
                "Review requested",
                &summary,
                "Needs OK",
            )
            .map_err(|e| e.to_string())?;
            Ok(CommandExecutionResult {
                ok: true,
                command: "/review".into(),
                kind: "review_requested".into(),
                message: format!("Added a human review to Needs attention. {summary}"),
                ui_action: Some(json!({ "type": "open_tab", "tab": "Work" })),
                data: json!({ "triageItem": item, "changedFiles": changed_count, "untrackedCount": untracked }),
            })
        }
        "/rewind" => {
            let root = ctx
                .project_root
                .ok_or("Open a project to use checkpoints.")?;
            let store = Checkpoints::open(ctx.db, &norm_pid, root, Some(clean_wt))
                .map_err(|error| error.to_string())?;
            let ui_action = Some(json!({ "type": "open_tab", "tab": "Changes" }));
            let args = arg_str.split_whitespace().collect::<Vec<_>>();
            let (kind, message, data) = match args.as_slice() {
                [] => {
                    let checkpoints = store.list().map_err(|error| error.to_string())?;
                    let message = format!(
                        "{} checkpoint(s) in {clean_wt}. Choose one in Changes.",
                        checkpoints.len()
                    );
                    (
                        "checkpoints_list",
                        message,
                        json!({ "checkpoints": checkpoints }),
                    )
                }
                [selector] if *selector != "--confirm" => {
                    let target = store
                        .find(selector)
                        .map_err(|error| error.to_string())?
                        .ok_or("Checkpoint not found in this checkout.")?;
                    let confirm = format!("/rewind {} --confirm", target.id);
                    let warning = if target.legacy {
                        " Its original folder is unknown."
                    } else {
                        ""
                    };
                    (
                        "rewind_confirmation_required",
                        format!(
                            "Restore “{}” in {clean_wt}?{warning} We'll save a recovery checkpoint first. To confirm, use {confirm}.",
                            target.message
                        ),
                        json!({ "checkpointId": target.id, "confirmCommand": confirm, "legacy": target.legacy }),
                    )
                }
                [selector, "--confirm"] => {
                    let (target, recovery) =
                        store.rewind(selector).map_err(|error| error.to_string())?;
                    (
                        "rewound",
                        format!(
                            "Restored “{}” in {clean_wt}. To get your previous files back, select “{}” in Changes.",
                            target.message, recovery.message
                        ),
                        json!({ "checkpointId": target.id, "restoredRef": target.reference, "recoveryCheckpoint": recovery }),
                    )
                }
                _ => return Err("Use /rewind [checkpoint_id] [--confirm].".into()),
            };
            Ok(CommandExecutionResult {
                ok: true,
                command: "/rewind".into(),
                kind: kind.into(),
                message,
                ui_action,
                data,
            })
        }
        "/shield" => {
            fn display(mode: &str) -> &str {
                match mode {
                    "Guarded" => "Careful",
                    "Plan" => "Plan only",
                    other => other,
                }
            }
            if !arg_str.is_empty() {
                let normalized = match arg_str.to_ascii_lowercase().as_str() {
                    "careful" | "guarded" => "Guarded",
                    "balanced" => "Balanced",
                    "full auto" | "fullauto" | "full-auto" | "auto" => "Full Auto",
                    "plan only" | "plan" => "Plan",
                    _ => {
                        return Err(format!(
                            "Unknown permission preset '{arg_str}'. Use Careful, Balanced, Full Auto, or Plan only."
                        ));
                    }
                };
                check_setting("shieldMode", normalized)?;
                update_thread("shield_mode", normalized, None)?;
                return Ok(CommandExecutionResult {
                    ok: true,
                    command: "/shield".into(),
                    kind: "shield_updated".into(),
                    message: format!(
                        "Selected {} permissions for {selection_scope}.",
                        display(normalized)
                    ),
                    ui_action: Some(json!({ "type": "set_shield", "shieldMode": normalized })),
                    data: json!({ "shieldMode": normalized }),
                });
            }
            let current = current_shield;
            Ok(CommandExecutionResult {
                ok: true,
                command: "/shield".into(),
                kind: "shield_status".into(),
                message: format!("Permissions for {selection_scope} · {}.", display(current)),
                ui_action: Some(
                    json!({ "type": "open_view", "view": "settings", "section": "shield" }),
                ),
                data: json!({
                    "shieldMode": current,
                    "permissions": resolved.effective["permissions"]
                }),
            })
        }

        // 4. Models, Live Subscription Quota & Diagnostics
        "/model" => {
            if !arg_str.is_empty() {
                check_setting("model", arg_str)?;
                if let Some(tid) = clean_tid {
                    let provider = infer_provider_for_model(arg_str, None);
                    let budget = crate::adapters::model_context_window(arg_str);
                    ctx.db.with(|c| {
                        if c.execute(
                            "UPDATE threads SET model = ?1, provider = ?2, updated_at = ?3, context_window = ?4,
                               context_model = NULL, context_provider = NULL,
                               cli_session_id = CASE WHEN provider = ?2 AND model = ?1 THEN cli_session_id ELSE '' END
                               WHERE id = ?5 AND project_id = ?6 AND archived = 0
                                 AND COALESCE(NULLIF(worktree_path, ''), 'main') = ?7",
                            params![arg_str, provider, now_ms(), budget, tid, norm_pid, clean_wt],
                        )? != 1 {
                            return Err(DbError::Other("The conversation changed. Reopen it and try again.".into()));
                        }
                        Ok(())
                    }).map_err(|error| error.to_string())?;
                }
                return Ok(CommandExecutionResult {
                    ok: true,
                    command: "/model".into(),
                    kind: "model_updated".into(),
                    message: format!("Selected {arg_str} for {selection_scope}."),
                    ui_action: Some(json!({ "type": "set_model", "model": arg_str })),
                    data: json!({ "model": arg_str }),
                });
            }
            let providers = list_providers();
            let current = thread
                .as_ref()
                .map(|t| t.model.as_str())
                .or_else(|| resolved.effective["model"].as_str())
                .unwrap_or("Unavailable");
            Ok(CommandExecutionResult {
                ok: true,
                command: "/model".into(),
                kind: "model_list".into(),
                message: format!("Selected model for {selection_scope} · {current}."),
                ui_action: Some(json!({ "type": "open_model_picker" })),
                data: serde_json::to_value(providers).unwrap_or_default(),
            })
        }
        "/effort" => {
            if !arg_str.is_empty() {
                let norm = arg_str.to_ascii_lowercase();
                if !matches!(norm.as_str(), "low" | "medium" | "high" | "max") {
                    return Err("Effort must be low, medium, high, or max.".into());
                }
                check_setting("effort", &norm)?;
                update_thread("effort", &norm, None)?;
                return Ok(CommandExecutionResult {
                    ok: true,
                    command: "/effort".into(),
                    kind: "effort_updated".into(),
                    message: format!(
                        "Requested {norm} effort for {selection_scope} where supported."
                    ),
                    ui_action: Some(json!({ "type": "set_effort", "effort": norm })),
                    data: json!({ "effort": norm }),
                });
            }
            let cur = thread
                .as_ref()
                .map(|t| t.effort.as_str())
                .or_else(|| resolved.effective["effort"].as_str())
                .unwrap_or("medium");
            Ok(CommandExecutionResult {
                ok: true,
                command: "/effort".into(),
                kind: "effort_status".into(),
                message: format!("Requested effort for {selection_scope} · {cur}."),
                ui_action: Some(json!({ "type": "open_model_picker" })),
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
                ui_action: Some(
                    json!({ "type": "open_view", "view": "settings", "section": "providers" }),
                ),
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
            let shield = current_shield;
            let active_leases = list_leases(ctx.db, &norm_pid)
                .map_err(|e| e.to_string())?
                .len();
            Ok(CommandExecutionResult {
                ok: true,
                command: "/status".into(),
                kind: "status_snapshot".into(),
                message: format!(
                    "Worktree {wt} · Permissions {shield} · {active_builds}/{cap} heavy builds · {active_leases} active folder leases"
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
            let report = run_doctor(ctx.vault, &resolved, ctx.project_root)
                .with_voice_packs(&ctx.db.data_dir);
            let passed = report.checks.iter().filter(|c| c.status == "pass").count();
            let results = report
                .checks
                .iter()
                .map(|check| {
                    format!(
                        "{} · {} · {}",
                        check.label,
                        check.status,
                        masker.mask(&check.detail)
                    )
                })
                .collect::<Vec<_>>()
                .join("\n");
            Ok(CommandExecutionResult {
                ok: report.ok,
                command: "/doctor".into(),
                kind: "doctor_report".into(),
                message: format!(
                    "Diagnostics · {} checks · {} passed\n{results}",
                    report.checks.len(),
                    passed
                ),
                ui_action: None,
                data: serde_json::to_value(report).unwrap_or_default(),
            })
        }
        "/changelog" => {
            let entries = vec![json!({
                "version": "0.1.0",
                "date": "2026-12-10",
                "highlights": [
                    "Local-first Rust core with SQLite WAL and zero Docker required",
                    "VectoSpark, VectoLead with optional plan approval, and VectoFleet with reviewed assignments",
                    "5-tier layered settings engine, OS Keychain vault, and dynamic SecretMasker",
                    "Built-in slash commands, context checkpoints and provider usage reports"
                ]
            })];
            Ok(CommandExecutionResult {
                ok: true,
                command: "/changelog".into(),
                kind: "changelog".into(),
                message: format!(
                    "VectoCode {}\n{}",
                    env!("CARGO_PKG_VERSION"),
                    entries[0]["highlights"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str)
                        .collect::<Vec<_>>()
                        .join("\n")
                ),
                ui_action: None,
                data: json!({ "entries": entries }),
            })
        }

        // 5. Voice Coordinator, Browser & Automations
        "/voice" => {
            let mut parts = arg_str.split_whitespace();
            let sub = parts.next().unwrap_or("").to_ascii_lowercase();
            let rest = parts.collect::<Vec<_>>().join(" ");
            if matches!(sub.as_str(), "on" | "start" | "off" | "stop" | "status")
                && !rest.is_empty()
            {
                return Err(
                    "Use /voice on, /voice off or /voice status without other arguments.".into(),
                );
            }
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
                        ui_action: sub.is_empty().then(|| json!({ "type": "open_view", "view": "settings", "section": "voice" })),
                        data: serde_json::to_value(st).unwrap_or_default(),
                    })
                }
                "on" | "start" => {
                    if ctx.voice.is_active() {
                        return Err(
                            "Live Voice is already active. End that call before starting another."
                                .into(),
                        );
                    }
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
                        message: if st.state.active
                            && st.state.active_speaker.as_ref() != Some(&st.config.speaker)
                        {
                            format!("Saved {} for the next voice call.", st.config.speaker)
                        } else {
                            format!("Voice speaker set to {}.", st.config.speaker)
                        },
                        ui_action: Some(json!({ "type": "update_voice" })),
                        data: serde_json::to_value(st).unwrap_or_default(),
                    })
                }
                "speed" => {
                    let val: f64 = rest
                        .trim()
                        .trim_end_matches('x')
                        .parse()
                        .map_err(|_| "Use a voice speed between 0.75 and 1.75.".to_string())?;
                    if !(0.75..=1.75).contains(&val) {
                        return Err("Use a voice speed between 0.75 and 1.75.".into());
                    }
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
                    let next = match rest.trim().to_ascii_lowercase().as_str() {
                        "on" | "true" | "1" => true,
                        "off" | "false" | "0" => false,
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
                            if st.config.duplex {
                                "enabled"
                            } else {
                                "disabled"
                            }
                        ),
                        ui_action: Some(json!({ "type": "update_voice" })),
                        data: serde_json::to_value(st).unwrap_or_default(),
                    })
                }
                other => Err(format!(
                    "Unknown /voice option '{other}'. Use /voice [status|on|off|speaker|speed|duplex]."
                )),
            }
        }
        "/browser" => {
            let address = if arg_str.is_empty() {
                None
            } else {
                let raw = arg_str.strip_prefix("check ").unwrap_or(arg_str).trim();
                if raw.contains(char::is_whitespace) {
                    return Err("Provide a single address with /browser <address>.".into());
                }
                let url = crate::browser::normalize_browser_url(raw).map_err(|e| e.to_string())?;
                let checked = crate::review::validate_preview_url(&url, &resolved.effective);
                if !checked.allowed {
                    return Err(checked.reason);
                }
                checked.normalized_url
            };
            Ok(CommandExecutionResult {
                ok: true,
                command: "/browser".into(),
                kind: "browser_task".into(),
                message: if address.is_some() {
                    "Review the browser address and choose Go to open it.".into()
                } else {
                    "Opening Browser.".into()
                },
                ui_action: Some(
                    json!({ "type": "open_tab", "tab": "Browser", "address": address }),
                ),
                data: json!({ "address": address }),
            })
        }
        "/automation" => {
            let schedules = list_schedules(ctx.db, Some(&norm_pid)).map_err(|e| e.to_string())?;
            let words = arg_str.split_whitespace().collect::<Vec<_>>();
            match words.as_slice() {
                ["list"] => Ok(CommandExecutionResult {
                    ok: true,
                    command: "/schedule".into(),
                    kind: "schedules_list".into(),
                    message: format!(
                        "{} saved schedules. Choose Run now to start a task.",
                        schedules.len()
                    ),
                    ui_action: Some(
                        json!({ "type": "open_view", "view": "schedules", "section": "list" }),
                    ),
                    data: json!({ "schedules": schedules }),
                }),
                ["pause", id] => {
                    if !schedules.iter().any(|s| s.id == *id) {
                        return Err(
                            "Select a schedule ID from this project with /schedule list.".into(),
                        );
                    }
                    let item = update_schedule(
                        ctx.db,
                        id,
                        PatchScheduleInput {
                            enabled: Some(false),
                            ..Default::default()
                        },
                    )
                    .map_err(|error| error.to_string())?;
                    Ok(CommandExecutionResult {
                        ok: true,
                        command: "/schedule".into(),
                        kind: "schedule_paused".into(),
                        message: format!("Paused “{}”.", item.name),
                        ui_action: Some(json!({ "type": "open_view", "view": "schedules" })),
                        data: json!(item),
                    })
                }
                ["resume", id] => {
                    let item = schedules
                        .iter()
                        .find(|s| s.id == *id)
                        .ok_or("Select a schedule ID from this project with /schedule list.")?;
                    Ok(CommandExecutionResult {
                        ok: true,
                        command: "/schedule".into(),
                        kind: "schedule_confirmation_required".into(),
                        message: format!("Review the timer for “{}” before starting it.", item.name),
                        ui_action: Some(
                            json!({ "type": "open_view", "view": "schedules", "section": "resume" }),
                        ),
                        data: json!(item),
                    })
                }
                [] | ["create"] => Ok(guided_interview_result(
                    "/automation",
                    "Setup Automation",
                    "schedule",
                    "",
                    json!({ "schedules": schedules }),
                )),
                ["create", rest @ ..] => Ok(guided_interview_result(
                    "/automation",
                    "Setup Automation",
                    "schedule",
                    &rest.join(" "),
                    json!({ "schedules": schedules }),
                )),
                _ => Ok(guided_interview_result(
                    "/automation",
                    "Setup Automation",
                    "schedule",
                    arg_str,
                    json!({ "schedules": schedules }),
                )),
            }
        }
        "/loop" if arg_str.is_empty() => {
            let schedules = list_schedules(ctx.db, Some(&norm_pid)).map_err(|e| e.to_string())?;
            Ok(CommandExecutionResult {
                ok: true,
                command: cmd,
                kind: "schedules_list".into(),
                message: "Choose an interval and task in Schedules. Nothing has been saved.".into(),
                ui_action: Some(
                    json!({ "type": "open_view", "view": "schedules", "section": "loop" }),
                ),
                data: json!({ "schedules": schedules }),
            })
        }
        "/loop" => {
            let (interval_str, task_str) = arg_str
                .split_once(char::is_whitespace)
                .ok_or("Provide an interval and a task, for example /loop 5m check status.")?;
            let task_str = task_str.trim();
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
                    enabled: false,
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
                message: format!(
                    "Saved a paused task for {clean_wt} every {interval_str}. Start a timer in Schedules after reviewing the task."
                ),
                ui_action: Some(json!({ "type": "open_view", "view": "schedules" })),
                data: serde_json::to_value(created).unwrap_or_default(),
            })
        }

        // 6. Extensibility & Settings
        "/settings" => {
            let section = arg_str.to_ascii_lowercase();
            let section =
                match section.as_str() {
                    "" => "general",
                    "permissions" => "shield",
                    "usage" => "providers",
                    "diagnostics" => "parity",
                    "automations" => "hooks",
                    "worktrees" => "git",
                    "context" => "browser",
                    "environment" | "schedules" => "workspace",
                    "general" | "appearance" | "providers" | "connectors" | "github" | "voice"
                    | "companion" | "extensions" | "shield" | "vault" | "git" | "browser"
                    | "workspace" | "hooks" | "parity" => section.as_str(),
                    _ => return Err(
                        "Unknown settings section. Use /settings to see the available sections."
                            .into(),
                    ),
                };
            Ok(CommandExecutionResult {
                ok: true,
                command: "/settings".into(),
                kind: "open_settings".into(),
                message: format!("Opening Settings -> {section}."),
                ui_action: Some(
                    json!({ "type": "open_view", "view": "settings", "section": section }),
                ),
                data: json!({ "section": section, "provenanceCount": resolved.provenance.len() }),
            })
        }
        "/install-plugin" => Ok(guided_interview_result(
            "/install-plugin",
            "Install Plugin",
            "plugin",
            arg_str,
            json!({}),
        )),
        "/create-plugin" => Ok(guided_interview_result(
            "/create-plugin",
            "Create Plugin",
            "plugin",
            arg_str,
            json!({}),
        )),
        "/setup-connector" => Ok(guided_interview_result(
            "/setup-connector",
            "Setup Connector",
            "connector",
            arg_str,
            json!({}),
        )),
        "/create-skill" => Ok(guided_interview_result(
            "/create-skill",
            "Create Skill",
            "skill",
            arg_str,
            json!({}),
        )),
        "/setup-agent" => Ok(guided_interview_result(
            "/setup-agent",
            "Setup Agent Preset",
            "agent",
            arg_str,
            json!({}),
        )),
        "/fork" => {
            let mut action = json!({ "type": "fork_thread" });
            if !arg_str.is_empty() {
                action["title"] = json!(arg_str);
            }
            Ok(CommandExecutionResult {
                ok: true,
                command: "/fork".into(),
                kind: "fork_thread".into(),
                message: if arg_str.is_empty() {
                    "Forking this conversation into a new branch.".into()
                } else {
                    format!("Forking this conversation as “{arg_str}”.")
                },
                ui_action: Some(action),
                data: json!({ "title": arg_str }),
            })
        }
        "/brief" => Ok(guided_interview_result(
            "/brief",
            "Workspace Brief",
            "brief",
            arg_str,
            json!({}),
        )),
        "/review-pr" => Ok(guided_interview_result(
            "/review-pr",
            "Review PR",
            "review-pr",
            arg_str,
            json!({}),
        )),
        "/handoff" => Ok(guided_interview_result(
            "/handoff",
            "Session Handoff",
            "handoff",
            arg_str,
            json!({}),
        )),
        "/setup-mcp" => {
            let mcp = get_mcp_config(&ctx.db.data_dir, ctx.project_root, &resolved);
            let low = arg_str.to_ascii_lowercase();
            if matches!(low.as_str(), "list" | "status") {
                return Ok(CommandExecutionResult {
                    ok: true,
                    command: "/mcp".into(),
                    kind: "mcp_status".into(),
                    message: "Loaded MCP server registry and Layer 1 CLI inheritance status."
                        .into(),
                    ui_action: Some(
                        json!({ "type": "open_view", "view": "extensions", "section": "mcp" }),
                    ),
                    data: serde_json::to_value(mcp).unwrap_or_default(),
                });
            }
            let subject = arg_str
                .strip_prefix("add ")
                .or_else(|| arg_str.strip_prefix("create "))
                .or_else(|| arg_str.strip_prefix("setup "))
                .or_else(|| arg_str.strip_prefix("connect "))
                .unwrap_or(arg_str);
            Ok(guided_interview_result(
                "/setup-mcp",
                "Setup MCP Server",
                "mcp",
                subject,
                serde_json::to_value(mcp).unwrap_or_default(),
            ))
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
                    "Opening automation settings.".into()
                },
                ui_action: Some(
                    json!({ "type": "open_view", "view": "settings", "section": "hooks" }),
                ),
                data: hooks,
            })
        }
        "/plugins" => {
            let plugins = crate::plugins::list(ctx.db, &norm_pid).map_err(|e| e.to_string())?;
            let available = plugins.iter().filter(|p| p.enabled && !p.excluded).count();
            let skills = scan_skills(&ctx.db.data_dir, ctx.project_root);
            let rules = list_rules(&ctx.db.data_dir, ctx.project_root);
            Ok(CommandExecutionResult {
                ok: true,
                command: "/plugins".into(),
                kind: "plugins_status".into(),
                message: format!(
                    "{available} of {} prompt plugins available here. Review Workspace and This project in Extensions.",
                    plugins.len()
                ),
                ui_action: Some(
                    json!({ "type": "open_view", "view": "extensions", "section": "plugins" }),
                ),
                data: json!({ "skills": skills, "rules": rules, "availablePlugins": available, "pluginCount": plugins.len() }),
            })
        }
        "/agents" => {
            let leases = list_leases(ctx.db, &norm_pid).map_err(|e| e.to_string())?;
            let triage = list_triage_items(ctx.db, Some(&norm_pid)).map_err(|e| e.to_string())?;
            let mut roles = Vec::new();
            let mut message = String::new();
            if let Some(tid) = clean_tid {
                let latest = ctx.db.with(|c| Ok(c.query_row(
                    "SELECT id FROM runs WHERE project_id = ?1 AND thread_id = ?2 ORDER BY started_at DESC LIMIT 1",
                    params![norm_pid, tid], |row| row.get::<_, String>(0),
                ).optional()?)).map_err(|error| error.to_string())?;
                if let Some(id) = latest
                    && let Some(run) = crate::orchestrator::list_thread_runs(ctx.db, tid)
                        .map_err(|error| error.to_string())?
                        .into_iter()
                        .find(|r| r.id == id)
                {
                    let stage = if matches!(run.status.as_str(), "interrupted" | "running") {
                        run.checkpoint_stage.as_deref().unwrap_or("preparing")
                    } else {
                        ""
                    };
                    message = format!("{} · {} {stage} · {}. ", run.id, run.status, run.model);
                    if let Some(route) = &run.routing {
                        if let Some(planner) = &route.planner {
                            roles.push(json!({"role":"planner", "provider":planner.target.provider, "model":planner.target.model}));
                        }
                        roles.push(
                            json!({"role":"builder","provider":run.provider,"model":run.model}),
                        );
                        message.push_str(&route.reason);
                    } else if run.provider != "multi" {
                        roles.push(
                            json!({"role":"agent","provider":run.provider,"model":run.model}),
                        );
                    }
                    for w in &run.worker_events {
                        if run.provider == "multi" || w.provider == "local-check" {
                            roles.push(json!({"role":w.worker,"provider":w.provider,"worktree":w.worktree,"status":w.status}));
                        }
                    }
                    if run.status == "interrupted" && run.provider != "multi" {
                        message.push_str(" Once the previous tools have stopped, use /agents resume RUN MODEL --stopped -- next step.");
                    } else if run.git_evidence.is_some()
                        || run.worker_events.iter().any(|w| w.git_evidence.is_some())
                    {
                        message.push_str(&format!(
                            " Check this version with /agents evidence {}.",
                            run.id
                        ));
                    }
                }
            }
            let choices: Vec<_> = list_providers()
                .providers
                .into_iter()
                .filter(|provider| provider.installed && provider.authenticated)
                .flat_map(|provider| provider.models.into_iter().take(3))
                .collect();
            if !choices.is_empty() {
                message.push_str(&format!(
                    " Available models include {}.",
                    choices.join(", ")
                ));
            }
            message.push_str(" Use /agents auto MODEL [MODEL] -- task or /agents plan MODEL build MODEL -- task.");
            Ok(CommandExecutionResult {
                ok: true,
                command: "/agents".into(),
                kind: "agents_status".into(),
                message: message.trim().into(),
                ui_action: Some(json!({ "type": "open_tab", "tab": "Work" })),
                data: json!({ "roles": roles, "leases": leases, "triageCount": triage.len() }),
            })
        }

        // Custom `.vectocode/commands/*.md` fallback
        other => {
            let custom = list_commands(&ctx.db.data_dir, ctx.project_root)
                .into_iter()
                .find(|item| {
                    item.source.ends_with("_custom") && item.name.eq_ignore_ascii_case(other)
                });
            let Some(registered) = custom else {
                if let Some(result) =
                    crate::plugins::expand(ctx.db, &norm_pid, other, arg_str, &masker)
                        .map_err(|e| e.to_string())?
                {
                    return Ok(result);
                }
                return Err(format!(
                    "Unknown slash command '{raw_cmd}'. Type / to browse available commands."
                ));
            };
            let stem = registered.name.trim_start_matches('/');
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
                    && !path.is_symlink()
                    && let Ok(body) = std::fs::read_to_string(&path)
                {
                    let rendered = masker.mask(&body.replace("$ARGUMENTS", arg_str));
                    return Ok(CommandExecutionResult {
                        ok: true,
                        command: other.to_string(),
                        kind: "custom_command".into(),
                        message: rendered.clone(),
                        ui_action: None,
                        data: json!({
                            "source": registered.file_path,
                            "prompt": rendered,
                            "args": arg_str
                        }),
                    });
                }
            }
            Err(format!(
                "Unknown slash command '{raw_cmd}'. Type / to browse available commands."
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn all_builtin_commands_custom_commands_shell_and_autocompact_work() {
        let dir = std::env::temp_dir().join(format!("vc-cmd-test-{}", uuid::Uuid::new_v4()));
        let data_dir = dir.join("data");
        let repo_dir = dir.join("repo");
        std::fs::create_dir_all(repo_dir.join(".vectocode/commands")).unwrap();
        assert!(
            std::process::Command::new("git")
                .args(["init", "-q"])
                .current_dir(&repo_dir)
                .status()
                .unwrap()
                .success()
        );
        std::fs::write(
            repo_dir.join(".vectocode/commands/hello-team.md"),
            "# Greet the team\nHello from custom command: $ARGUMENTS",
        )
        .unwrap();
        std::fs::write(
            repo_dir.join("AGENTS.md"),
            "# Rules\n- Keep secrets masked\n",
        )
        .unwrap();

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

        std::fs::write(
            repo_dir.join(".vectocode/commands/orch.md"),
            "Shadowed by a project command",
        )
        .unwrap();
        let cmds = list_commands(&data_dir, Some(&repo_dir));
        assert!(!cmds.iter().any(|command| command.name == "/orch"));
        let builtin_count = cmds.iter().filter(|c| c.source == "builtin").count();
        assert_eq!(builtin_count, 15, "expected 15 focused built-in commands");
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

        let mode = execute_command(&ctx, "/orch Check the layout")
            .await
            .unwrap();
        assert_eq!(mode.command, "/orchestrator");
        assert_eq!(mode.data["draft"], "Check the layout");
        assert_eq!(mode.ui_action.unwrap()["gear"], "Orchestrator");
        assert_eq!(
            db.with(|c| Ok(
                c.query_row("SELECT COUNT(*) FROM runs", [], |row| row.get::<_, i64>(0))?
            ))
            .unwrap(),
            0
        );
        let browser = execute_command(&ctx, "/browser localhost:4177/docs")
            .await
            .unwrap();
        let action = browser.ui_action.unwrap();
        assert_eq!(action["address"], "http://localhost:4177/docs");
        assert_eq!(action["type"], "open_tab");
        assert!(
            execute_command(&ctx, "/browser javascript:alert(0)")
                .await
                .is_err()
        );
        let review = execute_command(&ctx, "/review").await.unwrap();
        assert_eq!(review.kind, "review_requested");
        let again = execute_command(&ctx, "/review").await.unwrap();
        assert_eq!(again.kind, "review_pending");
        assert_eq!(
            again.data["triageItem"]["id"],
            review.data["triageItem"]["id"]
        );
        assert_eq!(list_triage_items(&db, Some("proj_1")).unwrap().len(), 1);

        // Test every single built-in command dispatches without error or stub
        for c in cmds.iter().filter(|c| c.source == "builtin") {
            let input = match c.name.as_str() {
                "/rename" => "/rename Renamed Thread".to_string(),
                "/learn" => "/learn Preserve the current worktree".to_string(),
                "/goal" => "/goal Verify the worktree".to_string(),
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

        // !cmd executes with secret masking after leaving /plan.
        execute_command(&ctx, "/shield Balanced").await.unwrap();
        let shell = execute_command(&ctx, "!echo my-super-secret-999")
            .await
            .unwrap();
        assert!(!shell.message.contains("my-super-secret-999"));
        assert!(shell.message.contains("***"));

        // ? shortcut overlay
        let shortcuts = execute_command(&ctx, "?").await.unwrap();
        assert_eq!(shortcuts.kind, "shortcuts");

        // Compaction preserved plan and wrote DB record
        let cmp_count: i64 = db
            .with(|c| {
                Ok(c.query_row(
                    "SELECT COUNT(*) FROM compactions WHERE thread_id = 'thr_1'",
                    [],
                    |r| r.get(0),
                )?)
            })
            .unwrap();
        assert!(cmp_count >= 1);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn commands_preserve_scope_choices_and_explicit_consent() {
        let dir = std::env::temp_dir().join(format!("vc-choices-{}", uuid::Uuid::new_v4()));
        let db = Db::open_in_dir(&dir).unwrap();
        let settings = SettingsStore::new(dir.clone(), json!({}));
        let vault = SecretVault::new(dir.clone(), true);
        let limiter = HeavyBuildLimiter::new();
        let voice = VoiceEngine::new();
        db.with(|c| {
            c.execute_batch(
                "INSERT INTO projects (id, name, path, created_at, updated_at)
                 VALUES ('one', 'One', '', 1, 1), ('two', 'Two', '', 1, 1);
                 INSERT INTO threads (id, project_id, title, worktree_path, created_at, updated_at)
                 VALUES ('a', 'one', 'Test', 'copy', 1, 1), ('b', 'one', 'Test two', 'main', 1, 1),
                        ('c', 'two', 'Elsewhere', 'main', 1, 1), ('d', 'one', 'Archived', 'main', 1, 1);
                 UPDATE threads SET archived = 1 WHERE id = 'd';"
            )?;
            Ok(())
        }).unwrap();
        let ctx = CommandContext {
            db: &db,
            settings: &settings,
            vault: &vault,
            limiter: &limiter,
            voice: &voice,
            project_id: Some("one"),
            project_root: None,
            thread_id: Some("a"),
            worktree: Some("copy"),
        };
        let defaults = settings.resolve(None, None).effective;
        let no_chat = CommandContext {
            thread_id: None,
            project_id: None,
            worktree: None,
            ..ctx
        };
        let boost = execute_command(&no_chat, "/boost").await.unwrap();
        assert_eq!(boost.ui_action.unwrap()["effort"], "max");
        assert!(execute_command(&no_chat, "/rename Unbound").await.is_err());
        assert_eq!(
            execute_command(&ctx, "/shield Careful").await.unwrap().data["shieldMode"],
            "Guarded"
        );
        assert_eq!(
            shortcuts_payload()["shortcuts"][0]["action"],
            "Move focus to the previous control"
        );
        for input in ["/boost", "/model local:fixture", "/shield Plan only"] {
            assert!(execute_command(&ctx, input).await.unwrap().ok);
        }
        let updated = load_command_thread(&db, "one", "a").unwrap();
        assert_eq!(updated.effort, "max");
        assert_eq!(updated.model, "local:fixture");
        assert_eq!(updated.shield, "Plan");
        assert!(
            execute_command_with_shell_consent(&ctx, "!echo read", true, Some("Full Auto"))
                .await
                .is_err()
        );
        assert!(
            execute_command_with_shell_consent(&no_chat, "!echo read", true, Some("Plan"))
                .await
                .is_err()
        );
        assert!(
            execute_command_with_shell_consent(&no_chat, "!cat .env", true, None)
                .await
                .is_err()
        );
        let prompt =
            execute_command_with_shell_consent(&no_chat, "!echo ready", false, Some("Guarded"))
                .await
                .unwrap();
        assert_eq!(prompt.kind, "shell_confirmation_required");
        let ran =
            execute_command_with_shell_consent(&no_chat, "!echo ready", true, Some("Guarded"))
                .await
                .unwrap();
        assert!(ran.ok && ran.message.contains("ready"));
        assert_eq!(settings.resolve(None, None).effective, defaults);
        for stale in [
            CommandContext {
                thread_id: Some("c"),
                ..ctx
            },
            CommandContext {
                thread_id: Some("d"),
                ..ctx
            },
            CommandContext {
                worktree: Some("main"),
                ..ctx
            },
        ] {
            assert!(execute_command(&stale, "/effort low").await.is_err());
            assert!(execute_command(&stale, "/clear").await.is_err());
        }
        assert!(execute_command(&ctx, "/resume Elsewhere").await.is_err());
        assert!(execute_command(&ctx, "/resume Archived").await.is_err());
        let choices = execute_command(&ctx, "/resume TEST").await.unwrap();
        assert_eq!(choices.kind, "thread_picker");
        assert_eq!(choices.data["threads"].as_array().unwrap().len(), 2);
        let selected = execute_command(&ctx, "/resume b")
            .await
            .unwrap()
            .ui_action
            .unwrap();
        assert_eq!(selected["threadId"], "b");
        assert_eq!(selected["projectId"], "one");
        let opened = execute_command(&ctx, "/clear")
            .await
            .unwrap()
            .ui_action
            .unwrap();
        let new_id = opened["threadId"].as_str().unwrap();
        assert_eq!(
            load_command_thread(&db, "one", new_id).unwrap().worktree,
            "copy"
        );
        assert_eq!(load_command_thread(&db, "one", "a").unwrap().effort, "max");

        for input in [
            "/loop 5m",
            "/loop nonsense check",
            "/goal 99h Out of range",
        ] {
            assert!(execute_command(&ctx, input).await.is_err(), "{input}");
        }
        let learn_guided = execute_command(&ctx, "/learn").await.unwrap();
        assert_eq!(
            learn_guided.ui_action.unwrap()["type"],
            "chat_guided_interview"
        );
        let form = execute_command(&ctx, "/loop").await.unwrap();
        assert_eq!(form.ui_action.unwrap()["section"], "loop");
        assert!(list_schedules(&db, None).unwrap().is_empty());
        let saved = execute_command(&ctx, "/loop 30s check health")
            .await
            .unwrap()
            .data;
        assert_eq!(saved["enabled"], false);
        assert_eq!(saved["worktree"], "copy");
        let resume = format!("/schedule resume {}", saved["id"].as_str().unwrap());
        assert_eq!(
            execute_command(&ctx, &resume).await.unwrap().kind,
            "schedule_confirmation_required"
        );
        assert!(execute_command(&no_chat, &resume).await.is_err());
        assert!(!list_schedules(&db, None).unwrap()[0].enabled);

        let status = execute_command(&ctx, "/voice").await.unwrap();
        assert_eq!(status.ui_action.unwrap()["section"], "voice");
        assert!(!voice.is_active());
        execute_command(&ctx, "/voice off").await.unwrap();
        assert_eq!(
            db.with(
                |c| Ok(c.query_row("SELECT COUNT(*) FROM voice_sessions", [], |r| r
                    .get::<_, i64>(0))?)
            )
            .unwrap(),
            0
        );
        assert!(queue_steer_message(&db, "a", "  \t\n ").is_err());
        assert!(list_queued_steers(&db, "a").is_empty());
        db.with(|c| {
            c.execute_batch(
                "INSERT INTO runs(id, project_id, thread_id, started_at, worktree_label, checkout_key)
                 VALUES ('live','one','a',1,'copy','checkout-copy'),('other','one','a',2,'main','checkout-main');"
            )?;
            Ok(())
        }).unwrap();
        let queued = queue_steer_message(&db, "a", "  First  ").unwrap();
        let row: (String,String,String) = db.with(|c| Ok(c.query_row(
            "SELECT content, worktree_label, checkout_key FROM steering_queue WHERE id = ?1", [queued.id],
            |row| Ok((row.get(0)?,row.get(1)?,row.get(2)?)),
        )?)).unwrap();
        assert_eq!(row, ("First".into(), "copy".into(), "checkout-copy".into()));
        assert!(queue_steer_message(&db, "d", "Archived").is_err());
        db.with(|c| {
            c.execute("UPDATE projects SET archived = 1 WHERE id = 'one'", [])?;
            Ok(())
        })
        .unwrap();
        assert!(queue_steer_message(&db, "a", "Archived project").is_err());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn stop_is_idempotent_and_keeps_other_runs_and_completed_results() {
        use crate::orchestrator::{RunRegistry, cancel_thread_run};
        let dir = std::env::temp_dir().join(format!("vc-stop-{}", uuid::Uuid::new_v4()));
        let db = Db::open_in_dir(&dir).unwrap();
        let registry = RunRegistry::new();
        let (events, mut stream) = tokio::sync::broadcast::channel(8);
        db.with(|c| {
            c.execute_batch(
                "INSERT INTO threads(id,project_id,title,status,created_at,updated_at)
                 VALUES ('t','default','Stop','running',0,0);
                 INSERT INTO runs(id,thread_id,started_at,status,execution_owner,output_text)
                 VALUES ('one','t',1,'running',NULL,''),
                        ('finished','t',2,'completed',NULL,'keep'),
                        ('other','t',3,'running','another-engine','');",
            )?;
            Ok(())
        })
        .unwrap();
        let one = registry.register("one");
        let other = registry.register("other");
        let finished = registry.register("finished");
        let cancel = |id| cancel_thread_run(&db, &registry, &events, "t", id);
        assert_eq!(cancel("one").unwrap()["status"], "canceled");
        assert!(*one.borrow());
        let event = stream.try_recv().unwrap();
        assert_eq!(event["type"], "run.canceled");
        assert_eq!(event["runId"], "one");
        let duplicate = registry.register("one");
        assert_eq!(cancel("one").unwrap()["status"], "canceled");
        assert!(!*duplicate.borrow());
        assert!(
            cancel("other")
                .unwrap_err()
                .to_string()
                .contains("another VectoCode process")
        );
        assert!(
            cancel("finished")
                .unwrap_err()
                .to_string()
                .contains("already ended")
        );
        assert!(!*other.borrow() && !*finished.borrow());
        assert!(stream.try_recv().is_err());
        db.with(|c| {
            for (id, status, text) in [
                ("one", "canceled", ""),
                ("finished", "completed", "keep"),
                ("other", "running", ""),
            ] {
                let row: (String, String) = c.query_row(
                    "SELECT status,output_text FROM runs WHERE id=?1",
                    [id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )?;
                assert_eq!(row, (status.to_string(), text.to_string()));
            }
            assert_eq!(
                c.query_row("SELECT status FROM threads WHERE id='t'", [], |r| r
                    .get::<_, String>(0))?,
                "running"
            );
            Ok(())
        })
        .unwrap();
        drop(db);
        let _ = std::fs::remove_dir_all(dir);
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
        for (alias, canonical) in [
            ("/spark", "/quick"),
            ("/lead", "/orchestrator"),
            ("/vectolead", "/orchestrator"),
            ("/director", "/orchestrator"),
            ("/vectodirector", "/orchestrator"),
            ("/vectoconduct", "/orchestrator"),
            ("/conduct", "/orchestrator"),
            ("/conductor", "/orchestrator"),
            ("/path", "/flow"),
            ("/fleet", "/hive"),
            ("/swarm", "/hive"),
        ] {
            assert_eq!(canonical_command_name(alias), canonical);
        }
        assert_eq!(orch.source, "compat");
        assert_eq!(cmds.iter().filter(|c| c.source == "builtin").count(), 15);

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

        let draft = execute_command(&ctx, "/fleet keep this private")
            .await
            .unwrap();
        assert!(draft.data["createdPost"].is_null());
        assert_eq!(draft.data["draft"], "keep this private");
        let path = execute_command(&ctx, "/path outline a change")
            .await
            .unwrap();
        assert_eq!(path.ui_action.unwrap()["requirePlanApproval"], true);
        assert_eq!(path.data["gear"], "VectoFlow");
        let r1 = execute_command(&ctx, "/orchestrator").await.unwrap();
        assert!(r1.ok);
        assert_eq!(r1.command, "/orchestrator");
        assert_eq!(r1.data["gear"], "Orchestrator");
        assert_eq!(
            r1.ui_action,
            Some(json!({ "type": "set_gear", "gear": "Orchestrator" }))
        );

        let saved_mode: String = db
            .with(|c| {
                Ok(
                    c.query_row("SELECT mode FROM threads WHERE id = 'thr_orch'", [], |r| {
                        r.get(0)
                    })?,
                )
            })
            .unwrap();
        assert_eq!(saved_mode, "Orchestrator");

        // Switch back to Quick then test /orch alias
        let _ = execute_command(&ctx, "/quick").await.unwrap();
        let r2 = execute_command(&ctx, "/orch").await.unwrap();
        assert!(r2.ok);
        assert_eq!(r2.command, "/orchestrator");
        assert_eq!(r2.data["gear"], "Orchestrator");
        let saved_mode2: String = db
            .with(|c| {
                Ok(
                    c.query_row("SELECT mode FROM threads WHERE id = 'thr_orch'", [], |r| {
                        r.get(0)
                    })?,
                )
            })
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
        let mem = execute_command(&ctx, "/memory Remember general rule")
            .await
            .unwrap();
        assert_eq!(mem.data["projectId"], "default");
        let res = execute_command(&ctx, "/resume").await.unwrap();
        let resumed = res.data["threads"].as_array().unwrap();
        assert!(resumed.iter().any(|t| t["id"] == "thr_gen"));
        assert!(!resumed.iter().any(|t| t["id"] == "thr_other"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn chat_create_slash_commands_are_discoverable_and_return_guided_ui_actions() {
        let dir = std::env::temp_dir().join(format!("vc-cmd-create-{}", uuid::Uuid::new_v4()));
        let db = Db::open_in_dir(&dir).unwrap();
        let settings = SettingsStore::new(dir.clone(), json!({}));
        let vault = SecretVault::new(dir.clone(), true);
        let limiter = HeavyBuildLimiter::new();
        let voice = VoiceEngine::new();

        let cmds = list_commands(&dir, None);
        assert_eq!(cmds.iter().filter(|c| c.source == "builtin").count(), 15);
        for name in [
            "/setup-mcp",
            "/install-plugin",
            "/create-plugin",
            "/setup-connector",
            "/create-skill",
            "/setup-agent",
            "/automation",
            "/fork",
            "/grill-me",
            "/learn",
            "/brief",
            "/review-pr",
            "/handoff",
        ] {
            let entry = cmds
                .iter()
                .find(|c| c.name == name)
                .unwrap_or_else(|| panic!("expected {name} in command list"));
            assert_eq!(entry.source, "guided");
        }
        assert_eq!(canonical_command_name("/mcp"), "/setup-mcp");
        assert_eq!(canonical_command_name("/mcp-setup"), "/setup-mcp");
        assert_eq!(canonical_command_name("/connect-mcp"), "/setup-mcp");
        assert_eq!(canonical_command_name("/plugin"), "/create-plugin");
        assert_eq!(canonical_command_name("/plugin-setup"), "/create-plugin");
        assert_eq!(canonical_command_name("/connect"), "/setup-connector");
        assert_eq!(canonical_command_name("/skill"), "/create-skill");
        assert_eq!(canonical_command_name("/skills"), "/create-skill");
        assert_eq!(canonical_command_name("/agent"), "/setup-agent");
        assert_eq!(canonical_command_name("/create-agent"), "/setup-agent");
        assert_eq!(canonical_command_name("/schedule"), "/automation");
        assert_eq!(canonical_command_name("/schedule-setup"), "/automation");
        assert_eq!(canonical_command_name("/grill"), "/grill-me");

        let ctx = CommandContext {
            db: &db,
            settings: &settings,
            vault: &vault,
            limiter: &limiter,
            voice: &voice,
            project_id: None,
            project_root: None,
            thread_id: None,
            worktree: None,
        };

        for (input, expected_cmd, expected_label, expected_subject) in [
            ("/setup-mcp Notion", "/setup-mcp", "Setup MCP Server", Some("Notion")),
            ("/mcp connect GitHub", "/setup-mcp", "Setup MCP Server", Some("GitHub")),
            ("/install-plugin", "/install-plugin", "Install Plugin", None),
            ("/create-plugin release notes", "/create-plugin", "Create Plugin", Some("release notes")),
            ("/plugin", "/create-plugin", "Create Plugin", None),
            ("/setup-connector Linear", "/setup-connector", "Setup Connector", Some("Linear")),
            ("/create-skill code review", "/create-skill", "Create Skill", Some("code review")),
            ("/setup-agent QA Reviewer", "/setup-agent", "Setup Agent Preset", Some("QA Reviewer")),
            ("/automation every Monday summarize PRs", "/automation", "Setup Automation", Some("every Monday summarize PRs")),
            ("/schedule", "/automation", "Setup Automation", None),
            ("/grill-me auth flow", "/grill-me", "Grill Me", Some("auth flow")),
            ("/learn", "/learn", "Save Learning", None),
            ("/brief", "/brief", "Workspace Brief", None),
            ("/review-pr main", "/review-pr", "Review PR", Some("main")),
            ("/handoff", "/handoff", "Session Handoff", None),
        ] {
            let res = execute_command(&ctx, input).await.unwrap();
            assert!(res.ok, "{input} should succeed");
            assert_eq!(res.command, expected_cmd);
            let action = res.ui_action.expect("expected chat_guided_interview ui_action");
            assert_eq!(action["type"], "chat_guided_interview");
            assert_eq!(action["command"], expected_cmd);
            assert_eq!(action["label"], expected_label);
            assert_eq!(action["autoSend"], true);
            let prompt = action["prompt"].as_str().unwrap_or("");
            assert!(!prompt.trim().is_empty(), "prompt should be populated for {input}");
            if expected_cmd.starts_with("/setup-") || expected_cmd.starts_with("/create-") || expected_cmd == "/install-plugin" || expected_cmd == "/automation" {
                assert!(
                    prompt.contains("Vault") && prompt.contains("one short clarifying question"),
                    "setup prompt should enforce 1-question interview + Vault secret rule: {prompt}"
                );
            }
            assert_eq!(action["subject"].as_str(), expected_subject);
        }

        // /fork returns structured fork_thread ui_action
        let forked = execute_command(&ctx, "/fork Alt approach").await.unwrap();
        assert!(forked.ok);
        let fork_action = forked.ui_action.unwrap();
        assert_eq!(fork_action["type"], "fork_thread");
        assert_eq!(fork_action["title"], "Alt approach");

        // Preserve existing list/status views on /mcp status and /schedule list
        let mcp_status = execute_command(&ctx, "/mcp status").await.unwrap();
        assert_eq!(mcp_status.kind, "mcp_status");
        assert_eq!(mcp_status.ui_action.unwrap()["type"], "open_view");

        let sched_list = execute_command(&ctx, "/schedule list").await.unwrap();
        assert_eq!(sched_list.kind, "schedules_list");
        assert_eq!(sched_list.ui_action.unwrap()["section"], "list");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn delete_take_and_auto_drain_queued_steers_handle_modes_and_worktrees() {
        let dir = std::env::temp_dir().join(format!("vc-steer-ops-{}", uuid::Uuid::new_v4()));
        let db = Db::open_in_dir(&dir).unwrap();
        db.with(|c| {
            c.execute(
                "INSERT INTO threads (id, project_id, title, worktree_path, created_at, updated_at)
                 VALUES ('thr_s', 'default', 'Steer Ops', 'main', 1, 1)",
                [],
            )?;
            Ok(())
        })
        .unwrap();

        let legacy = queue_steer_message(&db, "thr_s", "Legacy retained note").unwrap();
        let ui_one =
            queue_steer_message_with_mode(&db, "thr_s", "Auto follow-up 1", true).unwrap();
        let ui_two =
            queue_steer_message_with_mode(&db, "thr_s", "Auto follow-up 2", true).unwrap();
        let doomed =
            queue_steer_message_with_mode(&db, "thr_s", "Remove me", true).unwrap();

        // Simulate checkout_key drift on promoted/auto-drained rows.
        db.with(|c| {
            c.execute(
                "UPDATE steering_queue SET checkout_key = 'old-drifted-checkout' WHERE thread_id = 'thr_s'",
                [],
            )?;
            Ok(())
        })
        .unwrap();

        // Delete removes only the targeted pending row.
        assert!(delete_queued_steer(&db, "thr_s", &doomed.id).unwrap());
        assert!(!delete_queued_steer(&db, "thr_s", &doomed.id).unwrap());

        // Take atomically promotes one note regardless of checkout_key drift.
        let promoted = take_queued_steer(&db, "thr_s", &ui_one.id)
            .unwrap()
            .expect("expected promoted steer");
        assert_eq!(promoted.content, "Auto follow-up 1");
        assert_eq!(promoted.status, "delivered");
        assert!(take_queued_steer(&db, "thr_s", &ui_one.id).unwrap().is_none());

        // Auto-drain consumes only auto_drain=1 rows for matching worktree and preserves legacy auto_drain=0.
        assert!(take_all_auto_drain_steers(&db, "thr_s", "other-wt").unwrap().is_empty());
        let drained = take_all_auto_drain_steers(&db, "thr_s", "main").unwrap();
        assert_eq!(drained.len(), 1);
        assert_eq!(drained[0].id, ui_two.id);
        assert_eq!(drained[0].content, "Auto follow-up 2");

        // Legacy note remains queued for manual next turn.
        let remaining = list_queued_steers(&db, "thr_s");
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].id, legacy.id);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
