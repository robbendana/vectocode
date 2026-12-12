//! Count only model invocations, excluding local coordination and Git checks.
use crate::adapters::StreamEvent;
use crate::db::{Db, DbResult, now_ms};
use chrono::Utc;
use rusqlite::params;
use serde::{Deserialize, Serialize};

/// There is one row per provider step, including distinct planner and builder
/// assignments and each parallel worker. Store counts only, never prompt text.
pub(crate) struct CallUsage<'a> {
    db: &'a Db,
    run: &'a str,
    step: &'a str,
    reported: Option<(i64, i64)>,
    estimate: Option<i64>,
}

impl<'a> CallUsage<'a> {
    pub(crate) fn begin(db: &'a Db, run: &'a str, step: &'a str, provider: &str) -> Self {
        if let Err(error) = db.with(|c| {
            c.execute(
                "INSERT INTO run_token_usage(run_id,step,provider,started_at)
                 VALUES (?1,?2,?3,?4)",
                params![run, step, provider, now_ms()],
            )?;
            Ok(())
        }) {
            tracing::warn!(%error, "Could not record the start of provider usage.");
        }
        Self {
            db,
            run,
            step,
            reported: None,
            estimate: None,
        }
    }

    pub(crate) fn observe(&mut self, event: &StreamEvent) {
        match event {
            StreamEvent::Usage {
                input_tokens,
                output_tokens,
            } => {
                let (input, output) = self.reported.get_or_insert((0, 0));
                *input = input.saturating_add_unsigned(*input_tokens);
                *output = output.saturating_add_unsigned(*output_tokens);
            }
            StreamEvent::Done {
                tokens_estimate, ..
            } if *tokens_estimate > 0 => {
                self.estimate = Some(*tokens_estimate);
            }
            _ => {}
        }
    }

