use crate::adapters::{no_window_tokio, which_bin};
use crate::db::{Db, now_ms};
use chrono::{DateTime, Utc};
use rusqlite::params;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

mod inference;
pub(crate) use inference::CallUsage;
pub use inference::{InferenceSnapshot, ProviderUsage};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanQuota {
    pub provider: String,
    pub label: String,
    pub status: String,
    pub five_hour_used_pct: Option<f64>,
    pub five_hour_remaining_pct: Option<f64>,
    pub five_hour_reset_at: Option<String>,
    pub weekly_used_pct: Option<f64>,
    pub weekly_remaining_pct: Option<f64>,
    pub weekly_reset_at: Option<String>,
    pub pacing: String,
    pub detail: String,
    #[serde(default)]
    pub pace_note: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ByokSpend {
    pub today_usd: Option<f64>,
    pub total_usd: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuotaSnapshot {
    pub plans: Vec<PlanQuota>,
    pub byok: ByokSpend,
    #[serde(default)]
    pub inference: Option<InferenceSnapshot>,
}

impl QuotaSnapshot {
    fn from_plans(db: &Db, plans: Vec<PlanQuota>) -> Self {
        // Token counts and subscription windows cannot establish a price paid.
        Self {
            plans,
            byok: ByokSpend {
                today_usd: None,
                total_usd: None,
            },
            inference: InferenceSnapshot::read(db).ok(),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct PaceProjection {
    pub used: f64,
    pub hit_ms: i64,
    pub resets_ms: i64,
}

/// Pure pace projection adapted from plan_pace.rs:
/// projects if a rising window (>= 20% used, enough look-back) will exhaust before reset.
pub fn project_pace(
    window_key: &str,
    newest: (i64, f64, i64),
    oldest: (i64, f64),
    now_ms_val: i64,
) -> Option<PaceProjection> {
    let (at, used, resets) = newest;
    let (base_at, base_used) = oldest;
    let min_span = if window_key == "five_hour" {
        10 * 60_000
    } else {
        6 * 3_600_000
    };
    let fresh_ms = 15 * 60_000;
    let margin_ms = 10 * 60_000;
    if resets <= now_ms_val
        || used < 0.2
        || used >= 1.0
        || now_ms_val - at > fresh_ms
        || at - base_at < min_span
    {
        return None;
    }
    let rate = (used - base_used) / (at - base_at) as f64;
    if !(rate.is_finite() && rate > 0.0) {
        return None;
    }
    let hit = at + ((1.0 - used) / rate) as i64;
    (hit < resets - margin_ms).then_some(PaceProjection {
        used,
        hit_ms: hit.max(now_ms_val),
        resets_ms: resets,
    })
}

fn parse_agy_group_buckets(group: &Value) -> Option<ParsedPlanUsage> {
    let buckets = group["buckets"].as_array()?;
    let mut parsed = ParsedPlanUsage::default();
    for b in buckets {
        let Some(rem) = b["remaining_fraction"].as_f64().filter(|x| x.is_finite()) else {
            continue;
        };
        let used_pct = ((1.0 - rem).clamp(0.0, 1.0) * 1000.0).round() / 10.0;
        let reset_at = b["reset_time"]
            .as_str()
            .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
            .map(|dt| dt.with_timezone(&Utc).to_rfc3339());
        match b["window"].as_str() {
            Some("5h") => {
                parsed.five_hour_used_pct = Some(used_pct);
                parsed.five_hour_reset_at = reset_at;
            }
            Some("weekly") => {
                parsed.weekly_used_pct = Some(used_pct);
                parsed.weekly_reset_at = reset_at;
            }
            _ => {}
        }
    }
    if parsed.five_hour_used_pct.is_none() && parsed.weekly_used_pct.is_none() {
        return None;
    }
    Some(parsed)
}

/// Parses `agy usage --json` Gemini Models group into normalized `{ five_hour, weekly }` fractions.
pub fn parse_agy_usage_json(v: &Value) -> Option<ParsedPlanUsage> {
    let groups = v["command"]["data"]["groups"].as_array()?;
    let gemini = groups
        .iter()
        .find(|g| {
            g["name"]
                .as_str()
                .is_some_and(|n| n.eq_ignore_ascii_case("Gemini Models"))
        })
        .or_else(|| {
            groups.iter().find(|g| {
                g["buckets"].as_array().is_some_and(|bs| {
                    bs.iter()
                        .any(|b| b["id"].as_str().is_some_and(|id| id.starts_with("gemini-")))
                })
            })
        })?;
    parse_agy_group_buckets(gemini)
}

/// Parses `agy usage --json` separate "Claude and GPT models" pool (Google AI Ultra plan).
pub fn parse_agy_claude_usage_json(v: &Value) -> Option<ParsedPlanUsage> {
    let groups = v["command"]["data"]["groups"].as_array()?;
    let claude_gpt = groups
        .iter()
        .find(|g| {
            g["name"]
                .as_str()
                .is_some_and(|n| n.to_ascii_lowercase().contains("claude"))
        })
        .or_else(|| {
            groups.iter().find(|g| {
                g["buckets"].as_array().is_some_and(|bs| {
                    bs.iter()
                        .any(|b| b["id"].as_str().is_some_and(|id| id.starts_with("3p-")))
                })
            })
        })?;
    parse_agy_group_buckets(claude_gpt)
}

/// Parses Codex `rate_limits` object (supports both snake_case from session JSONL and camelCase from live app-server).
pub fn parse_codex_rate_limits(rl: &Value) -> Option<ParsedPlanUsage> {
    if !rl.is_object() {
        return None;
    }
    if rl["limit_id"]
        .as_str()
        .or(rl["limitId"].as_str())
        .is_some_and(|id| id != "codex")
    {
        return None;
    }
    let num =
        |w: &Value, a: &str, b: &str| w[a].as_f64().or(w[b].as_f64()).filter(|x| x.is_finite());
    let mut parsed = ParsedPlanUsage::default();
    for slot in ["primary", "secondary"] {
        let w = &rl[slot];
        let Some(used) =
            num(w, "used_percent", "usedPercent").filter(|u| *u >= 0.0 && *u <= 1000.0)
        else {
            continue;
        };
        let Some(mins) = num(w, "window_minutes", "windowDurationMins").filter(|m| *m > 0.0) else {
            continue;
        };
        let reset_at = num(w, "resets_at", "resetsAt")
            .filter(|r| *r > 0.0)
            .and_then(|secs| DateTime::from_timestamp(secs as i64, 0))
            .map(|dt| dt.to_rfc3339());
        let pct = (used.clamp(0.0, 100.0) * 10.0).round() / 10.0;
        if (295.0..=305.0).contains(&mins) {
            parsed.five_hour_used_pct = Some(pct);
            parsed.five_hour_reset_at = reset_at;
        } else if (10_070.0..=10_090.0).contains(&mins) {
            parsed.weekly_used_pct = Some(pct);
            parsed.weekly_reset_at = reset_at;
        }
    }
    if parsed.five_hour_used_pct.is_none() && parsed.weekly_used_pct.is_none() {
        return None;
    }
    Some(parsed)
}

/// Parses Claude Code `rate_limit_info` (`unifiedWindows.five_hour` / `seven_day` or single-window `rateLimitType`).
pub fn parse_claude_rate_limits(info: &Value) -> Option<ParsedPlanUsage> {
    let mut parsed = ParsedPlanUsage::default();
    let parse_util = |obj: &Value| -> Option<f64> {
        if let Some(u) = obj["utilization"].as_f64().filter(|x| x.is_finite()) {
            return Some((u.clamp(0.0, 1.0) * 1000.0).round() / 10.0);
        }
        if obj["status"].as_str() == Some("rejected") {
            return Some(100.0);
        }
        None
    };
    let parse_reset = |obj: &Value| -> Option<String> {
        obj["resetsAt"]
            .as_f64()
            .or_else(|| obj["resets_at"].as_f64())
            .filter(|r| *r > 0.0)
            .and_then(|secs| DateTime::from_timestamp(secs as i64, 0))
            .map(|dt| dt.to_rfc3339())
    };

    if let Some(windows) = info.get("unifiedWindows").and_then(|v| v.as_object()) {
        if let Some(w) = windows.get("five_hour")
            && let Some(pct) = parse_util(w)
        {
            parsed.five_hour_used_pct = Some(pct);
            parsed.five_hour_reset_at = parse_reset(w);
        }
        if let Some(w) = windows.get("seven_day")
            && let Some(pct) = parse_util(w)
        {
            parsed.weekly_used_pct = Some(pct);
            parsed.weekly_reset_at = parse_reset(w);
        }
    }

    if let Some(kind) = info["rateLimitType"]
        .as_str()
        .or_else(|| info["rate_limit_type"].as_str())
        && let Some(pct) = parse_util(info)
    {
        let reset = parse_reset(info);
        match kind {
            "five_hour" => {
                parsed.five_hour_used_pct = Some(pct);
                if reset.is_some() {
                    parsed.five_hour_reset_at = reset;
                }
            }
            "seven_day" => {
                parsed.weekly_used_pct = Some(pct);
                if reset.is_some() {
                    parsed.weekly_reset_at = reset;
                }
            }
            _ => {}
        }
    }

    if parsed.five_hour_used_pct.is_none() && parsed.weekly_used_pct.is_none() {
        return None;
    }
    Some(parsed)
}

/// Merges partial rate-limit updates (e.g. a single 5h or 7d event) with recent cached windows and persists them.
pub fn merge_and_save_quota(
    db: &Db,
    provider: &str,
    label: &str,
    incoming: ParsedPlanUsage,
    detail: &str,
) -> PlanQuota {
    let prev = load_cached_quota(db, provider, 24 * 3_600_000);
    let observation = build_plan(provider, label, incoming.clone(), detail);
    let merged = ParsedPlanUsage {
        five_hour_used_pct: incoming
            .five_hour_used_pct
            .or_else(|| prev.as_ref().and_then(|p| p.five_hour_used_pct)),
        five_hour_reset_at: incoming
            .five_hour_reset_at
            .or_else(|| prev.as_ref().and_then(|p| p.five_hour_reset_at.clone())),
        weekly_used_pct: incoming
            .weekly_used_pct
            .or_else(|| prev.as_ref().and_then(|p| p.weekly_used_pct)),
        weekly_reset_at: incoming
            .weekly_reset_at
            .or_else(|| prev.as_ref().and_then(|p| p.weekly_reset_at.clone())),
    };
    let plan = build_plan(provider, label, merged, detail);
    save_quota_with_observation(db, &plan, Some((&observation, now_ms())));
    plan
}

#[derive(Debug, Clone, Default)]
pub struct ParsedPlanUsage {
    pub five_hour_used_pct: Option<f64>,
    pub five_hour_reset_at: Option<String>,
    pub weekly_used_pct: Option<f64>,
    pub weekly_reset_at: Option<String>,
}

/// Reads the newest Codex `token_count` rate limit from `~/.codex/sessions/YYYY/MM/DD/rollout-*.jsonl`.
pub fn read_codex_session_logs(sessions_dir: &Path) -> Option<ParsedPlanUsage> {
    read_codex_quota_observation(sessions_dir).map(|(usage, _)| usage)
}

fn read_codex_quota_observation(sessions_dir: &Path) -> Option<(ParsedPlanUsage, Option<i64>)> {
    if !sessions_dir.exists() {
        return None;
    }
    let mut files = Vec::new();
    collect_rollouts(sessions_dir, &mut files, 0);
    files.sort_by_key(|(modified, _)| std::cmp::Reverse(*modified));
    for (_, path) in files.into_iter().take(12) {
        if let Ok(text) = std::fs::read_to_string(&path) {
            for line in text.lines().rev() {
                if !line.contains("rate_limits") {
                    continue;
                }
                if let Ok(v) = serde_json::from_str::<Value>(line)
                    && v["payload"]["type"].as_str() == Some("token_count")
                    && let Some(parsed) = parse_codex_rate_limits(&v["payload"]["rate_limits"])
                {
                    let observed_at = v["timestamp"]
                        .as_str()
                        .and_then(|timestamp| DateTime::parse_from_rfc3339(timestamp).ok())
                        .map(|timestamp| timestamp.timestamp_millis());
                    return Some((parsed, observed_at));
                }
            }
        }
    }
    None
}

fn collect_rollouts(dir: &Path, out: &mut Vec<(std::time::SystemTime, PathBuf)>, depth: usize) {
    if depth > 4 {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in rd.flatten() {
        let p = entry.path();
        if p.is_dir() {
            collect_rollouts(&p, out, depth + 1);
        } else if p
            .file_name()
            .and_then(|s| s.to_str())
            .is_some_and(|s| s.starts_with("rollout-") && s.ends_with(".jsonl"))
            && let Ok(m) = entry.metadata().and_then(|m| m.modified())
        {
            out.push((m, p));
        }
    }
}

/// Non-blocking live quota snapshot across all 3 plans (`claude`, `antigravity`, `codex`) + BYOK.
/// In `VECTOCODE_TEST_ADAPTER=1` mode, returns deterministic readings immediately without spawning CLIs.
pub async fn fetch_quota_snapshot(db: &Db) -> QuotaSnapshot {
    if std::env::var("VECTOCODE_TEST_ADAPTER").ok().as_deref() == Some("1") {
        return QuotaSnapshot::from_plans(
            db,
            vec![
                PlanQuota {
                    provider: "claude".into(),
                    label: "Claude".into(),
                    status: "ok".into(),
                    five_hour_used_pct: Some(14.0),
                    five_hour_remaining_pct: Some(86.0),
                    five_hour_reset_at: Some(
                        (Utc::now() + chrono::Duration::hours(4)).to_rfc3339(),
                    ),
                    weekly_used_pct: Some(22.0),
                    weekly_remaining_pct: Some(78.0),
                    weekly_reset_at: Some((Utc::now() + chrono::Duration::days(4)).to_rfc3339()),
                    pacing: "on_track".into(),
                    detail: "Test adapter mode".into(),
                    pace_note: None,
                },
                PlanQuota {
                    provider: "antigravity".into(),
                    label: "Antigravity".into(),
                    status: "ok".into(),
                    five_hour_used_pct: Some(18.0),
                    five_hour_remaining_pct: Some(82.0),
                    five_hour_reset_at: Some(
                        (Utc::now() + chrono::Duration::hours(3)).to_rfc3339(),
                    ),
                    weekly_used_pct: Some(29.0),
                    weekly_remaining_pct: Some(71.0),
                    weekly_reset_at: Some((Utc::now() + chrono::Duration::days(3)).to_rfc3339()),
                    pacing: "on_track".into(),
                    detail: "Test adapter mode".into(),
                    pace_note: None,
                },
                PlanQuota {
                    provider: "codex".into(),
                    label: "Codex".into(),
                    status: "unavailable".into(),
                    five_hour_used_pct: None,
                    five_hour_remaining_pct: None,
                    five_hour_reset_at: None,
                    weekly_used_pct: None,
                    weekly_remaining_pct: None,
                    weekly_reset_at: None,
                    pacing: "unknown".into(),
                    detail: "Not signed in".into(),
                    pace_note: None,
                },
            ],
        );
    }

    let ((agy_plan, agy_claude_opt), codex_plan, claude_plan) = tokio::join!(
        poll_agy_quota(db),
        poll_codex_quota(db, false),
        read_claude_quota(db)
    );

    let mut plans = vec![claude_plan, agy_plan];
    if let Some(agy_claude) = agy_claude_opt {
        plans.push(agy_claude);
    }
    plans.push(codex_plan);

    QuotaSnapshot::from_plans(db, plans)
}

async fn poll_agy_quota(db: &Db) -> (PlanQuota, Option<PlanQuota>) {
    // Check recent cache (< 2 min) first so UI calls stay snappy
    if let Some(cached) = load_cached_quota(db, "antigravity", 120_000) {
        let cached_claude = load_cached_quota(db, "antigravity_claude", 120_000);
        return (cached, cached_claude);
    }

    let Some(mut cmd) = crate::adapters::build_tokio_cli_command("agy") else {
        return (
            unavailable_plan("antigravity", "Antigravity", "agy CLI not installed"),
            None,
        );
    };
    no_window_tokio(&mut cmd);
    strip_tokio_env(&mut cmd);
    cmd.args(["usage", "--json"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());

    match tokio::time::timeout(Duration::from_secs(4), cmd.output()).await {
        Ok(Ok(out)) if out.status.success() => {
            let raw = String::from_utf8_lossy(&out.stdout);
            if let Ok(v) = serde_json::from_str::<Value>(raw.trim())
                && let Some(parsed) = parse_agy_usage_json(&v)
            {
                let plan = build_plan(
                    "antigravity",
                    "Antigravity",
                    parsed,
                    "Gemini models (Neon, Carbon, Hydrogen)",
                );
                save_quota(db, &plan);
                let claude_plan = parse_agy_claude_usage_json(&v).map(|cp| {
                    let p = build_plan(
                        "antigravity_claude",
                        "Antigravity · Claude/GPT",
                        cp,
                        "Google AI Ultra pool: Claude Opus 5.5, Claude Sonnet 5.5",
                    );
                    save_quota(db, &p);
                    p
                });
                return (plan, claude_plan);
            }
            (
                unavailable_plan("antigravity", "Antigravity", "Unreadable agy quota output"),
                None,
            )
        }
        Ok(Ok(_)) => (
            unavailable_plan("antigravity", "Antigravity", "Not signed in"),
            None,
        ),
        Ok(Err(_)) => (
            unavailable_plan("antigravity", "Antigravity", "agy CLI not installed"),
            None,
        ),
        Err(_) => (
            load_cached_quota(db, "antigravity", 3_600_000).unwrap_or_else(|| {
                unavailable_plan("antigravity", "Antigravity", "Quota check timed out")
            }),
            load_cached_quota(db, "antigravity_claude", 3_600_000),
        ),
    }
}

/// Parses a Codex `app-server` JSON-RPC `account/rateLimits/read` response object.
pub fn parse_codex_app_server_response(v: &Value) -> Option<ParsedPlanUsage> {
    let result = v.get("result").unwrap_or(v);
    for candidate in [
        result.get("rateLimits"),
        result.get("rate_limits"),
        Some(result),
    ]
    .into_iter()
    .flatten()
    {
        if let Some(parsed) = parse_codex_rate_limits(candidate) {
            return Some(parsed);
        }
    }
    None
}

async fn probe_codex_app_server() -> Option<ParsedPlanUsage> {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

    if std::env::var("VECTOCODE_TEST_ADAPTER").ok().as_deref() == Some("1")
        || !which_bin("codex")
    {
        return None;
    }
    let mut cmd = crate::adapters::build_tokio_cli_command("codex")?;
    no_window_tokio(&mut cmd);
    strip_tokio_env(&mut cmd);
    cmd.arg("app-server")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let mut child = cmd.spawn().ok()?;
    let mut stdin = child.stdin.take()?;
    let stdout = child.stdout.take()?;

    let probe = async {
        let requests = concat!(
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"clientInfo":{"name":"vectocode","version":"0.1.0"}}}"#,
            "\n",
            r#"{"jsonrpc":"2.0","method":"initialized"}"#,
            "\n",
            r#"{"jsonrpc":"2.0","id":2,"method":"account/rateLimits/read","params":{}}"#,
            "\n"
        );
        stdin.write_all(requests.as_bytes()).await.ok()?;
        stdin.flush().await.ok()?;
        let mut lines = BufReader::new(stdout).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let Ok(v) = serde_json::from_str::<Value>(trimmed) else {
                continue;
            };
            if v.get("id").and_then(Value::as_i64) == Some(2) {
                return parse_codex_app_server_response(&v);
            }
        }
        None
    };

    let result = tokio::time::timeout(Duration::from_secs(5), probe)
        .await
        .ok()
        .flatten();
    let _ = child.kill().await;
    result
}

async fn poll_codex_quota(db: &Db, bypass_cache: bool) -> PlanQuota {
    if !bypass_cache
        && let Some(cached) = load_cached_quota(db, "codex", 120_000)
    {
        return cached;
    }
    if let Some(live) = probe_codex_app_server().await {
        let plan = build_plan("codex", "Codex", live, "From live Codex plan check");
        save_quota(db, &plan);
        return plan;
    }
    let sessions_dir = codex_sessions_dir();
    let parsed = tokio::task::spawn_blocking(move || read_codex_quota_observation(&sessions_dir))
        .await
        .ok()
        .flatten();
    match parsed {
        Some((p, observed_at)) => {
            let plan = build_plan("codex", "Codex", p, "From local Codex session log");
            save_quota_with_observation(db, &plan, observed_at.map(|timestamp| (&plan, timestamp)));
            plan
        }
        None => {
            let installed = which_bin("codex");
            unavailable_plan(
                "codex",
                "Codex",
                if installed {
                    "No recent Codex session quota reading"
                } else {
                    "Not signed in"
                },
            )
        }
    }
}

async fn read_claude_quota(db: &Db) -> PlanQuota {
    if let Some(mut cached) = load_cached_quota(db, "claude", 3_600_000) {
        attach_pace_note(db, &mut cached);
        return cached;
    }
    let installed = which_bin("claude");
    unavailable_plan(
        "claude",
        "Claude",
        if installed {
            "Updates after your first Claude chat inside VectoCode"
        } else {
            "Claude CLI not installed"
        },
    )
}

/// Refresh live usage readings across Antigravity, Codex (`app-server` with 12-rollout fallback),
/// and Claude (`probe_claude_quota_once` for subscription accounts).
pub async fn refresh_all_quotas(db: &Db) -> QuotaSnapshot {
    if std::env::var("VECTOCODE_TEST_ADAPTER").ok().as_deref() == Some("1")
        || crate::adapters::is_test_adapter_mode()
    {
        return fetch_quota_snapshot(db).await;
    }
    let _ = db.with(|c| {
        c.execute(
            "DELETE FROM quota_readings WHERE provider IN ('antigravity', 'antigravity_claude', 'codex')",
            [],
        )?;
        Ok(())
    });
    let ((agy_plan, agy_claude_opt), codex_plan, claude_live) = tokio::join!(
        poll_agy_quota(db),
        poll_codex_quota(db, true),
        probe_claude_quota_once(db, true),
    );
    let claude_plan = match claude_live {
        Some(mut live) => {
            attach_pace_note(db, &mut live);
            live
        }
        None => read_claude_quota(db).await,
    };
    let mut plans = vec![claude_plan, agy_plan];
    if let Some(agy_claude) = agy_claude_opt {
        plans.push(agy_claude);
    }
    plans.push(codex_plan);
    QuotaSnapshot::from_plans(db, plans)
}

/// Spawns one non-blocking startup warm probe for Claude and Codex whenever their cached
/// readings are missing, so usage bars populate automatically without blocking startup.
pub fn spawn_startup_quota_probe(
    db: Db,
    events_tx: tokio::sync::broadcast::Sender<Value>,
) {
    if std::env::var("VECTOCODE_TEST_ADAPTER").ok().as_deref() == Some("1")
        || crate::adapters::is_test_adapter_mode()
    {
        return;
    }
    let Ok(handle) = tokio::runtime::Handle::try_current() else {
        return;
    };
    handle.spawn(async move {
        let missing_claude = load_cached_quota(&db, "claude", 3_600_000).is_none();
        let missing_codex = load_cached_quota(&db, "codex", 120_000).is_none();
        if !missing_claude && !missing_codex {
            return;
        }
        let mut updated = false;
        let (claude_res, codex_res) = tokio::join!(
            async {
                if missing_claude {
                    probe_claude_quota_once(&db, false).await.is_some()
                } else {
                    false
                }
            },
            async {
                if missing_codex {
                    poll_codex_quota(&db, false).await.status == "ok"
                } else {
                    false
                }
            }
        );
        if claude_res || codex_res {
            updated = true;
        }
        if updated {
            let _ = events_tx.send(serde_json::json!({ "type": "quota.updated" }));
        }
    });
}

static CLAUDE_PROBE_RUNNING: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

fn record_quota_check(db: &Db, provider: &str, ok: bool, note: &str) {
    let _ = db.with(|c| {
        c.execute(
            "INSERT INTO quota_checks (provider, checked_at, ok, note) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(provider) DO UPDATE SET checked_at = ?2, ok = ?3, note = ?4",
            params![provider, now_ms(), if ok { 1i64 } else { 0i64 }, note],
        )?;
        Ok(())
    });
}

/// Runs a lightweight non-invasive `claude -p` check (no tools/hooks/session) to capture `rate_limit_event`
/// when signed in with a Claude subscription. Aborts immediately if `apiKeySource` uses an API key.
pub async fn probe_claude_quota_once(db: &Db, force: bool) -> Option<PlanQuota> {
    use std::sync::atomic::Ordering::SeqCst;
    use tokio::io::{AsyncBufReadExt, BufReader};

    if std::env::var("VECTOCODE_TEST_ADAPTER").ok().as_deref() == Some("1") {
        return None;
    }
    if !which_bin("claude") {
        return None;
    }
    if !force {
        if let Some(cached) = load_cached_quota(db, "claude", 300_000) {
            return Some(cached);
        }
        let recent_fail: Option<(i64, String)> = db
            .with(|c| {
                c.query_row(
                    "SELECT checked_at, note FROM quota_checks WHERE provider = 'claude' AND ok = 0",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .map_err(Into::into)
            })
            .ok();
        if let Some((t, note)) = recent_fail {
            let cooldown = if note.contains("API key") {
                43_200_000
            } else {
                900_000
            };
            if now_ms() - t < cooldown {
                return None;
            }
        }
    }
    if CLAUDE_PROBE_RUNNING.swap(true, SeqCst) {
        return None;
    }
    struct Guard;
    impl Drop for Guard {
        fn drop(&mut self) {
            CLAUDE_PROBE_RUNNING.store(false, SeqCst);
        }
    }
    let _guard = Guard;

    let probe_dir = db.data_dir.join("quota-probe");
    let _ = std::fs::create_dir_all(&probe_dir);
    let mut cmd = crate::adapters::build_tokio_cli_command("claude")?;
    no_window_tokio(&mut cmd);
    strip_tokio_env(&mut cmd);
    cmd.args([
        "-p",
        "--output-format",
        "stream-json",
        "--verbose",
        "--no-session-persistence",
        "--strict-mcp-config",
        "--setting-sources",
        "project,local",
        "--tools",
        "",
        "--settings",
        r#"{"disableAllHooks":true}"#,
        "--model",
        "haiku",
        "--",
        "Reply with the single word ok.",
    ])
    .current_dir(&probe_dir)
    .env("ENABLE_CLAUDEAI_MCP_SERVERS", "false")
    .stdin(Stdio::null())
    .stdout(Stdio::piped())
    .stderr(Stdio::null())
    .kill_on_drop(true);

    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            record_quota_check(db, "claude", false, &format!("spawn failed: {e}"));
            return None;
        }
    };
    let Some(stdout) = child.stdout.take() else {
        let _ = child.kill().await;
        return None;
    };

    let read_fut = async {
        let mut lines = BufReader::new(stdout).lines();
        let mut collected = ParsedPlanUsage::default();
        let mut saw_limit = false;
        while let Ok(Some(line)) = lines.next_line().await {
            let Ok(v) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            match v["type"].as_str() {
                Some("system") if v["subtype"].as_str() == Some("init") => {
                    if let Some(src) = v["apiKeySource"].as_str()
                        && !src.is_empty()
                        && src != "none"
                    {
                        return Err("Signed in with API key, not Claude plan".to_string());
                    }
                }
                Some("rate_limit_event") => {
                    if let Some(p) = parse_claude_rate_limits(&v["rate_limit_info"]) {
                        if p.five_hour_used_pct.is_some() {
                            collected.five_hour_used_pct = p.five_hour_used_pct;
                            collected.five_hour_reset_at = p.five_hour_reset_at;
                        }
                        if p.weekly_used_pct.is_some() {
                            collected.weekly_used_pct = p.weekly_used_pct;
                            collected.weekly_reset_at = p.weekly_reset_at;
                        }
                        saw_limit = true;
                    }
                }
                Some("result") if saw_limit => break,
                _ => {}
            }
        }
        if saw_limit {
            Ok(collected)
        } else {
            Err("No rate limit event emitted".into())
        }
    };

    let outcome = tokio::time::timeout(Duration::from_secs(30), read_fut).await;
    let _ = child.kill().await;
    match outcome {
        Ok(Ok(parsed)) => {
            let plan = merge_and_save_quota(
                db,
                "claude",
                "Claude",
                parsed,
                "From live Claude plan check",
            );
            record_quota_check(db, "claude", true, "live");
            Some(plan)
        }
        Ok(Err(why)) => {
            record_quota_check(db, "claude", false, &why);
            None
        }
        Err(_) => {
            record_quota_check(db, "claude", false, "Probe timed out");
            None
        }
    }
}

fn build_plan(provider: &str, label: &str, p: ParsedPlanUsage, detail: &str) -> PlanQuota {
    let five_rem = p
        .five_hour_used_pct
        .map(|u| ((100.0 - u).clamp(0.0, 100.0) * 10.0).round() / 10.0);
    let week_rem = p
        .weekly_used_pct
        .map(|u| ((100.0 - u).clamp(0.0, 100.0) * 10.0).round() / 10.0);
    let max_used = p
        .five_hour_used_pct
        .unwrap_or(0.0)
        .max(p.weekly_used_pct.unwrap_or(0.0));
    let pacing = if max_used >= 95.0 {
        "limit_reached"
    } else if max_used >= 80.0 {
        "fast"
    } else {
        "on_track"
    };
    PlanQuota {
        provider: provider.into(),
        label: label.into(),
        status: "ok".into(),
        five_hour_used_pct: p.five_hour_used_pct,
        five_hour_remaining_pct: five_rem,
        five_hour_reset_at: p.five_hour_reset_at,
        weekly_used_pct: p.weekly_used_pct,
        weekly_remaining_pct: week_rem,
        weekly_reset_at: p.weekly_reset_at,
        pacing: pacing.into(),
        detail: detail.into(),
        pace_note: None,
    }
}

fn unavailable_plan(provider: &str, label: &str, detail: &str) -> PlanQuota {
    PlanQuota {
        provider: provider.into(),
        label: label.into(),
        status: "unavailable".into(),
        five_hour_used_pct: None,
        five_hour_remaining_pct: None,
        five_hour_reset_at: None,
        weekly_used_pct: None,
        weekly_remaining_pct: None,
        weekly_reset_at: None,
        pacing: "unknown".into(),
        detail: detail.into(),
        pace_note: None,
    }
}

fn attach_pace_note(db: &Db, plan: &mut PlanQuota) {
    plan.pace_note = None;
    if plan.status != "ok" {
        return;
    }
    let now = now_ms();
    for (wkey, used_opt, reset_opt) in [
        (
            "five_hour",
            plan.five_hour_used_pct,
            plan.five_hour_reset_at.as_deref(),
        ),
        (
            "weekly",
            plan.weekly_used_pct,
            plan.weekly_reset_at.as_deref(),
        ),
    ] {
        let Some(used_pct) = used_opt else { continue };
        let Some(reset_ms) = reset_millis(reset_opt) else {
            continue;
        };
        let observed: Option<(i64, i64, f64)> = db
            .with(|c| {
                c.query_row(
                    "WITH window_samples AS (
                         SELECT id, read_at, used_pct FROM quota_pace_history
                         WHERE provider = ?1 AND window_key = ?2 AND resets_at_ms = ?3
                     ), latest AS (SELECT * FROM window_samples ORDER BY read_at DESC, id DESC LIMIT 1),
                     earliest AS (SELECT * FROM window_samples ORDER BY read_at, id LIMIT 1)
                     SELECT latest.read_at, earliest.read_at, earliest.used_pct
                     FROM latest CROSS JOIN earliest WHERE latest.used_pct = ?4",
                    params![plan.provider, wkey, reset_ms, used_pct],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .map_err(Into::into)
            })
            .ok();
        if let Some((sample_at, base_at, base_pct)) = observed
            && let Some(proj) = project_pace(
                wkey,
                (sample_at, used_pct / 100.0, reset_ms),
                (base_at, base_pct / 100.0),
                now,
            )
        {
            let mins = ((proj.hit_ms - now) / 60_000).max(1);
            let win_label = if wkey == "five_hour" {
                "5h window"
            } else {
                "weekly window"
            };
            plan.pace_note = Some(format!(
                "At this pace, {win_label} hits 100% in ~{mins}m (before reset)"
            ));
            break;
        }
    }
}

pub fn save_quota(db: &Db, plan: &PlanQuota) {
    save_quota_with_observation(db, plan, Some((plan, now_ms())));
}

fn reset_millis(value: Option<&str>) -> Option<i64> {
    value
        .and_then(|timestamp| DateTime::parse_from_rfc3339(timestamp).ok())
        .map(|timestamp| timestamp.timestamp_millis())
}

fn save_quota_with_observation(db: &Db, plan: &PlanQuota, observation: Option<(&PlanQuota, i64)>) {
    let now = now_ms();
    let five_reset_ms = reset_millis(plan.five_hour_reset_at.as_deref());
    let week_reset_ms = reset_millis(plan.weekly_reset_at.as_deref());
    let mut plan_to_store = plan.clone();
    let cutoff_9d = now - 9 * 86_400_000;
    if let Some((observation, observed_at)) = observation
        && observation.status == "ok"
        && (cutoff_9d..=now).contains(&observed_at)
    {
        let _ = db.with(|c| {
            let tx = c.unchecked_transaction()?;
            tx.execute(
                "DELETE FROM quota_pace_history WHERE read_at < ?1",
                params![cutoff_9d],
            )?;
            for (window, used, reset) in [
                ("five_hour", observation.five_hour_used_pct, &observation.five_hour_reset_at),
                ("weekly", observation.weekly_used_pct, &observation.weekly_reset_at),
            ] {
                if let (Some(used), Some(reset)) = (used, reset_millis(reset.as_deref())) {
                    tx.execute(
                        "INSERT INTO quota_pace_history (provider, window_key, used_pct, resets_at_ms, read_at)
                         SELECT ?1, ?2, ?3, ?4, ?5 WHERE NOT EXISTS (
                             SELECT 1 FROM quota_pace_history WHERE provider = ?1 AND window_key = ?2
                             AND read_at = ?5 AND used_pct = ?3 AND resets_at_ms = ?4
                         )",
                        params![observation.provider, window, used, reset, observed_at],
                    )?;
                }
            }
            tx.commit()?;
            Ok(())
        });
    }
    if plan_to_store.status == "ok" {
        attach_pace_note(db, &mut plan_to_store);
    }
    let raw = serde_json::to_string(&plan_to_store).unwrap_or_else(|_| "{}".into());
    let _ = db.with(|c| {
        c.execute(
            "INSERT INTO quota_readings (provider, billing, status, plan_type, five_hour_used, five_hour_resets_at, weekly_used, weekly_resets_at, raw_json, note, read_at)
             VALUES (?1, 'subscription', ?2, '', ?3, ?4, ?5, ?6, ?7, ?8, ?9)
             ON CONFLICT(provider) DO UPDATE SET status=?2, five_hour_used=?3, five_hour_resets_at=?4, weekly_used=?5, weekly_resets_at=?6, raw_json=?7, note=?8, read_at=?9",
            params![
                plan_to_store.provider,
                plan_to_store.status,
                plan_to_store.five_hour_used_pct,
                five_reset_ms,
                plan_to_store.weekly_used_pct,
                week_reset_ms,
                raw,
                plan_to_store.detail,
                now
            ],
        )?;
        Ok(())
    });
}

fn load_cached_quota(db: &Db, provider: &str, max_age_ms: i64) -> Option<PlanQuota> {
    let cutoff = now_ms() - max_age_ms;
    db.with(|c| {
        let raw: Option<String> = c
            .query_row(
                "SELECT raw_json FROM quota_readings WHERE provider = ?1 AND read_at >= ?2 AND status = 'ok'",
                params![provider, cutoff],
                |r| r.get(0),
            )
            .ok();
        Ok(raw.and_then(|s| serde_json::from_str::<PlanQuota>(&s).ok()))
    })
    .ok()
    .flatten()
}

fn codex_sessions_dir() -> PathBuf {
    let base = std::env::var("CODEX_HOME")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| crate::db::home_dir().join(".codex"));
    base.join("sessions")
}

fn strip_tokio_env(cmd: &mut tokio::process::Command) {
    for k in crate::adapters::STRIPPED_ENV {
        cmd.env_remove(k);
    }
}

pub fn format_quota_summary(snapshot: &QuotaSnapshot) -> String {
    let mut lines = Vec::new();
    for p in &snapshot.plans {
        if p.status == "ok" {
            let h5 = p
                .five_hour_used_pct
                .map(|v| format!("{v:.0}%"))
                .unwrap_or_else(|| "n/a".into());
            let wk = p
                .weekly_used_pct
                .map(|v| format!("{v:.0}%"))
                .unwrap_or_else(|| "n/a".into());
            lines.push(format!(
                "{}: 5h {h5} used | weekly {wk} used ({})",
                p.label, p.pacing
            ));
        } else {
            lines.push(format!("{}: {}", p.label, p.detail));
        }
    }
    match &snapshot.inference {
        None => lines.push("Provider token counts unavailable.".into()),
        Some(counts) if counts.last_day.is_empty() => {
            lines.push("No VectoCode runs recorded in the last 24 hours.".into());
        }
        Some(counts) => {
            lines.push("VectoCode inference · all projects · last 24 hours".into());
            lines.extend(counts.last_day.iter().map(ProviderUsage::summary));
        }
    }
    lines.push("API key spend is unknown. Check the provider’s billing page.".into());
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[tokio::test]
    async fn claude_missing_and_expired_readings_do_not_start_work_or_hide_local_usage() {
        let db = Db::open_in_memory(Path::new(".")).unwrap();
        assert_eq!(read_claude_quota(&db).await.status, "unavailable");
        let usage = ParsedPlanUsage {
            weekly_used_pct: Some(21.0),
            ..Default::default()
        };
        merge_and_save_quota(&db, "claude", "Claude", usage, "fixture");
        assert_eq!(read_claude_quota(&db).await.weekly_used_pct, Some(21.0));
        db.with(|c| {
            c.execute("UPDATE quota_readings SET read_at=1", [])?;
            c.execute(
                "INSERT INTO runs (id,thread_id,provider,status,tokens_estimate,started_at)
                       VALUES ('sample','thread','claude','completed',35,?1)",
                [now_ms()],
            )?;
            Ok(())
        })
        .unwrap();
        let expired = read_claude_quota(&db).await;
        assert_eq!(expired.status, "unavailable");
        assert!(expired.weekly_used_pct.is_none());
        let snap = QuotaSnapshot::from_plans(&db, vec![expired]);
        assert_eq!(
            snap.inference.unwrap().last_day[0].estimated_tokens,
            Some(35)
        );
        db.with(|c| {
            assert_eq!(
                c.query_row("SELECT count(*) FROM quota_checks", [], |row| row
                    .get::<_, i64>(0))?,
                0
            );
            assert_eq!(
                c.query_row("SELECT count(*) FROM runs", [], |row| row.get::<_, i64>(0))?,
                1
            );
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn parses_agy_codex_and_claude_quota_payloads() {
        let agy_sample = json!({
            "status": "SUCCESS",
            "command": {
                "name": "usage",
                "data": {
                    "groups": [
                        {
                            "name": "Gemini Models",
                            "buckets": [
                                { "id": "gemini-weekly", "window": "weekly", "remaining_fraction": 0.72, "reset_time": "2026-12-15T00:00:00Z" },
                                { "id": "gemini-5h", "window": "5h", "remaining_fraction": 0.85, "reset_time": "2026-12-10T18:00:00Z" }
                            ]
                        },
                        {
                            "name": "Claude and GPT models",
                            "buckets": [
                                { "id": "3p-weekly", "window": "weekly", "remaining_fraction": 0.70, "reset_time": "2026-12-17T00:00:00Z" },
                                { "id": "3p-5h", "window": "5h", "remaining_fraction": 1.0 }
                            ]
                        }
                    ]
                }
            }
        });
        let agy = parse_agy_usage_json(&agy_sample).unwrap();
        assert_eq!(agy.five_hour_used_pct, Some(15.0));
        assert_eq!(agy.weekly_used_pct, Some(28.0));
        let agy_claude = parse_agy_claude_usage_json(&agy_sample).unwrap();
        assert_eq!(agy_claude.five_hour_used_pct, Some(0.0));
        assert_eq!(agy_claude.weekly_used_pct, Some(30.0));

        let codex_sample = json!({
            "planType": "pro",
            "primary": { "usedPercent": 41.0, "windowDurationMins": 300, "resetsAt": 1795500000 },
            "secondary": { "usedPercent": 12.5, "windowDurationMins": 10080, "resetsAt": 1795900000 }
        });
        let codex = parse_codex_rate_limits(&codex_sample).unwrap();
        assert_eq!(codex.five_hour_used_pct, Some(41.0));
        assert_eq!(codex.weekly_used_pct, Some(12.5));

        let codex_rpc = json!({
            "jsonrpc": "2.0",
            "id": 2,
            "result": {
                "rateLimits": {
                    "limitId": "codex",
                    "primary": { "usedPercent": 27.5, "windowDurationMins": 300, "resetsAt": 1795500000 },
                    "secondary": { "usedPercent": 9.0, "windowDurationMins": 10080, "resetsAt": 1795900000 }
                }
            }
        });
        let codex_live = parse_codex_app_server_response(&codex_rpc).unwrap();
        assert_eq!(codex_live.five_hour_used_pct, Some(27.5));
        assert_eq!(codex_live.weekly_used_pct, Some(9.0));

        let claude_sample = json!({
            "unifiedWindows": {
                "five_hour": { "utilization": 0.33, "resetsAt": 1794910200 },
                "seven_day": { "utilization": 0.70, "resetsAt": 1794985200 }
            }
        });
        let claude = parse_claude_rate_limits(&claude_sample).unwrap();
        assert_eq!(claude.five_hour_used_pct, Some(33.0));
        assert_eq!(claude.weekly_used_pct, Some(70.0));

        // Single-window rateLimitType + partial merge across 5h and 7d events
        let single_5h = json!({
            "status": "allowed_warning",
            "rateLimitType": "five_hour",
            "utilization": 0.42,
            "resetsAt": 1794910200
        });
        let single_7d = json!({
            "status": "allowed",
            "rateLimitType": "seven_day",
            "utilization": 0.19,
            "resetsAt": 1794985200
        });
        let p5 = parse_claude_rate_limits(&single_5h).unwrap();
        let p7 = parse_claude_rate_limits(&single_7d).unwrap();
        assert_eq!(p5.five_hour_used_pct, Some(42.0));
        assert_eq!(p5.weekly_used_pct, None);
        assert_eq!(p7.weekly_used_pct, Some(19.0));

        let dir = std::env::temp_dir().join(format!("vc-quota-test-{}", uuid::Uuid::new_v4()));
        let db = Db::open_in_dir(&dir).unwrap();
        let _ = merge_and_save_quota(&db, "claude", "Claude", p5, "From live Claude run");
        let merged = merge_and_save_quota(&db, "claude", "Claude", p7, "From live Claude run");
        assert_eq!(merged.five_hour_used_pct, Some(42.0));
        assert_eq!(merged.weekly_used_pct, Some(19.0));
        db.with(|connection| {
            let observed: i64 = connection.query_row(
                "SELECT COUNT(*) FROM quota_pace_history WHERE provider = 'claude'",
                [],
                |row| row.get(0),
            )?;
            assert_eq!(observed, 2, "cached windows cannot become fresh samples");
            Ok(())
        })
        .unwrap();
        drop(db);
        let _ = std::fs::remove_dir_all(&dir);

        // Pace projection check
        let h = 3_600_000i64;
        let now = 100 * h;
        let p = project_pace(
            "five_hour",
            (now, 0.6, now + 3 * h),
            (now - h / 2, 0.3),
            now,
        )
        .unwrap();
        assert_eq!(p.hit_ms - now, 40 * 60_000);
    }

    #[test]
    fn replaying_a_codex_log_keeps_the_original_observation_time() {
        let dir = std::env::temp_dir().join(format!("vc-quota-replay-{}", uuid::Uuid::new_v4()));
        let db = Db::open_in_dir(&dir).unwrap();
        let observed = Utc::now() - chrono::Duration::hours(1);
        let reset = observed + chrono::Duration::hours(3);
        std::fs::write(
            dir.join("rollout-example.jsonl"),
            json!({
                "timestamp": observed.to_rfc3339(),
                "payload": {
                    "type": "token_count",
                    "rate_limits": {
                        "primary": {"used_percent": 60, "window_minutes": 300, "resets_at": reset.timestamp()}
                    }
                }
            })
            .to_string(),
        )
        .unwrap();
        let (usage, observed_at) = read_codex_quota_observation(&dir).unwrap();
        assert_eq!(observed_at, Some(observed.timestamp_millis()));
        let plan = build_plan("codex", "Codex", usage, "From local Codex session log");
        for _ in 0..2 {
            save_quota_with_observation(&db, &plan, observed_at.map(|at| (&plan, at)));
        }
        db.with(|connection| {
            let (count, saved_at): (i64, i64) = connection.query_row(
                "SELECT COUNT(*), MAX(read_at) FROM quota_pace_history WHERE provider = 'codex'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )?;
            assert_eq!(count, 1);
            assert_eq!(saved_at, observed.timestamp_millis());
            Ok(())
        })
        .unwrap();
        assert!(
            load_cached_quota(&db, "codex", 120_000)
                .unwrap()
                .pace_note
                .is_none()
        );
        drop(db);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
