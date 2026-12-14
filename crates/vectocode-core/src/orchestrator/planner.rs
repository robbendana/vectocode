//! Provider inference, Planner + Executor pairing validation, local endpoint resolution,
//! and pre-execution workspace capability checklists.
use super::ThreadRunParams;
use crate::adapters::{detect_local_endpoints, is_safe_local_endpoint_url};
use crate::git::{is_git_repo, list_workspace_files_recursive};
use crate::passwords;
use crate::settings::ResolvedSettings;
use serde_json::Value;
use std::path::Path;

pub fn infer_provider_for_model(model: &str, explicit: Option<&str>) -> String {
    if let Some(p) = explicit.map(str::trim).filter(|s| !s.is_empty()) {
        return p.to_ascii_lowercase();
    }
    let lower = model.trim().to_ascii_lowercase();
    if lower.starts_with("ollama:") || lower.starts_with("local:") {
        "local".to_string()
    } else if lower.starts_with("agy:") || lower.starts_with("antigravity:") {
        "agy".to_string()
    } else if lower.starts_with("codex:") {
        "codex".to_string()
    } else if lower.starts_with("claude:") {
        "claude".to_string()
    } else if lower.starts_with("gemini")
        || lower.starts_with("agy")
        || lower.contains("orchestrator")
    {
        "agy".to_string()
    } else if lower.starts_with("gpt")
        || lower.starts_with("o3")
        || lower.starts_with("o4")
        || lower.starts_with("codex")
    {
        "codex".to_string()
    } else {
        "claude".to_string()
    }
}

pub fn validate_planner_executor_pairing(
    gear: &str,
    model: &str,
    executor_model: &str,
) -> Result<(), String> {
    let primary_locked = crate::adapters::is_agy_orchestrator_model(model);
    let exec_trimmed = executor_model.trim();
    if !exec_trimmed.is_empty() && crate::adapters::is_agy_orchestrator_model(exec_trimmed) {
        return Err(
            "Antigravity Orchestrator presets cannot be used as an Executor. Choose a standard model for the Executor."
                .into(),
        );
    }
    if primary_locked && !exec_trimmed.is_empty() {
        return Err(
            "Antigravity Orchestrator presets already pair their own planner and executor. Choose a standard model to set a custom Executor."
                .into(),
        );
    }
    if primary_locked && matches!(gear, "Orchestrator" | "VectoFlow") {
        return Err(
            "Antigravity Orchestrator presets already run their own planner and executor loop. Use VectoSpark with this preset, or choose a standard model for VectoLead."
                .into(),
        );
    }
    Ok(())
}

pub(crate) fn resolved_executor(p: &ThreadRunParams) -> Option<(String, String, String)> {
    let exec_model = p.executor_model.trim();
    if exec_model.is_empty() || crate::adapters::is_agy_orchestrator_model(&p.model) {
        return None;
    }
    let exec_provider = infer_provider_for_model(exec_model, None);
    let exec_effort = if p.executor_effort.trim().is_empty() {
        p.effort.clone()
    } else {
        p.executor_effort.trim().to_string()
    };
    Some((exec_provider, exec_model.to_string(), exec_effort))
}