    pub(crate) fn finish(self) -> i64 {
        // Done may repeat a prior usage event. Never add it a second time.
        let (input, output) = self.reported.unzip();
        let estimate = self.estimate.filter(|_| input.is_none());
        if let Err(error) = self.db.with(|c| {
            c.execute(
                "UPDATE run_token_usage SET finished_at = ?1, input_tokens = ?2,
                    output_tokens = ?3, estimated_tokens = ?4
                 WHERE run_id = ?5 AND step = ?6 AND finished_at IS NULL",
                params![now_ms(), input, output, estimate, self.run, self.step],
            )?;
            Ok(())
        }) {
            tracing::warn!(%error, "Could not record provider token counts.");
        }
        self.reported
            .map(|(i, o)| i.saturating_add(o))
            .or(estimate)
            .unwrap_or_default()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderUsage {
    pub provider: String,
    pub runs: i64,
    pub active: i64,
    pub input_tokens: Option<i64>,
    pub output_tokens: Option<i64>,
    pub estimated_tokens: Option<i64>,
    pub unavailable: i64,
}

impl ProviderUsage {
    pub(super) fn summary(&self) -> String {
        let label = match self.provider.as_str() {
            "claude" => "Claude",
            "agy" => "Antigravity",
            "codex" => "Codex",
            "local" => "Local",
            _ => "Unassigned",
        };
        let mut parts = vec![label.to_string()];
        if let (Some(input), Some(output)) = (self.input_tokens, self.output_tokens) {
            parts.push(format!("{input} input and {output} output tokens reported"));
        }
        if let Some(estimate) = self.estimated_tokens {
            parts.push(format!("{estimate} estimated tokens"));
        }
        if self.active > 0 {
            parts.push(format!("{} in progress", self.active));
        }
        if self.unavailable > 0 {
            parts.push(format!("{} without counts", self.unavailable));
        }
        parts.join(" · ")
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InferenceSnapshot {
    pub as_of: String,
    pub last_day: Vec<ProviderUsage>,
    pub all: Vec<ProviderUsage>,
}

impl InferenceSnapshot {
    pub(crate) fn read(db: &Db) -> DbResult<Self> {
        let at = Utc::now();
        let since = at.timestamp_millis() - 86_400_000;
        db.with(|c| {
            // Older multi-provider runs have no reliable per-provider split.
            // In particular the original Team total was a fixed placeholder.
            let mut stmt = c.prepare(
                "WITH steps AS (
                    SELECT u.run_id, u.provider, u.started_at, u.input_tokens, u.output_tokens,
                        u.estimated_tokens, (u.finished_at IS NULL AND r.status = 'running') AS active
                    FROM run_token_usage u JOIN runs r ON u.run_id = r.id
                    UNION ALL
                    SELECT id, provider, started_at, NULL, NULL, tokens_estimate, 0 FROM runs r
                    WHERE r.status = 'completed' AND r.tokens_estimate > 0
                      AND r.provider != 'multi' AND r.gear != 'VectoHive' AND r.routing_json IS NULL
                      AND NOT EXISTS (SELECT 1 FROM run_token_usage u WHERE u.run_id = r.id)
                ), windows AS (
                    SELECT 0 AS recent, * FROM steps
                    UNION ALL SELECT 1, * FROM steps WHERE started_at >= ?1 OR active
                )
                SELECT recent,
                    CASE WHEN provider IN ('claude','codex','agy','local') THEN provider
                         WHEN provider = 'antigravity' THEN 'agy' ELSE 'other' END AS source,
                    count(DISTINCT run_id), sum(active), sum(input_tokens), sum(output_tokens),
                    sum(estimated_tokens),
                    sum(input_tokens IS NULL AND estimated_tokens IS NULL AND NOT active)
                FROM windows GROUP BY recent, source ORDER BY recent, source",
            )?;
            let mut result = Self { as_of: at.to_rfc3339(), last_day: vec![], all: vec![] };
            let mut rows = stmt.query([since])?;
            while let Some(row) = rows.next()? {
                let target = if row.get::<_, bool>(0)? { &mut result.last_day } else { &mut result.all };
                target.push(ProviderUsage {
                    provider: row.get(1)?,
                    runs: row.get(2)?,
                    active: row.get(3)?,
                    input_tokens: row.get(4)?,
                    output_tokens: row.get(5)?,
                    estimated_tokens: row.get(6)?,
                    unavailable: row.get(7)?,
                });
            }
            Ok(result)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::quota::{QuotaSnapshot, format_quota_summary};
    use std::path::Path;

    fn sample() -> Db {
        let db = Db::open_in_memory(Path::new(".")).unwrap();
        db.with(|c| {
            c.execute(
                "INSERT INTO runs (id, thread_id, provider, started_at)
                 VALUES ('flow', 'thread', 'codex', ?1), ('team', 'thread', 'multi', ?1)",
                [now_ms()],
            )?;
            Ok(())
        })
        .unwrap();
        db
    }

    fn done(n: i64) -> StreamEvent {
        StreamEvent::Done {
            final_text: String::new(),
            tokens_estimate: n,
        }
    }

    #[test]
    fn separate_planner_builder_and_worker_counts_and_skip_duplicate_done() {
        let db = sample();
        let mut planner = CallUsage::begin(&db, "flow", "planner", "agy");
        planner.observe(&StreamEvent::Usage {
            input_tokens: 91,
            output_tokens: 24,
        });
        planner.observe(&done(115));
        assert_eq!(planner.finish(), 115);
        let mut builder = CallUsage::begin(&db, "flow", "executor", "codex");
        builder.observe(&done(153));
        assert_eq!(builder.finish(), 153);
        let mut worker = CallUsage::begin(&db, "team", "worker-1", "codex");
        worker.observe(&StreamEvent::Usage {
            input_tokens: 80,
            output_tokens: 21,
        });
        worker.observe(&StreamEvent::Usage {
            input_tokens: 2,
            output_tokens: 6,
        });
        worker.observe(&done(999));
        assert_eq!(worker.finish(), 109);
        let _pending = CallUsage::begin(&db, "team", "worker-2", "codex");
        let missing = CallUsage::begin(&db, "team", "worker-3", "claude");
        assert_eq!(missing.finish(), 0);
        let snap = QuotaSnapshot::from_plans(&db, Vec::new());
        let rows = &snap.inference.as_ref().unwrap().last_day;
        assert_eq!(rows.len(), 3);
        let codex = rows.iter().find(|p| p.provider == "codex").unwrap();
        assert_eq!((codex.runs, codex.active, codex.unavailable), (2, 1, 0));
        assert_eq!(
            (
                codex.input_tokens,
                codex.output_tokens,
                codex.estimated_tokens
            ),
            (Some(82), Some(27), Some(153))
        );
        let claude = rows.iter().find(|p| p.provider == "claude").unwrap();
        assert_eq!(claude.unavailable, 1);
        assert!(claude.input_tokens.is_none() && claude.estimated_tokens.is_none());
        let summary = format_quota_summary(&snap);
        assert!(summary.contains("91 input and 24 output") && summary.contains("153 estimated"));
        assert!(summary.contains("spend is unknown") && !summary.contains("$0"));
        let reply = serde_json::to_value(snap).unwrap();
        assert!(reply["byok"]["todayUsd"].is_null() && reply["byok"]["totalUsd"].is_null());
        assert_eq!(reply["inference"]["lastDay"].as_array().unwrap().len(), 3);
    }

    #[test]
    fn only_recorded_runs_and_active_steps_cross_the_day_boundary() {
        let db = sample();
        db.with(|c| {
            c.execute_batch(
                "UPDATE runs SET project_id=id;
                 INSERT INTO messages (id,thread_id,role,content,tokens,created_at)
                   VALUES ('direct','chat','assistant','fixture',900,1);
                 INSERT INTO voice_sessions (id,provider,started_at) VALUES ('voice','claude',1);
                 INSERT INTO voice_events (session_id,kind,payload_json,created_at)
                   VALUES ('voice','usage','{\"tokens\":800}',1);",
            )?;
            Ok(())
        })
        .unwrap();
        assert!(InferenceSnapshot::read(&db).unwrap().all.is_empty());
        let mut long = CallUsage::begin(&db, "flow", "builder", "claude");
        let mut recent = CallUsage::begin(&db, "team", "worker", "claude");
        recent.observe(&done(17));
        recent.finish();
        db.with(|c| {
            c.execute(
                "UPDATE run_token_usage SET started_at=1 WHERE run_id='flow'",
                [],
            )?;
            Ok(())
        })
        .unwrap();
        let during = InferenceSnapshot::read(&db).unwrap();
        let provider = &during.last_day[0];
        assert_eq!(
            (provider.runs, provider.active, provider.estimated_tokens),
            (2, 1, Some(17))
        );
        long.observe(&done(23));
        long.finish();
        let after = InferenceSnapshot::read(&db).unwrap();
        assert_eq!(after.last_day[0].runs, 1);
        assert_eq!(after.last_day[0].estimated_tokens, Some(17));
        assert_eq!(after.all[0].estimated_tokens, Some(40));
    }

    #[test]
    fn interrupted_steps_are_unknown_and_legacy_team_placeholders_are_excluded() {
        let db = sample();
        let _interrupted = CallUsage::begin(&db, "team", "worker-1", "agy");
        db.with(|c| {
            c.execute_batch(
                "UPDATE runs SET status = 'interrupted' WHERE id = 'team';
                 UPDATE runs SET status = 'completed', tokens_estimate = 123, started_at = 1 WHERE id = 'flow';
                 INSERT INTO runs (id, thread_id, provider, started_at, status, tokens_estimate)
                 VALUES ('old-team', 'thread', 'multi', 1, 'completed', 48);",
            )?;
            Ok(())
        }).unwrap();
        let snap = InferenceSnapshot::read(&db).unwrap();
        assert_eq!(snap.last_day.len(), 1);
        assert_eq!(snap.last_day[0].unavailable, 1);
        assert_eq!(snap.last_day[0].active, 0);
        assert_eq!(snap.all.len(), 2);
        let legacy = snap.all.iter().find(|p| p.provider == "codex").unwrap();
        assert_eq!(legacy.estimated_tokens, Some(123));
        assert!(legacy.input_tokens.is_none());
    }
}
