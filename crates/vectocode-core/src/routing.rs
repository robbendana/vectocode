//! Selection for an explicitly allowed, ordered set of local CLI connections.
//! No sign-in, metered fallback or inference request is performed here.
use crate::adapters::{ProvidersSnapshot, subscription_pool};
use crate::db::{Db, DbResult, now_ms};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

const MAX_AGE_MS: i64 = 15 * 60_000;
const RESERVE_PCT: f64 = 10.0;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Target {
    pub provider: String,
    pub model: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct RouteRequest {
    pub candidates: Vec<Target>,
    #[serde(default)]
    pub pinned: bool,
    pub planner: Option<Target>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Window {
    pub used_pct: f64,
    pub observed_at_ms: i64,
    pub resets_at_ms: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Assignment {
    pub target: Target,
    pub pool: String,
    pub five_hour: Window,
    pub weekly: Window,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Decision {
    pub selected: Assignment,
    pub planner: Option<Assignment>,
    pub pinned: bool,
    pub reason: String,
}

fn observation(c: &Connection, pool: &str, window: &str) -> Option<Window> {
    // Only use original observations. Refreshing the UI or merging a partial
    // update into the display cache cannot advance a window's age.
    c.query_row(
        "SELECT h.used_pct, h.read_at, h.resets_at_ms
         FROM quota_pace_history h JOIN quota_readings q ON q.provider = h.provider
         WHERE h.provider = ?1 AND h.window_key = ?2 AND q.status = 'ok' AND q.billing = 'subscription'
           AND h.id = (SELECT id FROM quota_pace_history WHERE provider = ?1 AND window_key = ?2
                       ORDER BY read_at DESC, id DESC LIMIT 1)
           AND h.used_pct = CASE ?2 WHEN 'weekly' THEN q.weekly_used ELSE q.five_hour_used END
           AND h.resets_at_ms = CASE ?2 WHEN 'weekly' THEN q.weekly_resets_at ELSE q.five_hour_resets_at END",
        params![pool, window],
        |row| Ok(Window { used_pct:row.get(0)?, observed_at_ms:row.get(1)?, resets_at_ms:row.get(2)? }),
    ).optional().ok().flatten()
}

fn available_window(c: &Connection, pool: &str, window: &str, now: i64) -> Result<Window, String> {
    let name = if window == "weekly" {
        "weekly"
    } else {
        "five-hour"
    };
    let Some(sample) = observation(c, pool, window) else {
        return Err(format!("missing {name} usage"));
    };
    if !(now - MAX_AGE_MS..=now).contains(&sample.observed_at_ms)
        || sample.resets_at_ms <= now
        || !(0.0..=100.0).contains(&sample.used_pct)
    {
        return Err(format!("stale {name} usage"));
    }
    if sample.used_pct >= 100.0 - RESERVE_PCT {
        return Err(format!("{name} limit near"));
    }
    Ok(sample)
}

fn busy_pools(c: &Connection, exclude: Option<&str>) -> DbResult<HashSet<String>> {
    let mut stmt = c.prepare(
        "SELECT provider, model, routing_json, worker_events_json FROM runs
         WHERE status = 'running' AND (?1 IS NULL OR id != ?1)",
    )?;
    let mut rows = stmt.query([exclude])?;
    let mut busy = HashSet::new();
    while let Some(row) = rows.next()? {
        let provider: String = row.get(0)?;
        let model: String = row.get(1)?;
        if let Some(pool) = subscription_pool(&provider, &model) {
            busy.insert(pool.to_owned());
        }
        if let Some(raw) = row.get::<_, Option<String>>(2)?
            && let Ok(decision) = serde_json::from_str::<Decision>(&raw)
            && let Some(planner) = decision.planner
        {
            busy.insert(planner.pool);
        }
        if provider == "multi" {
            let raw: String = row.get(3)?;
            let workers: Vec<serde_json::Value> = serde_json::from_str(&raw).unwrap_or_default();
            for worker in workers {
                let name = worker["provider"].as_str().unwrap_or_default();
                if let Some(group) = subscription_pool(name, "") {
                    busy.insert(group.into());
                } else if matches!(name, "agy" | "antigravity") {
                    busy.extend(["antigravity".into(), "antigravity_claude".into()]);
                }
            }
        }
    }
    Ok(busy)
}

fn assignment(
    c: &Connection,
    target: &Target,
    busy: &HashSet<String>,
    now: i64,
) -> Result<Assignment, String> {
    let Some(pool) = subscription_pool(&target.provider, &target.model) else {
        return Err("no supported subscription group".into());
    };
    if busy.contains(pool) {
        return Err("another assignment is using this allowance".into());
    }
    Ok(Assignment {
        target: target.clone(),
        pool: pool.into(),
        five_hour: available_window(c, pool, "five_hour", now)?,
        weekly: available_window(c, pool, "weekly", now)?,
    })
}

pub fn connected(providers: &ProvidersSnapshot, target: &Target) -> bool {
    providers.providers.iter().any(|p| {
        p.kind == "cli_subscription"
            && p.id == target.provider
            && p.installed
            && p.authenticated
            && p.models.contains(&target.model)
    })
}

/// Fleet admits a subscription only if its configured model still exists and
/// both allowance observations are usable. A plan never grants a fallback to
/// a metered route. The caller also checks the selected local endpoint.
pub(crate) fn fleet_capacity(
    c: &Connection,
    target: &Target,
    this_run: Option<&str>,
) -> Result<(), String> {
    if target.provider == "local" {
        return Ok(());
    }
    let pool = subscription_pool(&target.provider, &target.model)
        .ok_or("No supported subscription allowance for this model.")?;
    let busy = busy_pools(c, this_run).map_err(|_| "Could not check active assignments.")?;
    if busy.contains(pool) {
        return Err("Another job is already using this allowance.".into());
    }
    // The isolated adapter has no real subscription. Honor explicit quota
    // fixtures when present, including expired and exhausted observations.
    if crate::adapters::is_test_adapter_mode()
        && c.query_row(
            "SELECT NOT EXISTS(SELECT 1 FROM quota_readings WHERE provider=?1)",
            [pool],
            |row| row.get::<_, bool>(0),
        )
        .unwrap_or(false)
    {
        return Ok(());
    }
    assignment(c, target, &busy, now_ms()).map(|_| ())
}

pub fn choose(
    db: &Db,
    request: &RouteRequest,
    providers: &ProvidersSnapshot,
) -> Result<Decision, String> {
    if request.candidates.is_empty() || request.candidates.len() > 24 {
        return Err("Choose between one and 24 eligible models.".into());
    }
    db.with(|c| {
        let busy = busy_pools(c, None)?;
        let now = now_ms();
        let select = |target: &Target| {
            if !connected(providers, target) {
                return Err("model unavailable on the selected CLI".to_string());
            }
            assignment(c, target, &busy, now)
        };
        let planner = if let Some(target) = &request.planner {
            if !crate::adapters::can_request_plan(&target.provider) {
                return Ok(Err(
                    "This connection has no supported native planning restriction.".into(),
                ));
            }
            match select(target) {
                Ok(plan) => Some(plan),
                Err(reason) => return Ok(Err(format!("Planner unavailable. {reason}."))),
            }
        } else {
            None
        };
        let mut skipped = vec![];
        for (index, target) in request.candidates.iter().enumerate() {
            if request.pinned && index > 0 {
                break;
            }
            let choice = if planner
                .as_ref()
                .is_some_and(|p| p.target.provider == target.provider)
            {
                Err("already assigned to plan".into())
            } else {
                select(target)
            };
            match choice {
                Ok(selected) => {
                    let reason = if skipped.is_empty() {
                        "The preferred model has capacity in both usage windows.".into()
                    } else {
                        format!(
                            "Selected {}. Skipped {}.",
                            selected.target.provider,
                            skipped.join(", ")
                        )
                    };
                    return Ok(Ok(Decision {
                        selected,
                        planner,
                        pinned: request.pinned,
                        reason,
                    }));
                }
                Err(reason) => {
                    let name = if providers.providers.iter().any(|p| p.id == target.provider) {
                        target.provider.as_str()
                    } else {
                        "unsupported connection"
                    };
                    skipped.push(format!("{name} ({reason})"));
                }
            }
        }
        Ok(Err(format!(
            "No eligible assignment. {}.",
            skipped.join(", ")
        )))
    })
    .map_err(|_| "Could not verify usage and active work.".to_string())?
}

// Called in the same immediate database transaction which reserves this run.
// A preview decision is advisory. Concurrent work and new limits win.
pub fn recheck(c: &Connection, decision: &Decision, this_run: Option<&str>) -> DbResult<bool> {
    let busy = busy_pools(c, this_run)?;
    let now = now_ms();
    let planner = decision.planner.iter().filter(|_| this_run.is_none());
    Ok(std::iter::once(&decision.selected).chain(planner).all(|a| {
        assignment(c, &a.target, &busy, now)
            .is_ok_and(|current| this_run.is_some() || current == *a)
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapters::{list_providers, override_test_adapter_mode};
    use crate::quota::{ParsedPlanUsage, merge_and_save_quota};
    use chrono::{Duration, Utc};
    use std::path::Path;

    fn sample(db: &Db, pool: &str, five: f64, week: f64) {
        let usage = ParsedPlanUsage {
            five_hour_used_pct: Some(five),
            weekly_used_pct: Some(week),
            five_hour_reset_at: Some((Utc::now() + Duration::hours(3)).to_rfc3339()),
            weekly_reset_at: Some((Utc::now() + Duration::days(4)).to_rfc3339()),
        };
        merge_and_save_quota(db, pool, "fixture", usage, "fixture");
    }

    fn target(provider: &str, model: &str) -> Target {
        Target {
            provider: provider.to_string(),
            model: model.to_string(),
        }
    }

    #[test]
    fn route_requires_fresh_windows_ignores_metered_and_respects_pins() {
        let _mode = override_test_adapter_mode(true);
        let db = Db::open_in_memory(Path::new(".")).unwrap();
        let mut providers = list_providers();
        let mut request = RouteRequest {
            candidates: vec![
                target("claude", "claude-sonnet-4-6"),
                target("claude", "claude-opus-4-6"),
                target("codex", "gpt-5-codex"),
            ],
            pinned: false,
            planner: None,
        };
        assert!(choose(&db, &request, &providers).is_err());
        sample(&db, "claude", 98.0, 10.0);
        sample(&db, "codex", 5.0, 7.0);
        let decision = choose(&db, &request, &providers).unwrap();
        assert_eq!(decision.selected.pool, "codex");
        assert!(decision.reason.contains("five-hour limit near"));
        request.pinned = true;
        assert!(choose(&db, &request, &providers).is_err());
        request.pinned = false;
        sample(&db, "claude", 2.0, 100.0);
        let decision = choose(&db, &request, &providers).unwrap();
        assert_eq!(decision.selected.pool, "codex");
        assert!(decision.reason.contains("weekly limit near"));
        providers
            .providers
            .iter_mut()
            .find(|p| p.id == "codex")
            .unwrap()
            .kind = "api_key".into();
        assert!(choose(&db, &request, &providers).is_err());
        let providers = list_providers();
        db.with(|c|{
            c.execute("UPDATE quota_pace_history SET read_at = ?1 WHERE provider='codex' AND window_key='weekly'",
                [now_ms() - 16 * 60_000])?;
            assert!(!recheck(c, &decision, None)?);
            Ok(())
        }).unwrap();
        assert!(
            choose(&db, &request, &providers)
                .unwrap_err()
                .contains("stale weekly")
        );
    }

    #[test]
    fn both_windows_reject_future_expired_and_reserve_boundary() {
        let _mode = override_test_adapter_mode(true);
        let providers = list_providers();
        let request = RouteRequest {
            candidates: vec![target("claude", "claude-sonnet-4-6")],
            pinned: false,
            planner: None,
        };
        for (key, label) in [("five_hour", "five-hour"), ("weekly", "weekly")] {
            let db = Db::open_in_memory(Path::new(".")).unwrap();
            sample(&db, "claude", 89.99, 89.99);
            let decision = choose(&db, &request, &providers).unwrap();
            let window = if key == "weekly" {
                &decision.selected.weekly
            } else {
                &decision.selected.five_hour
            };
            db.with(|c| {
                assert!(
                    available_window(c, "claude", key, window.observed_at_ms - 1)
                        .unwrap_err()
                        .contains(&format!("stale {label}"))
                );
                c.execute(
                    "UPDATE quota_pace_history SET resets_at_ms=?1 WHERE window_key=?2",
                    params![window.observed_at_ms, key],
                )?;
                c.execute(
                    if key == "weekly" {
                        "UPDATE quota_readings SET weekly_resets_at=?1"
                    } else {
                        "UPDATE quota_readings SET five_hour_resets_at=?1"
                    },
                    [window.observed_at_ms],
                )?;
                assert!(
                    available_window(c, "claude", key, window.observed_at_ms)
                        .unwrap_err()
                        .contains(&format!("stale {label}"))
                );
                Ok(())
            })
            .unwrap();
            assert!(choose(&db, &request, &providers).is_err());
            let db = Db::open_in_memory(Path::new(".")).unwrap();
            let (five, week) = if key == "weekly" {
                (5.0, 90.0)
            } else {
                (90.0, 5.0)
            };
            sample(&db, "claude", five, week);
            assert!(
                choose(&db, &request, &providers)
                    .unwrap_err()
                    .contains(&format!("{label} limit near"))
            );
        }
    }

    #[test]
    fn candidate_bounds_and_independent_native_planning() {
        let _mode = override_test_adapter_mode(true);
        let db = Db::open_in_memory(Path::new(".")).unwrap();
        let providers = list_providers();
        sample(&db, "claude", 1.0, 2.0);
        sample(&db, "codex", 1.0, 2.0);
        let claude = target("claude", "claude-sonnet-4-6");
        let mut request = RouteRequest {
            candidates: vec![],
            pinned: false,
            planner: None,
        };
        for size in [0, 25] {
            request.candidates = vec![claude.clone(); size];
            assert!(
                choose(&db, &request, &providers)
                    .unwrap_err()
                    .contains("one and 24")
            );
        }
        request.candidates = vec![claude.clone(); 24];
        assert!(choose(&db, &request, &providers).is_ok());
        request.planner = Some(target("agy", "gemini-2.5-flash"));
        assert!(
            choose(&db, &request, &providers)
                .unwrap_err()
                .contains("native planning")
        );
        request.candidates = vec![target("claude", "claude-opus-4-6")];
        request.planner = Some(claude);
        assert!(
            choose(&db, &request, &providers)
                .unwrap_err()
                .contains("already assigned")
        );
        request.candidates.push(target("codex", "gpt-5-codex"));
        assert_eq!(
            choose(&db, &request, &providers)
                .unwrap()
                .selected
                .target
                .provider,
            "codex"
        );
        db.with(|c| {
            assert_eq!(
                c.query_row("SELECT COUNT(*) FROM runs", [], |r| r.get::<_, i64>(0))?,
                0
            );
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn active_assignment_reserves_its_shared_allowance_and_separate_planner() {
        let _mode = override_test_adapter_mode(true);
        let db = Db::open_in_memory(Path::new(".")).unwrap();
        let providers = list_providers();
        sample(&db, "claude", 3.0, 12.0);
        sample(&db, "codex", 4.0, 20.0);
        sample(&db, "antigravity", 6.0, 11.0);
        let mut request = RouteRequest {
            candidates: vec![target("codex", "gpt-5-codex")],
            pinned: false,
            planner: Some(target("claude", "claude-sonnet-4-6")),
        };
        let decision = choose(&db, &request, &providers).unwrap();
        db.with(|c| {
            assert!(recheck(c, &decision, None)?);
            c.execute(
                "INSERT INTO runs (id, thread_id, provider, model, routing_json, started_at)
                       VALUES ('a','thread','codex','gpt-5-codex',?1,1)",
                [serde_json::to_string(&decision).unwrap()],
            )?;
            assert!(!recheck(c, &decision, None)?);
            assert!(recheck(c, &decision, Some("a"))?);
            Ok(())
        })
        .unwrap();
        request.planner = None;
        request
            .candidates
            .push(target("claude", "claude-haiku-4-5"));
        assert!(choose(&db, &request, &providers).is_err());
        request.candidates.push(target("agy", "gemini-2.5-flash"));
        assert_eq!(
            choose(&db, &request, &providers).unwrap().selected.pool,
            "antigravity"
        );
        assert_eq!(
            subscription_pool("agy", "agy:gpt-example"),
            Some("antigravity_claude")
        );
        assert_eq!(subscription_pool("agy", "unknown"), None);
    }
}