pub(super) fn build_orchestrator_plan(
    p: &ThreadRunParams,
    resolved: &ResolvedSettings,
    cwd: &Path,
    ram_cap: usize,
) -> (Vec<String>, Vec<String>, String) {
    let respect_gitignore = resolved.effective["respectGitignore"]
        .as_bool()
        .unwrap_or(true);
    let sample_files = list_workspace_files_recursive(cwd, respect_gitignore, 12);
    let git_ready = is_git_repo(cwd);
    let allowlist: Vec<String> = resolved.effective["browser"]["allowlist"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_else(|| vec!["localhost".into(), "127.0.0.1".into()]);
    let vault_logins = passwords::status(&p.vault, &p.db.data_dir)
        .map(|s| s.count)
        .unwrap_or(0);

    let lower = p.prompt.to_lowercase();
    let mut specialists = vec!["workspace".to_string()];
    if [
        "browser", "web", "url", "http", "site", "page", "preview", "frontend", "ui", "form",
    ]
    .iter()
    .any(|kw| lower.contains(kw))
    {
        specialists.push("chromium-browser".to_string());
    }
    if [
        "screen",
        "desktop",
        "window",
        "screenshot",
        "computer use",
        "mouse",
        "click",
    ]
    .iter()
    .any(|kw| lower.contains(kw))
    {
        specialists.push("computer-use".to_string());
    }
    if [
        "login",
        "sign in",
        "vault",
        "password",
        "account",
        "credential",
    ]
    .iter()
    .any(|kw| lower.contains(kw))
    {
        specialists.push("vault-logins".to_string());
    }
    if [
        "connector",
        "notion",
        "slack",
        "linear",
        "google",
        "webhook",
        "mcp",
        "search",
    ]
    .iter()
    .any(|kw| lower.contains(kw))
    {
        specialists.push("connectors".to_string());
    }
    if git_ready
        || [
            "git",
            "github",
            "branch",
            "commit",
            "pr",
            "pull request",
            "issue",
            "diff",
        ]
        .iter()
        .any(|kw| lower.contains(kw))
    {
        specialists.push("git-github".to_string());
    }

    let short_goal: String = p.prompt.trim().chars().take(90).collect();
    let mut checklist = vec![
        format!(
            "Inspect workspace ({} indexed files in '{}') and map scope for: {}",
            sample_files.len(),
            p.worktree,
            short_goal
        ),
        format!(
            "Check the tools available for {} against {} allowed browser destinations, {} saved Vault logins and this model’s permissions",
            specialists.join(", "),
            allowlist.len(),
            vault_logins,
        ),
        format!(
            "Execute changes via {}/{} honoring {} Safety Shield and RAM build cap ({})",
            p.provider, p.model, p.shield_mode, ram_cap
        ),
        "Check the tracked Git diff, evaluate review gates, and summarize the result".to_string(),
    ];
    if p.shield_mode == "Plan" || p.shield_mode == "Guarded" {
        checklist.push(format!(
            "Pause external or write actions for user OK under {} Shield rules",
            p.shield_mode
        ));
    }

    let file_preview = if sample_files.is_empty() {
        "none indexed yet".to_string()
    } else {
        sample_files
            .iter()
            .take(6)
            .cloned()
            .collect::<Vec<_>>()
            .join(", ")
    };
    let capability_brief = format!(
        "Workspace files ({}): {file_preview}\nBuilt-in Chromium browser allowlist: {}\nComputer Use: subject to {} Shield\nVault logins stored: {vault_logins}\nUse only tools supplied to this call. Report any unavailable connection before relying on its result.\nGit/GitHub repo detected: {}\nRAM heavy-build concurrency cap: {ram_cap}\nRelevant tools: {}",
        sample_files.len(),
        allowlist.join(", "),
        p.shield_mode,
        if git_ready { "yes" } else { "no" },
        specialists.join(", ")
    );

    (checklist, specialists, capability_brief)
}

pub async fn resolve_local_endpoint_url(
    resolved: &ResolvedSettings,
    env_vars: &[(String, String)],
    provider: &str,
    model: &str,
) -> Option<String> {
    let is_local =
        provider == "local" || model.starts_with("ollama:") || model.starts_with("local:");
    if !is_local {
        return None;
    }
    for key in ["localEndpointUrl", "localModelUrl", "ollamaUrl"] {
        if let Some(raw) = resolved.effective.get(key).and_then(Value::as_str) {
            let trimmed = raw.trim();
            if !trimmed.is_empty() && is_safe_local_endpoint_url(trimmed) {
                return Some(trimmed.to_string());
            }
        }
    }
    for env_key in ["VECTOCODE_LOCAL_ENDPOINT", "OLLAMA_HOST", "LOCAL_MODEL_URL"] {
        if let Some((_, val)) = env_vars.iter().find(|(k, _)| k == env_key) {
            let trimmed = val.trim();
            if !trimmed.is_empty() && is_safe_local_endpoint_url(trimmed) {
                return Some(trimmed.to_string());
            }
        }
    }
    let discovered = detect_local_endpoints().await;
    let name = crate::adapters::strip_provider_prefix(model);
    discovered
        .iter()
        .find(|e| e.reachable && e.models.iter().any(|id| id == name))
        .or_else(|| discovered.iter().find(|e| e.reachable))
        .map(|e| e.url.clone())
}

pub fn compact_planner_card_summary(raw_plan: &str, executor_label: &str, failed: bool) -> String {
    if failed {
        return "Planning stopped with an error".into();
    }
    let headline = raw_plan
        .lines()
        .map(|line| {
            line.trim()
                .trim_start_matches(|c: char| matches!(c, '#' | '*' | '-' | '>' | '`' | ' '))
                .trim_end_matches(|c: char| matches!(c, '*' | '`' | ' '))
                .trim()
        })
        .find(|line| !line.is_empty());
    let base = if executor_label.is_empty() {
        "Plan ready".to_string()
    } else {
        format!("Plan ready — handed off to {executor_label}")
    };
    let Some(first) = headline else {
        return base.chars().take(140).collect();
    };
    let combined = format!("{base} · {first}");
    if combined.chars().count() <= 140 {
        combined
    } else {
        let mut s: String = combined.chars().take(139).collect();
        s = s.trim_end().to_string();
        s.push('…');
        s
    }
}
