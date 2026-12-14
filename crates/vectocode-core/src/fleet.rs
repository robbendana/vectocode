//! Reviewable team plans. Model selection is pure local policy over the
//! available catalog. A launch consumes one server-side copy of the plan.
mod compose;
mod runtime;
use crate::adapters::{self, ProvidersSnapshot};
use crate::connector_grants::Access;
use crate::db::{Db, now_ms};
use crate::evidence;
use crate::git::{self, run_git};
use crate::orchestrator::{
    self, HiveRunParams, HiveWorkerSpec, OrchError, OrchResult, paths_overlap,
};
use crate::routing::{self, Target};
use crate::settings::{ResolvedSettings, SettingsStore};
pub(crate) use runtime::Dispatch;
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, Weak};

const MAX_WORKERS: usize = crate::settings::MAX_HEAVY_TASKS as usize;
const TTL_MS: i64 = 120_000;
const CHANGED: &str =
    "The task, checkout, model or permissions changed. Recheck the team before starting.";
fn conflict(message: impl Into<String>) -> OrchError {
    OrchError::Conflict(message.into())
}
fn digest(value: Value) -> String {
    format!("{:x}", Sha256::digest(value.to_string()))
}

#[derive(Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Request {
    pub project_id: String,
    pub thread_id: String,
    pub goal: String,
    goal_id: Option<String>,
    #[serde(default)]
    workers: Vec<Worker>,
    candidates: Option<Vec<Target>>,
    max_parallel: Option<u32>,
    max_calls: Option<u32>,
    max_minutes: Option<u32>,
    #[serde(default)]
    local_only: bool,
    #[serde(default)]
    independent_review: bool,
    reviewer: Option<Target>,
    #[serde(default)]
    stop_on_blocker: bool,
    #[serde(default)]
    goal_lead: Option<Target>,
    #[serde(default)]
    team_size: Option<u32>,
    #[serde(default)]
    guidance: Option<String>,
}

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Worker {
    #[serde(default)]
    id: String,
    name: String,
    role: String,
    folder: String,
    task: String,
    check: String,
    #[serde(default)]
    depends_on: Vec<String>,
    #[serde(default)]
    read_only: bool,
    #[serde(default)]
    required_tools: Vec<String>,
    pin: Option<Target>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct Assignment {
    #[serde(flatten)]
    worker: Worker,
    selected: Option<Target>,
    reason: String,
    blockers: Vec<String>,
    tools: Vec<String>,
    cost: String,
    worktree: String,
    pinned: bool,
    selection: &'static str,
    #[serde(skip)]
    grants: String,
    #[serde(skip)]
    endpoint: Option<String>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct Choice {
    #[serde(flatten)]
    target: Target,
    eligible: bool,
    reason: String,
    cost: String,
    #[serde(skip)]
    endpoint: Option<String>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct Preview {
    review_version: String,
    project_id: String,
    thread_id: String,
    goal: String,
    worktree: String,
    branch: String,
    base_commit: String,
    approval_id: Option<String>,
    expires_at_ms: Option<i64>,
    ready: bool,
    blockers: Vec<String>,
    max_parallel: u32,
    max_calls: Option<u32>,
    max_minutes: Option<u32>,
    ram_cap: u32,
    local_only: bool,
    independent_review: bool,
    stop_on_blocker: bool,
    shield_mode: String,
    effort: String,
    models: Vec<Choice>,
    workers: Vec<Assignment>,
    reviewer: Option<Target>,
    review_reason: String,
    integration_worktree: String,
    #[serde(skip)]
    goal_id: Option<String>,
    goal_lead: Option<Target>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    team_size: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    guidance: Option<String>,
    goal_checks: Vec<String>,
    #[serde(skip)]
    goal_proof: String,
    #[serde(skip)]
    run_id: String,
    #[serde(skip)]
    binding: Binding,
}

#[derive(Clone, PartialEq, Eq)]
struct Binding {
    root: PathBuf,
    source: PathBuf,
    key: String,
    head: String,
    branch: String,
    worktree: String,
    shield: String,
    effort: String,
    policy: String,
    fingerprint: String,
    ram_cap: u32,
    denied: Vec<String>,
}

fn binding(db: &Db, settings: &SettingsStore, project: &str, thread: &str) -> OrchResult<Binding> {
    let (root,worktree,mut shield,effort,identity)=db.with(|c| Ok(c.query_row(
        "SELECT p.path,COALESCE(NULLIF(t.worktree_path,''),'main'),t.shield_mode,t.effort,t.mode,t.provider,t.model
         FROM threads t JOIN projects p ON p.id=t.project_id
         WHERE t.id=?1 AND p.id=?2 AND t.archived=0 AND p.archived=0",
        params![thread,project], |r| Ok((PathBuf::from(r.get::<_,String>(0)?),r.get::<_,String>(1)?,
            r.get::<_,String>(2)?,r.get::<_,String>(3)?,json!([r.get::<_,String>(4)?,r.get::<_,String>(5)?,r.get::<_,String>(6)?]))),
    ).optional()?))?.ok_or_else(||conflict("Choose an active chat in a Git project."))?;
    let source = git::resolve_worktree_path(&root, Some(&worktree))
        .map_err(|_| conflict("The selected working copy is unavailable."))?;
    let key = evidence::checkout_key(&source).ok_or_else(|| conflict(CHANGED))?;
    let head = evidence::head_commit(&source).ok_or_else(|| {
        conflict(
            "Initialize Git with a first commit in this folder before launching a parallel VectoFleet team (each worker needs its own isolated branch copy).",
        )
    })?;
    let branch = run_git(&source, &["symbolic-ref", "--short", "HEAD"])
        .map_err(|_| conflict("Select a local branch for the team."))?
        .trim()
        .to_string();
    let fingerprint=evidence::review_fingerprint(&source).ok_or_else(||conflict("Cannot verify this checkout. Resolve conflicts, protected untracked files or oversized changes first."))?;
    let resolved = settings.resolve(Some(project), Some(&root));
    let ram_cap = resolved.effective["ramHeavyBuildCap"]
        .as_u64()
        .unwrap_or(1)
        .clamp(1, u64::from(crate::settings::MAX_HEAVY_TASKS)) as u32;
    let configured = resolved.effective["shieldMode"]
        .as_str()
        .unwrap_or("Balanced");
    if configured == "Plan" || (configured == "Guarded" && shield != "Plan") {
        shield = configured.into();
    }
    let policy = digest(json!([identity, resolved.effective, resolved.provenance]));
    let denied = resolved.effective["permissions"]["deny"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect();
    Ok(Binding {
        root,
        source,
        key,
        head,
        branch,
        worktree,
        shield,
        effort,
        policy,
        fingerprint,
        ram_cap,
        denied,
    })
}

/// Evaluate explicit project file denials for a reviewed path and for each
/// submitted result. Native tools still enforce their own runtime policies.
fn denied_paths(rules: &[String], read_only: bool) -> Result<regex::RegexSet, String> {
    let mut expressions = vec![];
    for rule in rules {
        let raw = rule.trim();
        let (tool, pattern) = raw
            .split_once('(')
            .and_then(|(t, p)| p.strip_suffix(')').map(|p| (t.trim(), p.trim())))
            .unwrap_or((raw, "*"));
        match tool.to_ascii_lowercase().as_str() {
            "*" | "read" => {}
            "write" | "edit" if !read_only => {}
            _ => continue,
        }
        let normalized = pattern.replace('\\', "/");
        let normalized = normalized
            .trim_start_matches("./")
            .trim_end_matches("/**")
            .trim_end_matches('/');
        let (prefix, rest) = normalized
            .strip_prefix("**/")
            .map_or(("", normalized), |r| ("(?:.*/)?", r));
        let body = regex::escape(rest).replace(r"\*", ".*").replace(r"\?", ".");
        expressions.push(format!("(?i)^{prefix}{body}(?:/.*)?$"));
    }
    regex::RegexSet::new(expressions)
        .map_err(|_| "The project path rules could not be checked.".into())
}

fn task(id: &str, role: &str, folder: &str, task: &str, check: &str, read_only: bool) -> Worker {
    Worker {
        id: id.into(),
        name: role.into(),
        role: role.into(),
        folder: folder.into(),
        task: task.into(),
        check: check.into(),
        read_only,
        ..Default::default()
    }
}

fn propose(goal: &str, source: &Path, read_only: bool) -> Vec<Worker> {
    let lower = goal.to_lowercase();
    let words = lower
        .split(|c: char| !c.is_alphanumeric())
        .collect::<HashSet<_>>();
    let mentions = |terms: &[&str]| terms.iter().any(|x| words.contains(x));
    let folder = |dirs: &[&'static str]| {
        dirs.iter()
            .copied()
            .find(|dir| source.join(dir).is_dir() && !source.join(dir).is_symlink())
            .unwrap_or(dirs[0])
    };
    let mut jobs = vec![];
    let check_only = read_only
        || (mentions(&[
            "explain", "research", "inspect", "analyze", "review", "audit",
        ]) && !mentions(&["fix", "build", "change", "add", "implement", "write"]));
    if mentions(&[
        "api",
        "backend",
        "runtime",
        "server",
        "database",
        "storage",
        "retry",
        "retries",
        "timeout",
        "migration",
    ]) {
        jobs.push(task(
            "runtime",
            "Runtime engineer",
            folder(&["server", "backend", "src", "crates", "api"]),
            "Own the runtime behavior and contracts in scope.",
            "Reproduce the failure and verify the expected response.",
            check_only,
        ));
    }
    if mentions(&[
        "ui",
        "frontend",
        "dashboard",
        "screen",
        "form",
        "charts",
        "layout",
        "design",
        "interface",
    ]) {
        // Many applications keep the UI under src. Never propose two writers
        // for that same tree if a runtime assignment already owns it.
        let path = folder(&["ui", "frontend", "web", "client", "src"]);
        if let Some(shared) = jobs.iter_mut().find(|w| w.folder == path) {
            shared.name = "Application engineer".into();
            shared.role = shared.name.clone();
            shared
                .task
                .push_str(" Include the visible interface and its states.");
            shared
                .check
                .push_str(" Check loading, errors, keyboard access and narrow layouts.");
        } else {
            jobs.push(task(
                "ui",
                "UI engineer",
                path,
                "Own the visible interface and its states.",
                "Check loading, errors, keyboard access and narrow layouts.",
                check_only,
            ));
        }
    }
    if mentions(&[
        "tests",
        "test",
        "regression",
        "coverage",
        "boundaries",
        "race",
    ]) {
        jobs.push(task(
            "test",
            "Test engineer",
            folder(&["tests", "test", "spec"]),
            "Cover boundary values, duplicate actions, interruptions and recovery.",
            "Show the regression and the expected outcome with controlled fixtures.",
            check_only,
        ));
    }
    if mentions(&["documentation", "docs", "guide", "readme"]) {
        jobs.push(task(
            "docs",
            "Documentation writer",
            folder(&["docs", "README.md"]),
            "Explain the changed workflow and recovery steps.",
            "Check the steps against the documented behavior.",
            check_only,
        ));
    }
    if mentions(&["accessibility", "keyboard", "a11y"]) {
        jobs.push(task(
            "accessibility",
            "Accessibility reviewer",
            folder(&["accessibility", "a11y"]),
            "Review focus, navigation, labels and announcements without editing files.",
            "Record specific failures and reproduction steps.",
            true,
        ));
    }
    if lower.contains("edge-case analyst")
        || lower.contains("edge case analyst")
        || mentions(&["irreversible", "payments", "billing", "corruption"])
    {
        jobs.push(task(
            "edge",
            "Edge-case analyst",
            "risk-review",
            "Challenge high-impact assumptions and identify failure sequences without editing.",
            "Describe timing, harm, expected protections and a recovery check.",
            true,
        ));
    }
    if jobs.is_empty() {
        jobs.push(task(
            "owner",
            if check_only {
                "Analyst"
            } else {
                "Project engineer"
            },
            ".",
            goal,
            "Demonstrate the outcome and record any remaining blocker.",
            check_only,
        ));
    }
    // A general brief still gets an independent perspective. This helper
    // reads its own copy of the base commit and cannot contribute a patch.
    if jobs.len() == 1 && !lower.contains("single helper") {
        let (id, role) = if jobs[0].id == "edge" {
            ("review", "Independent reviewer")
        } else {
            ("edge", "Edge-case analyst")
        };
        jobs.push(task(id,role,&jobs[0].folder,
            "Inspect the starting behavior independently. Look for overlooked inputs, failure paths and regressions. Do not edit.",
            "Report concrete edge cases the owner should check on the combined copy.",true));
    }
    jobs
}

fn validate_workers(
    workers: &mut [Worker],
    binding: &Binding,
    settings: &ResolvedSettings,
) -> Result<(), String> {
    if workers.is_empty() || workers.len() > MAX_WORKERS {
        return Err("Choose between 1 and 64 assignments.".into());
    }
    let mut names = HashSet::new();
    let mut ids = HashSet::new();
    let read = denied_paths(&binding.denied, true)?;
    let write = denied_paths(&binding.denied, false)?;
    for (index, w) in workers.iter_mut().enumerate() {
        if w.id.is_empty() {
            w.id = format!("assignment-{}", index + 1);
        }
        w.name = w.name.trim().to_string();
        w.folder = w.folder.trim().replace('\\', "/");
        if w.id.len() > 48
            || !w
                .id
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
            || !ids.insert(w.id.clone())
        {
            return Err(
                "Use a unique assignment ID with up to 48 letters, digits, dashes or underscores."
                    .into(),
            );
        }
        if w.name.is_empty()
            || !names.insert(w.name.to_lowercase())
            || w.role.trim().is_empty()
            || w.task.trim().is_empty()
            || w.check.trim().is_empty()
        {
            return Err(
                "Each assignment needs a unique owner name, role, task and acceptance check."
                    .into(),
            );
        }
        if w.name.len() > 100
            || w.role.len() > 100
            || w.task.len() > 8_000
            || w.check.len() > 2_000
            || w.folder.len() > 512
            || w.name.chars().any(char::is_control)
            || w.role.chars().any(char::is_control)
            || w.folder.chars().any(char::is_control)
            || w.required_tools.len() > 32
            || w.required_tools
                .iter()
                .any(|s| s.trim().is_empty() || s.len() > 100)
        {
            return Err("Use shorter names, tasks and checks without control characters.".into());
        }
        if w.folder.is_empty()
            || w.folder.contains([':', '*', '?'])
            || git::is_forbidden_secret_path(&w.folder)
            || git::workspace_child(&binding.source, &w.folder).is_err()
            || w.folder
                .split('/')
                .any(|p| p.is_empty() || p == ".." || (p == "." && w.folder != "."))
        {
            return Err("Choose a regular file or folder inside the project. Avoid links, keys and wildcard paths.".into());
        }
        if [
            "edge-case analyst",
            "edge case analyst",
            "accessibility reviewer",
            "log analyst",
            "independent reviewer",
        ]
        .contains(&w.role.to_lowercase().as_str())
            || binding.shield == "Plan"
        {
            w.read_only = true;
        }
        if read.is_match(&w.folder) || !w.read_only && write.is_match(&w.folder) {
            return Err(
                "A project permission rule blocks an assignment path. Choose a permitted path."
                    .into(),
            );
        }
        if !w.read_only
            && let Some(allow) = settings.effective["sandbox"]["allowWrite"].as_array()
            && !allow.is_empty()
            && !allow.iter().filter_map(Value::as_str).any(|raw| {
                let root = raw.trim_end_matches("/**").trim_end_matches('/');
                root == "." || w.folder == root || w.folder.starts_with(&format!("{root}/"))
            })
        {
            return Err("A requested folder is outside this project's write allowance.".into());
        }
    }
    let mut resolved = HashSet::new();
    for _ in 0..workers.len() {
        for w in workers.iter() {
            if w.depends_on.iter().all(|id| resolved.contains(id)) {
                resolved.insert(w.id.clone());
            }
        }
    }
    if resolved.len() != workers.len() {
        return Err(
            "Every dependency must reference another assignment in an acyclic plan.".into(),
        );
    }
    for (i, w) in workers.iter().enumerate() {
        if workers[i + 1..]
            .iter()
            .any(|b| !w.read_only && !b.read_only && paths_overlap(&w.folder, &b.folder))
        {
            return Err(
                "Choose disjoint ownership paths. A parent folder also reserves its children."
                    .into(),
            );
        }
    }
    Ok(())
}

async fn catalog(local: bool, remote: bool) -> ProvidersSnapshot {
    let mut listed = if remote {
        if adapters::is_test_adapter_mode() {
            adapters::list_providers()
        } else {
            tokio::task::spawn_blocking(adapters::list_providers)
                .await
                .unwrap_or(ProvidersSnapshot {
                    providers: vec![],
                    local_endpoints: vec![],
                })
        }
    } else {
        ProvidersSnapshot {
            providers: vec![],
            local_endpoints: vec![],
        }
    };
    if local {
        listed.local_endpoints = adapters::detect_local_endpoints().await;
    }
    listed
}

pub(crate) fn valid_target(target: &Target) -> bool {
    let clean = adapters::strip_provider_prefix(&target.model);
    matches!(
        target.provider.as_str(),
        "claude" | "agy" | "codex" | "local"
    ) && !clean.is_empty()
        && target.model.len() <= 256
        && !clean.starts_with('-')
        && adapters::strip_provider_prefix(clean) == clean
        && (clean == target.model
            || target.model.starts_with(&format!("{}:", target.provider))
            || (target.provider == "local" && target.model.starts_with("ollama:")))
        && !target
            .model
            .chars()
            .any(|c| c.is_whitespace() || c.is_control())
}

pub(crate) fn resolve_target(
    catalog: &ProvidersSnapshot,
    target: &Target,
    local_only: bool,
) -> Result<Option<String>, String> {
    if !valid_target(target) {
        return Err("Choose a supported exact model ID.".into());
    }
    if target.provider == "local" {
        let clean = adapters::strip_provider_prefix(&target.model);
        let mut found = catalog.local_endpoints.iter().filter(|e| {
            e.reachable
                && adapters::is_safe_local_endpoint_url(&e.url)
                && e.models.iter().any(|model| model == clean)
        });
        let endpoint = found
            .next()
            .ok_or("This exact local model is unavailable.")?;
        if found.next().is_some() {
            return Err(
                "More than one local runtime serves this model. Choose a unique target.".into(),
            );
        }
        Ok(Some(endpoint.url.clone()))
    } else if local_only {
        Err("Local-only work cannot use a remote CLI.".into())
    } else if !routing::connected(catalog, target) {
        Err("This exact CLI model is missing or disconnected.".into())
    } else {
        Ok(None)
    }
}

fn choices(db: &Db, request: &Request, snapshot: &ProvidersSnapshot) -> OrchResult<Vec<Choice>> {
    let mut candidates = request.candidates.clone().unwrap_or_else(|| {
        let mut result = vec![];
        for l in &snapshot.local_endpoints {
            for model in &l.models {
                let target = Target {
                    provider: "local".into(),
                    model: model.clone(),
                };
                if !result.contains(&target) {
                    result.push(target);
                }
            }
        }
        for p in &snapshot.providers {
            for model in &p.models {
                result.push(Target {
                    provider: p.id.clone(),
                    model: model.clone(),
                });
            }
        }
        result
    });
    if candidates.len() > 256 || request.candidates.as_ref().is_some_and(Vec::is_empty) {
        return Err(OrchError::Invalid(
            "Choose between one and 256 exact models.".into(),
        ));
    }
    let mut distinct = HashSet::new();
    candidates.retain(|t| distinct.insert((t.provider.clone(), t.model.clone())));
    Ok(db.with(|c| {
        Ok(candidates
            .into_iter()
            .map(|target| {
                let local = target.provider == "local";
                let result = resolve_target(snapshot, &target, request.local_only)
                    .and_then(|ep| routing::fleet_capacity(c, &target, None).map(|()| ep));
                let eligible = result.is_ok();
                let reason = result.as_ref().err().cloned().unwrap_or_else(|| {
                    if local {
                        "Available on this device for text-only analysis.".into()
                    } else {
                        "Connected subscription with capacity in both usage windows.".into()
                    }
                });
                let cost = if local {
                    "Local compute"
                } else {
                    "Subscription allowance. No paid API fallback."
                }
                .into();
                Choice {
                    target,
                    eligible,
                    reason,
                    cost,
                    endpoint: result.unwrap_or_default(),
                }
            })
            .collect())
    })?)
}

fn access_digest(access: &Access) -> String {
    digest(json!([
        access.inherit_cli,
        access.enabled_native,
        access.disabled_native,
        access.native_servers,
        access.servers
    ]))
}
fn tools(access: &Access) -> Vec<String> {
    let mut names = access
        .servers
        .keys()
        .chain(access.enabled_native.iter())
        .cloned()
        .collect::<Vec<_>>();
    names.sort();
    names.dedup();
    names
}
fn grant(
    db: &Db,
    settings: &SettingsStore,
    project: &str,
    binding: &Binding,
    worker: &Worker,
    target: &Target,
) -> Result<Access, String> {
    if target.provider == "local" && !worker.read_only {
        return Err("A local text endpoint cannot edit project files.".into());
    }
    if worker.read_only
        && target.provider != "local"
        && !adapters::can_request_plan(&target.provider)
    {
        return Err("This model has no supported read-only mode.".into());
    }
    let shield = if worker.read_only {
        "Plan"
    } else {
        &binding.shield
    };
    let access = adapters::launch_access(
        db,
        settings,
        Some(project),
        Some(&binding.root),
        &target.provider,
        &target.model,
        shield,
    )?;
    let names = tools(&access);
    if let Some(missing) = worker.required_tools.iter().find(|n| !names.contains(n)) {
        return Err(format!(
            "Required tool '{missing}' is unavailable for the selected model and permissions."
        ));
    }
    Ok(access)
}

#[derive(Default)]
struct GuidanceHints {
    add_qa: bool,
    fewer: bool,
    balance_providers: bool,
}

fn parse_guidance_hints(guidance: Option<&str>) -> GuidanceHints {
    let Some(raw) = guidance.map(str::trim).filter(|s| !s.is_empty()) else {
        return GuidanceHints::default();
    };
    let lower = raw.to_ascii_lowercase();
    let words: HashSet<&str> = lower
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    let has = |terms: &[&str]| terms.iter().any(|t| words.contains(t));
    GuidanceHints {
        add_qa: has(&["qa", "reviewer", "tester", "quality"])
            || lower.contains("add qa")
            || lower.contains("qa reviewer"),
        fewer: has(&["fewer", "smaller", "minimal", "trim", "lean"])
            || lower.contains("less agents")
            || lower.contains("single helper"),
        balance_providers: has(&["balance", "balanced", "spread", "diverse"])
            || lower.contains("across providers")
            || lower.contains("mix providers"),
    }
}

fn refine_proposed_workers(
    workers: &mut Vec<Worker>,
    team_size: Option<u32>,
    hints: &GuidanceHints,
) {
    let base_folder = workers
        .first()
        .map(|w| w.folder.clone())
        .unwrap_or_else(|| ".".into());

    if hints.add_qa
        && !workers
            .iter()
            .any(|w| matches!(w.id.as_str(), "qa" | "review" | "test"))
    {
        workers.push(task(
            "qa",
            "QA reviewer",
            &base_folder,
            "Review behavior, regressions, and edge cases independently without editing files.",
            "Report concrete verification findings and remaining risks.",
            true,
        ));
    }

    let desired = team_size
        .map(|n| n as usize)
        .or_else(|| hints.fewer.then(|| workers.len().saturating_sub(1).max(1)));
    let Some(target_len) = desired else {
        return;
    };
    if workers.len() > target_len {
        workers.truncate(target_len.max(1));
    } else if workers.len() < target_len {
        let extras = [
            (
                "qa",
                "QA reviewer",
                "Review behavior, regressions, and edge cases independently without editing files.",
                "Report concrete verification findings and remaining risks.",
            ),
            (
                "security",
                "Security reviewer",
                "Audit permissions, input boundaries, and secret handling without editing files.",
                "Record any unsafe trust boundary or missing guard.",
            ),
            (
                "arch",
                "Architecture reviewer",
                "Check contracts, boundaries, and maintainability without editing files.",
                "Highlight coupling risks and simplification opportunities.",
            ),
            (
                "perf",
                "Performance reviewer",
                "Check hot paths, resource limits, and startup costs without editing files.",
                "Report concrete latency or memory bottlenecks.",
            ),
        ];
        let mut extra_idx = 0usize;
        let mut num = 1usize;
        while workers.len() < target_len {
            if let Some(&(id, role, desc, chk)) = extras.get(extra_idx) {
                extra_idx += 1;
                if !workers.iter().any(|w| w.id == id || w.name.eq_ignore_ascii_case(role)) {
                    workers.push(task(id, role, &base_folder, desc, chk, true));
                }
            } else {
                let id = format!("specialist-{num}");
                let name = format!("Specialist reviewer {num}");
                num += 1;
                if !workers.iter().any(|w| w.id == id) {
                    workers.push(Worker {
                        id,
                        name,
                        role: "Independent reviewer".into(),
                        folder: base_folder.clone(),
                        task: "Review the assigned scope independently without editing files."
                            .into(),
                        check: "Summarize concrete findings and verification evidence.".into(),
                        read_only: true,
                        ..Default::default()
                    });
                }
            }
        }
    }
}

fn assign(
    p: &HiveRunParams,
    binding: &Binding,
    worker: Worker,
    models: &[Choice],
    worktree: String,
    preferred_provider_order: Option<&[String]>,
) -> Assignment {
    let pinned = worker.pin.is_some();
    let selection = if pinned { "pinned" } else { "automatic" };
    let mut last_error =
        "No allowed model is eligible. Check model availability, permissions and capacity."
            .to_string();
    if pinned {
        last_error =
            "The pinned model is outside the allowed catalog. Edit the pin or the allowed list."
                .into();
    }
    let ordered: Vec<&Choice> = if !pinned
        && let Some(order) = preferred_provider_order
        && !order.is_empty()
    {
        let mut sorted: Vec<&Choice> = models.iter().collect();
        sorted.sort_by_key(|c| {
            order
                .iter()
                .position(|prov| prov == &c.target.provider)
                .unwrap_or(order.len())
        });
        sorted
    } else {
        models.iter().collect()
    };
    let mut chosen = None;
    for choice in ordered {
        if worker.pin.as_ref().is_some_and(|t| t != &choice.target) {
            continue;
        }
        if !choice.eligible {
            last_error = choice.reason.clone();
            continue;
        }
        let budget = adapters::model_budget_for(&choice.target.provider, &choice.target.model);
        let requested = (p.goal.len() + worker.task.len() + worker.check.len()) as i64 + 2048;
        if budget.tokens < requested {
            last_error = "This model has insufficient context for the assignment.".into();
            continue;
        }
        match grant(
            &p.db,
            &p.settings,
            &p.project_id,
            binding,
            &worker,
            &choice.target,
        ) {
            Err(reason) => last_error = reason,
            Ok(access) => {
                chosen = Some((choice, access));
                break;
            }
        }
    }
    let mut a = Assignment {
        worker,
        selected: None,
        reason: String::new(),
        blockers: vec![],
        tools: vec![],
        cost: "No call scheduled".into(),
        worktree,
        pinned,
        selection,
        grants: String::new(),
        endpoint: None,
    };
    if let Some((choice, access)) = chosen {
        a.selected = Some(choice.target.clone());
        a.endpoint = choice.endpoint.clone();
        a.tools = tools(&access);
        a.grants = access_digest(&access);
        a.cost = choice.cost.clone();
        a.reason = format!(
            "{} {} owns {} for {}. {}",
            if pinned {
                "Pinned model."
            } else {
                "First eligible model."
            },
            a.worker.name,
            a.worker.folder,
            if a.worker.read_only {
                "read-only analysis"
            } else {
                "changes and checks"
            },
            choice.reason
        );
    } else {
        a.reason = last_error.clone();
        a.blockers.push(last_error);
    }
    a
}

fn select_reviewer(
    request: &Request,
    models: &[Choice],
    workers: &[Assignment],
) -> (Option<Target>, String) {
    if !request.independent_review {
        return (None, "Independent review is off.".into());
    }
    let eligible = models.iter().find(|m| {
        m.eligible
            && (adapters::can_request_plan(&m.target.provider) || m.target.provider == "local")
            && request.reviewer.as_ref().is_none_or(|pin| pin == &m.target)
            && !workers.iter().any(|w| {
                w.selected
                    .as_ref()
                    .is_some_and(|target| same_model(target, &m.target))
            })
    });
    match eligible{
        Some(m)=>(Some(m.target.clone()),"Different eligible model. A fresh read-only review requires separate confirmation on the combined candidate.".into()),
        None=>(None,"Independent review needs a different eligible read-only model. Change the model list or reviewer pin.".into())
    }
}

fn same_model(a: &Target, b: &Target) -> bool {
    adapters::strip_provider_prefix(&a.model)
        .eq_ignore_ascii_case(adapters::strip_provider_prefix(&b.model))
}

struct Pending {
    token: String,
    expires: i64,
    plan: Option<Preview>,
}

/// Authorization is held only in the local engine. A stale token cannot be
/// reconstructed from a browser cache, copied from a previous run or replayed.
#[derive(Default)]
pub struct Manager {
    approvals: Mutex<HashMap<String, Pending>>,
    active: Mutex<HashMap<String, Weak<Dispatch>>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Start {
    pub project_id: String,
    pub thread_id: String,
    pub approval_id: String,
    pub confirmed: bool,
}

impl Manager {
    pub async fn preview(&self, p: &HiveRunParams, mut req: Request) -> OrchResult<Value> {
        let invalid = |message: &str| OrchError::Invalid(message.into());
        if req.goal.trim().is_empty() || req.goal.len() > 16_000 {
            return Err(invalid("Give the team a goal of up to 16,000 bytes."));
        }
        let clean_guidance = req
            .guidance
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        if clean_guidance.as_ref().is_some_and(|g| g.len() > 4_000) {
            return Err(invalid(
                "Keep conversational refinement guidance under 4,000 bytes.",
            ));
        }
        if let Some(size) = req.team_size
            && !(1..=crate::settings::MAX_HEAVY_TASKS).contains(&size)
        {
            return Err(invalid("Choose a team size between 1 and 64 workers."));
        }
        let hints = parse_guidance_hints(clean_guidance.as_deref());
        if req.project_id != p.project_id || req.thread_id != p.thread_id {
            return Err(conflict(CHANGED));
        }
        let token = uuid::Uuid::new_v4().to_string();
        {
            let mut pending = self.approvals.lock().unwrap_or_else(|e| e.into_inner());
            pending.retain(|_, p| p.expires > now_ms());
            pending.insert(
                req.thread_id.clone(),
                Pending {
                    token: token.clone(),
                    expires: now_ms() + TTL_MS,
                    plan: None,
                },
            );
        }
        let binding = binding(&p.db, &p.settings, &req.project_id, &req.thread_id)?;
        let settings = p
            .settings
            .resolve(Some(&req.project_id), Some(&binding.root));
        if req.workers.is_empty() {
            let propose_prompt = match &clean_guidance {
                Some(g) => format!("{}\n{g}", req.goal),
                None => req.goal.clone(),
            };
            req.workers = propose(
                &propose_prompt,
                &binding.source,
                binding.shield == "Plan" || req.local_only,
            );
            refine_proposed_workers(&mut req.workers, req.team_size, &hints);
        }
        validate_workers(&mut req.workers, &binding, &settings).map_err(OrchError::Invalid)?;
        let count = req.workers.len() as u32 + u32::from(req.independent_review);
        let max_calls = req.max_calls;
        let mut max_minutes = req.max_minutes;
        let ram_cap = binding.ram_cap;
        let requested = req.max_parallel.unwrap_or(ram_cap.min(2));
        if !(1..=crate::settings::MAX_HEAVY_TASKS).contains(&requested)
            || max_calls == Some(0)
            || max_minutes == Some(0)
        {
            return Err(invalid(
                "Choose 1–64 parallel workers. Optional limits must be positive whole numbers.",
            ));
        }
        let max_parallel = requested.min(ram_cap);
        let mut blockers = vec![];
        if let Some(max_calls) = max_calls.filter(|&limit| count > limit) {
            blockers.push(format!(
                "This plan requires {count} calls, above the approved limit of {max_calls}."
            ));
        }
        let leases = orchestrator::list_leases(&p.db, &req.project_id)?;
        if leases.iter().any(|l| {
            req.workers
                .iter()
                .any(|w| paths_overlap(&l.path_prefix, &w.folder))
        }) {
            blockers.push(
                "Another worker already holds a requested folder. Wait or narrow the assignment."
                    .into(),
            );
        }
        let catalog = catalog(
            req.local_only
                || req
                    .candidates
                    .as_ref()
                    .is_none_or(|v| v.iter().any(|t| t.provider == "local")),
            !req.local_only,
        )
        .await;
        let mut models = choices(&p.db, &req, &catalog)?;
        if settings
            .provenance
            .get("model")
            .is_some_and(|v| matches!(v.as_str(), "managed" | "cli"))
        {
            for m in &mut models {
                if settings.effective["model"] != m.target.model {
                    m.eligible = false;
                    m.reason = "The managed model selection does not allow this target.".into();
                }
            }
        }
        let suffix = uuid::Uuid::new_v4().simple().to_string()[..12].to_string();
        let mut provider_counts: HashMap<String, usize> = HashMap::new();
        let distinct_eligible_providers: Vec<String> = {
            let mut seen = Vec::new();
            for m in &models {
                if m.eligible && !seen.contains(&m.target.provider) {
                    seen.push(m.target.provider.clone());
                }
            }
            seen
        };
        let mut workers = Vec::with_capacity(req.workers.len());
        for (index, w) in req.workers.iter().cloned().enumerate() {
            let preferred_order = if hints.balance_providers
                && w.pin.is_none()
                && distinct_eligible_providers.len() > 1
            {
                let mut order = distinct_eligible_providers.clone();
                order.sort_by_key(|prov| provider_counts.get(prov).copied().unwrap_or(0));
                Some(order)
            } else {
                None
            };
            let assigned = assign(
                p,
                &binding,
                w,
                &models,
                format!("vc-{suffix}-{index}"),
                preferred_order.as_deref(),
            );
            if let Some(sel) = &assigned.selected {
                *provider_counts.entry(sel.provider.clone()).or_insert(0) += 1;
            }
            workers.push(assigned);
        }
        for w in &workers {
            for b in &w.blockers {
                blockers.push(format!("{} — {b}", w.worker.name));
            }
        }
        let (reviewer, review_reason) = select_reviewer(&req, &models, &workers);
        if req.independent_review && reviewer.is_none() {
            blockers.push(review_reason.clone());
        }
        let mut goal_lead = None;
        let mut goal_checks = Vec::new();
        let mut goal_proof = String::new();
        if let Some(id) = &req.goal_id {
            let (hours,proof,lead)=p.db.with(|c| Ok(c.query_row(
                "SELECT g.hours,g.proof,g.model,g.provider FROM work_goals g JOIN threads t ON t.id=g.thread_id
                 WHERE g.id=?1 AND g.project_id=?2 AND g.thread_id=?3 AND g.wt=?4 AND g.objective=?5 AND g.run_id IS NULL
                 AND g.expires>?6 AND g.gear='VectoHive' AND t.mode=g.gear AND g.shield=t.shield_mode
                 AND g.effort=t.effort AND g.provider=t.provider AND g.model=t.model",
                params![id,p.project_id,p.thread_id,binding.worktree,req.goal.trim(),now_ms()],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,String>(1)?,Target{model:r.get(2)?,provider:r.get(3)?}))).optional()?))?.ok_or_else(||conflict("The goal changed or expired. Send it again in the same chat."))?;
            if !proof.is_empty() {
                if hours > 0 && max_minutes.is_none() {
                    max_minutes = Some((hours * 60) as u32);
                }
                if (hours > 0 && max_minutes.map(i64::from) != Some(hours * 60))
                    || req.local_only
                    || !matches!(binding.shield.as_str(), "Balanced" | "Full Auto")
                    || !workers.iter().any(|w| !w.worker.read_only)
                {
                    return Err(invalid(
                        "Keep this goal’s time limit and approve an editable team with its selected lead.",
                    ));
                }
                if !models.iter().any(|m| m.target == lead && m.eligible) {
                    blockers
                        .push("The chat’s lead model is unavailable for the combined copy.".into());
                }
                if max_calls.is_some_and(|limit| count + 3 > limit) {
                    blockers.push("Reserve at least three calls after the team for a plan, changes and review.".into());
                }
                let (checks, stamp) =
                    crate::verification::goal_checks(&binding.source).map_err(conflict)?;
                if stamp != proof {
                    return Err(conflict(CHANGED));
                }
                goal_proof = proof;
                goal_checks = checks;
                goal_lead = Some(lead);
            }
        } else if let Some(lead) = req.goal_lead.clone() {
            if !valid_target(&lead) {
                return Err(invalid("Choose a supported Coordinator model."));
            }
            let lead_check = if let Some(choice) = models.iter().find(|m| m.target == lead) {
                if choice.eligible {
                    Ok(())
                } else {
                    Err(choice.reason.clone())
                }
            } else {
                resolve_target(&catalog, &lead, req.local_only).and_then(|_| {
                    p.db.with(|c| Ok(routing::fleet_capacity(c, &lead, None)))
                        .map_err(|_| CHANGED.to_string())?
                })
            };
            if let Err(reason) = lead_check {
                blockers.push(format!("Coordinator ({}) — {reason}", lead.model));
            }
            goal_lead = Some(lead);
        }
        let ready = blockers.is_empty();
        let review_version = digest(json!([
            binding.key,
            req.goal_id,
            goal_lead,
            goal_proof,
            clean_guidance,
            req.team_size,
            binding.policy,
            binding.fingerprint,
            workers
                .iter()
                .map(|a| (&a.worker.id, &a.grants, &a.endpoint))
                .collect::<Vec<_>>(),
            reviewer
                .as_ref()
                .and_then(|t| models.iter().find(|m| m.target == *t))
                .and_then(|m| m.endpoint.as_ref())
        ]));
        let preview = Preview {
            goal_id: req.goal_id,
            goal_lead,
            team_size: req.team_size,
            guidance: clean_guidance,
            goal_checks,
            goal_proof,
            review_version,
            goal: req.goal.trim().into(),
            project_id: req.project_id,
            thread_id: req.thread_id.clone(),
            worktree: binding.worktree.clone(),
            branch: binding.branch.clone(),
            base_commit: binding.head.clone(),
            approval_id: ready.then(|| token.clone()),
            expires_at_ms: ready.then(|| now_ms() + TTL_MS),
            ready,
            blockers,
            max_parallel,
            max_calls,
            max_minutes,
            ram_cap,
            local_only: req.local_only,
            independent_review: req.independent_review,
            stop_on_blocker: req.stop_on_blocker,
            shield_mode: binding.shield.clone(),
            effort: binding.effort.clone(),
            models,
            workers,
            reviewer,
            review_reason,
            integration_worktree: format!("vc-{suffix}-combined"),
            run_id: format!("run_fleet_{suffix}"),
            binding,
        };
        let output = json!(preview);
        let mut approvals = self.approvals.lock().unwrap_or_else(|e| e.into_inner());
        let claim = approvals
            .get_mut(&req.thread_id)
            .filter(|entry| entry.token == token)
            .ok_or_else(|| conflict(CHANGED))?;
        if let Some(expires) = preview.expires_at_ms {
            claim.expires = expires;
            claim.plan = Some(preview);
        }
        Ok(output)
    }
    pub async fn start(&self, mut p: HiveRunParams, req: Start) -> OrchResult<Value> {
        if !req.confirmed {
            return Err(conflict(
                "Review and confirm these assignments before starting.",
            ));
        }
        let plan = self
            .approvals
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get_mut(&req.thread_id)
            .filter(|entry| {
                entry.token == req.approval_id
                    && entry
                        .plan
                        .as_ref()
                        .is_some_and(|plan| plan.project_id == req.project_id)
            })
            .and_then(|entry| entry.plan.take())
            .ok_or_else(|| conflict("This approval is no longer available. Recheck the team."))?;
        if plan.project_id != req.project_id
            || plan.thread_id != req.thread_id
            || p.project_id != plan.project_id
            || p.thread_id != plan.thread_id
            || plan.expires_at_ms.is_none_or(|n| n <= now_ms())
        {
            return Err(conflict(CHANGED));
        }
        p.goal = plan.goal.clone();
        let snapshots = catalog(
            plan.workers.iter().any(|w| w.endpoint.is_some())
                || plan
                    .reviewer
                    .as_ref()
                    .is_some_and(|r| r.provider == "local"),
            !plan.local_only,
        )
        .await;
        if binding(&p.db, &p.settings, &p.project_id, &p.thread_id)? != plan.binding
            || p.project_root.as_ref() != Some(&plan.binding.root)
        {
            return Err(conflict(CHANGED));
        }
        for a in &plan.workers {
            let t = a.selected.as_ref().ok_or_else(|| conflict(CHANGED))?;
            if resolve_target(&snapshots, t, plan.local_only).map_err(conflict)? != a.endpoint
                || access_digest(
                    &grant(
                        &p.db,
                        &p.settings,
                        &p.project_id,
                        &plan.binding,
                        &a.worker,
                        t,
                    )
                    .map_err(conflict)?,
                ) != a.grants
            {
                return Err(conflict(CHANGED));
            }
            p.workers.push(HiveWorkerSpec {
                name: a.worker.name.clone(),
                provider: t.provider.clone(),
                folder: a.worker.folder.clone(),
            });
        }
        if let Some(target) = &plan.reviewer {
            let ep = resolve_target(&snapshots, target, plan.local_only).map_err(conflict)?;
            if plan
                .models
                .iter()
                .find(|m| &m.target == target)
                .and_then(|m| m.endpoint.as_ref())
                != ep.as_ref()
            {
                return Err(conflict(CHANGED));
            }
        }
        let mut pending = self.approvals.lock().unwrap_or_else(|e| e.into_inner());
        if pending
            .get(&req.thread_id)
            .is_none_or(|entry| entry.token != req.approval_id || entry.expires <= now_ms())
        {
            return Err(conflict(CHANGED));
        }
        pending.remove(&req.thread_id);
        drop(pending);
        let run = Arc::new(Dispatch::new(plan, p.db.clone(), p.settings.clone()));
        {
            let mut active = self.active.lock().unwrap_or_else(|e| e.into_inner());
            active.retain(|_, v| v.strong_count() > 0);
            active.insert(run.id().to_owned(), Arc::downgrade(&run));
        }
        orchestrator::start_team(p, Some(run))
    }
    pub fn stop(&self, run: &str, id: &str, project: &str, thread: &str) -> OrchResult<()> {
        let active = self
            .active
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(run)
            .and_then(Weak::upgrade)
            .ok_or_else(|| conflict("This team is no longer running in the current engine."))?;
        active.stop(id, project, thread)
    }
}
pub use runtime::detail;

pub use runtime::{check_review, reserve_review};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapters::{LocalEndpointInfo, ProviderStatus};

    fn model(provider: &str, model: &str) -> Target {
        Target {
            provider: provider.into(),
            model: model.into(),
        }
    }
    fn endpoint(url: &str) -> LocalEndpointInfo {
        LocalEndpointInfo {
            name: "Fixture".into(),
            url: url.into(),
            reachable: true,
            models: vec!["fixture:3b".into()],
            model_items: vec![],
            billing_kind: Some("local".into()),
            ram_recommendation: String::new(),
        }
    }

    #[test]
    fn exact_local_model_needs_one_allowed_runtime() {
        let mut observed = ProvidersSnapshot {
            providers: vec![],
            local_endpoints: vec![endpoint("http://127.0.0.1:1234")],
        };
        let target = model("local", "fixture:3b");
        let selected = resolve_target(&observed, &target, true).unwrap();
        assert_eq!(selected.as_deref(), Some("http://127.0.0.1:1234"));
        assert_eq!(
            resolve_target(&observed, &model("local", "ollama:fixture:3b"), true).unwrap(),
            selected
        );
        assert!(resolve_target(&observed, &model("local", "fixture:3b-custom"), true).is_err());
        observed
            .local_endpoints
            .push(endpoint("http://127.0.0.1:8000"));
        assert!(resolve_target(&observed, &target, true).is_err());
        observed.local_endpoints[0].reachable = false;
        assert_ne!(resolve_target(&observed, &target, true).unwrap(), selected);
        observed.local_endpoints[1].url = "https://fixture.invalid".into();
        assert!(resolve_target(&observed, &target, true).is_err());
    }

    #[test]
    fn cli_pin_and_reviewer_identity_survive_catalog_rechecks() {
        let target = model("codex", "codex:gpt-fixture");
        let mut observed = ProvidersSnapshot {
            local_endpoints: vec![],
            providers: vec![ProviderStatus {
                id: "codex".into(),
                name: "Fixture".into(),
                kind: "cli_subscription".into(),
                installed: true,
                authenticated: true,
                models: vec![target.model.clone()],
                model_items: vec![],
                billing_kind: Some("subscription".into()),
                upstream_vendor: Some("openai".into()),
            }],
        };
        assert_eq!(resolve_target(&observed, &target, false).unwrap(), None);
        assert!(resolve_target(&observed, &target, true).is_err());
        assert!(same_model(&target, &model("local", "gpt-fixture")));
        assert!(!same_model(&target, &model("codex", "gpt-other")));
        assert!(!valid_target(&model("codex", "claude:something")));
        assert!(!valid_target(&model("codex", "codex:local:gpt-fixture")));
        assert!(!valid_target(&model("codex", "codex:--config")));
        observed.providers[0].models = vec!["codex:gpt-next".into()];
        assert!(resolve_target(&observed, &target, false).is_err());
    }

    #[test]
    fn permissions_cover_roots_descendants_and_file_patterns() {
        let rules = vec![
            "Read(**/.env.*)".into(),
            "Write(private/**)".into(),
            "Edit(**/locked.rs)".into(),
            "Bash(cargo *)".into(),
        ];
        let write = denied_paths(&rules, false).unwrap();
        let read = denied_paths(&rules, true).unwrap();
        for path in ["private", "PRIVATE/src/file", "locked.rs", "src/locked.rs"] {
            assert!(write.is_match(path));
            assert!(!read.is_match(path));
        }
        assert!(read.is_match("src/.env.development"));
        assert!(!write.is_match("src/unlocked.rs"));
        assert!(!read.is_match("source.rs"));
    }

    #[test]
    fn shared_source_tree_has_one_edit_owner() {
        let root = std::env::temp_dir().join(format!("vc-fleet-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        std::fs::create_dir(root.join("src")).unwrap();
        let jobs = propose("Fix the API and phone layout", &root, false);
        assert_eq!(jobs.iter().filter(|w| !w.read_only).count(), 1);
        assert_eq!(jobs[0].folder, "src");
        assert!(jobs[0].check.contains("keyboard"));
        std::fs::create_dir(root.join("ui")).unwrap();
        let jobs = propose("Fix the API and phone layout", &root, false);
        assert_eq!(jobs[0].folder, "src");
        assert_eq!(jobs[1].folder, "ui");
        std::fs::remove_dir(root.join("ui")).unwrap();
        std::fs::remove_dir(root.join("src")).unwrap();
        std::fs::remove_dir(root).unwrap();
    }

    #[test]
    fn automatic_roles_have_distinct_outcomes() {
        let here = Path::new("fixture-without-files");
        assert_eq!(propose("Explain a single helper", here, false).len(), 1);
        let pair = propose("Improve the layout", here, false);
        assert_eq!(pair.len(), 2);
        assert!(pair[1].read_only);
        let roles = propose(
            "Update the backend, tests, docs, UI and accessibility",
            here,
            false,
        );
        assert_eq!(roles.len(), 5);
        assert_eq!(
            roles.iter().map(|w| &w.id).collect::<HashSet<_>>().len(),
            roles.len()
        );
        assert!(
            roles
                .iter()
                .find(|w| w.id == "accessibility")
                .unwrap()
                .read_only
        );
        assert!(
            propose("Check the API and UI", here, true)
                .iter()
                .all(|w| w.read_only)
        );
    }

    #[tokio::test]
    async fn conversational_fleet_preview_preserves_coordinator_worker_pins_and_refinement() {
        let _mode = crate::adapters::override_test_adapter_mode(true);
        let dir = std::env::temp_dir().join(format!("vc-fleet-refine-{}", uuid::Uuid::new_v4()));
        let repo = dir.join("repo");
        std::fs::create_dir_all(repo.join("src")).unwrap();
        std::fs::create_dir_all(repo.join("ui")).unwrap();
        std::fs::write(repo.join("src/main.rs"), "fn main() {}\n").unwrap();
        std::fs::write(repo.join("ui/index.html"), "<h1>Demo</h1>\n").unwrap();
        run_git(&repo, &["init"]).unwrap();
        run_git(&repo, &["add", "."]).unwrap();
        run_git(
            &repo,
            &[
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@local",
                "commit",
                "-m",
                "Init",
            ],
        )
        .unwrap();

        let db = Db::open_in_dir(&dir).unwrap();
        let settings = SettingsStore::new(dir.clone(), json!({}));
        let vault = crate::vault::SecretVault::new(dir.clone(), true);
        let limiter = crate::orchestrator::HeavyBuildLimiter::new();
        let registry = crate::orchestrator::RunRegistry::new();
        let (events_tx, _) = tokio::sync::broadcast::channel(16);
        let now = now_ms();
        db.with(|c| {
            c.execute(
                "INSERT INTO projects (id, name, path, created_at, updated_at)
                 VALUES ('proj_f', 'Fleet Demo', ?1, ?2, ?2)",
                params![repo.to_string_lossy().to_string(), now],
            )?;
            c.execute(
                "INSERT INTO threads (id, project_id, title, mode, model, effort, shield_mode, worktree_path, branch, status, triage_status, provider, created_at, updated_at)
                 VALUES ('thr_f', 'proj_f', 'Fleet Chat', 'VectoHive', 'claude-sonnet-4-6', 'medium', 'Balanced', 'main', 'main', 'idle', 'Active', 'claude', ?1, ?1)",
                params![now],
            )?;
            Ok(())
        })
        .unwrap();

        let p = HiveRunParams {
            db: db.clone(),
            settings: settings.clone(),
            vault,
            limiter,
            registry,
            events_tx,
            project_id: "proj_f".into(),
            project_root: Some(repo),
            thread_id: "thr_f".into(),
            goal: "Build API and UI updates".into(),
            workers: vec![],
        };
        let manager = Manager::default();

        // 1. Conversational refinement with goalLead override, teamSize=3, and balance guidance
        let req1: Request = serde_json::from_value(json!({
            "projectId": "proj_f",
            "threadId": "thr_f",
            "goal": "Build API and UI updates",
            "goalLead": { "provider": "claude", "model": "claude-opus-4-6" },
            "teamSize": 3,
            "guidance": "Add QA reviewer and balance across providers"
        }))
        .unwrap();
        let res1 = manager.preview(&p, req1).await.unwrap();
        assert_eq!(res1["ready"], true, "blockers: {:?}", res1["blockers"]);
        assert_eq!(res1["goalLead"]["provider"], "claude");
        assert_eq!(res1["goalLead"]["model"], "claude-opus-4-6");
        assert_eq!(res1["teamSize"], 3);
        assert_eq!(
            res1["guidance"],
            "Add QA reviewer and balance across providers"
        );
        let w1 = res1["workers"].as_array().unwrap();
        assert_eq!(w1.len(), 3);
        assert!(w1.iter().any(|w| w["id"] == "qa" && w["readOnly"] == true));
        // Balancing spreads unpinned workers across both claude and codex
        let providers_used: HashSet<&str> = w1
            .iter()
            .filter_map(|w| w["selected"]["provider"].as_str())
            .collect();
        assert!(
            providers_used.len() >= 2,
            "expected balanced multi-provider spread, got {providers_used:?}"
        );

        // 2. Follow-up refinement preserving per-worker pin AND coordinator override
        let mut refined_workers: Vec<Value> = w1
            .iter()
            .map(|w| {
                json!({
                    "id": w["id"],
                    "name": w["name"],
                    "role": w["role"],
                    "folder": w["folder"],
                    "task": w["task"],
                    "check": w["check"],
                    "readOnly": w["readOnly"],
                    "pin": if w["id"] == "qa" {
                        json!({ "provider": "codex", "model": "gpt-5-codex" })
                    } else {
                        Value::Null
                    }
                })
            })
            .collect();
        // Also pin first worker to claude-opus-4-6
        refined_workers[0]["pin"] = json!({ "provider": "claude", "model": "claude-opus-4-6" });

        let req2: Request = serde_json::from_value(json!({
            "projectId": "proj_f",
            "threadId": "thr_f",
            "goal": "Build API and UI updates",
            "goalLead": { "provider": "claude", "model": "claude-opus-4-6" },
            "guidance": "Balance across providers",
            "workers": refined_workers
        }))
        .unwrap();
        let res2 = manager.preview(&p, req2).await.unwrap();
        assert_eq!(res2["ready"], true, "blockers: {:?}", res2["blockers"]);
        assert_eq!(res2["goalLead"]["model"], "claude-opus-4-6");
        let w2 = res2["workers"].as_array().unwrap();
        assert_eq!(w2[0]["pinned"], true);
        assert_eq!(w2[0]["selected"]["model"], "claude-opus-4-6");
        let qa = w2.iter().find(|w| w["id"] == "qa").unwrap();
        assert_eq!(qa["pinned"], true);
        assert_eq!(qa["selected"]["provider"], "codex");
        assert_eq!(qa["selected"]["model"], "gpt-5-codex");

        let _ = std::fs::remove_dir_all(&dir);
    }
}
