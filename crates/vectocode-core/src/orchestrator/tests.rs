use super::*;
use super::fleet_runner::*;
use super::planner::build_orchestrator_plan;
use super::queue::pending_steers;
use crate::db::general_workspace_dir;
use crate::evidence::CheckStatus;
    use crate::git::run_git;

    #[test]
    fn unavailable_ownership_and_unrelated_live_pid_cannot_authorize_a_replay() {
        use crate::continuation::PriorRun;
        let dir = std::env::temp_dir().join(format!("vc-owner-{}", uuid::Uuid::new_v4()));
        let db = Db::open_in_dir(&dir).unwrap();
        let owner = uuid::Uuid::new_v4().simple().to_string();
        let locks = dir.join("execution-locks");
        std::fs::create_dir_all(locks.join(&owner)).unwrap();
        db.with(|c| {
            c.execute(
                "INSERT INTO threads (id,project_id,title,status,created_at,updated_at)
                 VALUES ('thread','default','My task','running',1,1)",
                [],
            )?;
            c.execute(
                "INSERT INTO runs
                 (id,project_id,thread_id,started_at,execution_owner,request_message_id,provider_pid)
                 VALUES ('run','default','thread',1,?1,'missing',?2)",
                params![owner, std::process::id()],
            )?;
            Ok(())
        }).unwrap();
        // An inaccessible lock and an unrelated live PID both require the
        // operator to check the earlier process. No signal is sent to it.
        reconcile_interrupted_runs(&db, &locks).unwrap();
        let prior = PriorRun::load(&db, "default", "thread", "run")
            .unwrap()
            .unwrap();
        assert_eq!(prior.status, "running");
        assert!(prior.request.is_none() && prior.process_active());
        assert!(
            PriorRun::load(&db, "default", "other", "run")
                .unwrap()
                .is_none()
        );
        assert!(
            PriorRun::load(&db, "other", "thread", "run")
                .unwrap()
                .is_none()
        );
        create_hive_post(&db, "default", "thread", "helper", "Update for @team").unwrap();
        assert_eq!(list_hive_posts(&db, "default", 0).unwrap().len(), 1);
        assert!(list_hive_posts(&db, "other", 0).unwrap().is_empty());
        assert!(pending_steers(&db, "run").unwrap().is_empty());
        drop(db);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn reopening_recovers_abandoned_runs_and_leaves_live_and_legacy_owners_alone() {
        let dir = std::env::temp_dir().join(format!("vc-run-recovery-{}", uuid::Uuid::new_v4()));
        let db = Db::open_in_dir(&dir).unwrap();
        let previous = RunRegistry::open(&db).unwrap();
        let live = RunRegistry::open(&db).unwrap();
        db.with(|connection| {
            for id in ["interrupted", "shared", "legacy"] {
                connection.execute(
                    "INSERT INTO threads (id, project_id, title, status, created_at, updated_at)
                     VALUES (?1, 'default', ?1, 'running', 1, 1)",
                    [id],
                )?;
            }
            for (id, thread_id, owner) in [
                ("abandoned", "interrupted", previous.execution_owner()),
                ("abandoned-shared", "shared", previous.execution_owner()),
                ("still-running", "shared", live.execution_owner()),
                ("legacy", "legacy", None),
            ] {
                connection.execute(
                    "INSERT INTO runs (id, thread_id, started_at, execution_owner, worktree_label, request_message_id)
                     VALUES (?1, ?2, 1, ?3, 'feature', 'request')",
                    params![id, thread_id, owner],
                )?;
            }
            Ok(())
        })
        .unwrap();
        let evidence = [WorkerTraceEvent {
            git_evidence: None,
            worker: "planner".into(),
            provider: "claude".into(),
            model: None,
            effort: None,
            worktree: "feature".into(),
            status: "completed".into(),
            summary: "Saved the plan".into(),
        }];
        save_run_checkpoint(&db, "abandoned", "building", &[], &evidence);
        let another_process = Db::open_in_dir(&dir).unwrap();
        let restarted = RunRegistry::open(&another_process).unwrap();
        assert_eq!(
            list_thread_runs(&db, "interrupted").unwrap()[0].status,
            "running"
        );

        // Emulate a child between fork and exec. This file handle is not a
        // registry owner and must not delay recovery of the abandoned run.
        #[cfg(unix)]
        let _inherited_handle = previous
            .executor
            .as_ref()
            .unwrap()
            .file
            .try_clone()
            .unwrap();
        drop(previous);
        let recovered = RunRegistry::open(&another_process).unwrap();
        let runs = list_thread_runs(&db, "interrupted").unwrap();
        let run = &runs[0];
        assert_eq!(run.status, "interrupted");
        assert!(run.finished_at.is_some());
        assert!(run.checkpoint_at.is_some());
        assert_eq!(run.checkpoint_stage.as_deref(), Some("building"));
        assert_eq!(run.worktree.as_deref(), Some("feature"));
        assert_eq!(run.request_message_id.as_deref(), Some("request"));
        assert_eq!(run.worker_events[0].summary, "Saved the plan");
        assert!(run.final_message_id.is_none());
        assert_eq!(
            list_thread_runs(&db, "legacy").unwrap()[0].status,
            "running"
        );
        let shared_runs = list_thread_runs(&db, "shared").unwrap();
        assert!(
            shared_runs
                .iter()
                .any(|run| run.id == "still-running" && run.status == "running")
        );
        assert!(
            shared_runs
                .iter()
                .any(|run| run.id == "abandoned-shared" && run.status == "interrupted")
        );
        db.with(|connection| {
            for (thread, expected) in [("interrupted", "waiting"), ("shared", "running")] {
                let status: String = connection.query_row(
                    "SELECT status FROM threads WHERE id = ?1",
                    [thread],
                    |row| row.get(0),
                )?;
                assert_eq!(status, expected);
            }
            Ok(())
        })
        .unwrap();
        drop((live, restarted, recovered, another_process, db));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn team_lease_cannot_be_freed_manually_while_workers_are_stopping() {
        let db = Db::open_in_memory(std::path::Path::new(".")).unwrap();
        let lease = acquire_lease(&db, "project", "worker", "src", "worker-copy").unwrap();
        db.with(|c| {
            c.execute(
                "UPDATE folder_leases SET run_id = 'team-1' WHERE id = ?1",
                [&lease.id],
            )?;
            Ok(())
        })
        .unwrap();
        assert!(matches!(
            release_lease(&db, &lease.id),
            Err(OrchError::Conflict(_))
        ));
        assert_eq!(
            list_leases(&db, "project").unwrap()[0].run_id.as_deref(),
            Some("team-1")
        );
        assert!(acquire_lease(&db, "project", "other", "src/code", "other").is_err());
        let manual = acquire_lease(&db, "project", "other", "docs", "other").unwrap();
        assert!(release_lease(&db, &manual.id).unwrap());
        assert!(!release_lease(&db, &manual.id).unwrap());
        assert!(!release_lease(&db, "unknown").unwrap());
    }

    #[test]
    fn disjoint_folder_leases_and_triage_actions() {
        assert!(paths_overlap(r"Src\widgets\**", "src/widgets/card"));
        assert!(!paths_overlap(r"Src\widgets\**", "src/widgets-next"));
        let dir = std::env::temp_dir().join(format!("vc-orch-test-{}", uuid::Uuid::new_v4()));
        let db = Db::open_in_dir(&dir).unwrap();

        let l1 = acquire_lease(&db, "proj_1", "backend", "crates/vectocode-core", "wt_1").unwrap();
        // Overlapping lease for another worker is rejected
        let conflict = acquire_lease(
            &db,
            "proj_1",
            "frontend",
            "crates/vectocode-core/src",
            "wt_2",
        );
        assert!(matches!(conflict, Err(OrchError::Conflict(_))));
        // Disjoint lease succeeds
        let _l2 = acquire_lease(&db, "proj_1", "frontend", "ui/src", "wt_2").unwrap();
        assert!(release_lease(&db, &l1.id).unwrap());

        // Triage workflow
        let item = create_triage_item(
            &db,
            "proj_1",
            "thr_1",
            "backend",
            "claude",
            "wt_1",
            "Approve settings PR",
            "3 files modified",
            "Needs OK",
        )
        .unwrap();
        assert!(apply_triage_action(&db, &item.id, "request_changes", "").is_err());
        let changed =
            apply_triage_action(&db, &item.id, "request_changes", "Add one more test").unwrap();
        assert_eq!(changed.bucket, "Active");
        assert_eq!(changed.status, "changes_requested");
        let approved = apply_triage_action(&db, &item.id, "approve", "").unwrap();
        assert_eq!(approved.bucket, "Ready to Ship");
        assert_eq!(approved.status, "approved");

        assert_eq!(
            infer_provider_for_model("agy:claude-opus-5-5-high", None),
            "agy"
        );
        assert_eq!(infer_provider_for_model("codex:gpt-6.1-sol", None), "codex");
        assert_eq!(infer_provider_for_model("claude-opus-5-5", None), "claude");
        assert_eq!(
            infer_provider_for_model("gemini-pro-orchestrator-neon", None),
            "agy"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn orchestrator_gear_runs_three_stage_pipeline_and_records_plan_and_triage() {
        let _adapter_mode = crate::adapters::override_test_adapter_mode(true);
        let dir = std::env::temp_dir().join(format!("vc-orch-3stage-{}", uuid::Uuid::new_v4()));
        let repo = dir.join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        std::fs::write(repo.join("README.md"), "# Sample\n").unwrap();
        run_git(&repo, &["init"]).unwrap();
        run_git(&repo, &["add", "README.md"]).unwrap();
        run_git(
            &repo,
            &[
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@local",
                "commit",
                "-m",
                "Fixture",
            ],
        )
        .unwrap();

        let db = Db::open_in_dir(&dir).unwrap();
        let settings = SettingsStore::new(dir.clone(), json!({}));
        let vault = SecretVault::new(dir.clone(), true);
        let registry = RunRegistry::new();
        let (events_tx, mut events_rx) = broadcast::channel(128);

        let now = now_ms();
        db.with(|c| {
            c.execute(
                "INSERT INTO threads (id, project_id, title, mode, model, effort, shield_mode, worktree_path, branch, status, triage_status, provider, created_at, updated_at)
                 VALUES ('thr_o3', 'proj_o3', 'Orchestrator Run', 'Orchestrator', 'claude-sonnet-4-6', 'medium', 'Balanced', 'main', 'main', 'idle', 'Active', 'claude', ?1, ?1)",
                params![now],
            )?;
            Ok(())
        })
        .unwrap();

        let request = ThreadRunParams {
            director: None,
            db: db.clone(),
            settings,
            vault,
            registry,
            events_tx,
            project_id: "proj_o3".into(),
            project_root: Some(repo),
            thread_id: "thr_o3".into(),
            worktree: "main".into(),
            gear: "Orchestrator".into(),
            provider: "claude".into(),
            model: "claude-sonnet-4-6".into(),
            effort: "medium".into(),
            executor_model: String::new(),
            executor_effort: String::new(),
            shield_mode: "Balanced".into(),
            prompt: "Inspect README.md, check local preview in browser, and verify".into(),
            token_budget: 200_000,
            simulate_tokens: 0,
            user_message: None,
            handoff: None,
            routing: None,
            auto_drain_depth: 0,
        };
        let cwd = request.project_root.as_deref().unwrap();
        let resolved = request
            .settings
            .resolve(Some(&request.project_id), Some(cwd));
        let (_, _, brief) = build_orchestrator_plan(&request, &resolved, cwd, 1);
        assert!(brief.contains("Use only tools supplied to this call"));
        assert!(brief.contains("Report any unavailable connection"));
        let started = spawn_thread_run(request).unwrap();
        assert_eq!(started["gear"], "Orchestrator");

        // Collect streamed events until run.completed
        let mut seen_events = Vec::new();
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(15);
        while tokio::time::Instant::now() < deadline {
            match tokio::time::timeout_at(deadline, events_rx.recv()).await {
                Ok(Ok(ev)) => {
                    let is_done = ev["type"] == "run.completed";
                    seen_events.push(ev);
                    if is_done {
                        break;
                    }
                }
                _ => break,
            }
        }

        let tool_names: Vec<&str> = seen_events
            .iter()
            .filter(|e| e["type"] == "run.tool")
            .filter_map(|e| e["name"].as_str())
            .collect();
        assert!(
            tool_names.contains(&"orchestrator.plan"),
            "missing orchestrator.plan tool event: {tool_names:?}"
        );
        assert!(
            tool_names.contains(&"orchestrator.execute"),
            "missing orchestrator.execute tool event: {tool_names:?}"
        );
        assert!(
            tool_names.contains(&"orchestrator.verify"),
            "missing orchestrator.verify tool event: {tool_names:?}"
        );

        let worker_names: Vec<&str> = seen_events
            .iter()
            .filter(|e| e["type"] == "run.worker")
            .filter_map(|e| e["worker"].as_str())
            .collect();
        assert!(worker_names.contains(&"orchestrator.plan"));
        assert!(worker_names.contains(&"orchestrator.execute"));
        assert!(worker_names.contains(&"orchestrator.verify"));

        assert!(seen_events.iter().any(|e| e["type"] == "run.delta"));
        assert!(seen_events.iter().any(|e| e["type"] == "run.completed"));

        // Verify planChecklist saved on thread in SQLite
        let plan_json: String = db
            .with(|c| {
                Ok(c.query_row(
                    "SELECT plan_checklist_json FROM threads WHERE id = 'thr_o3'",
                    [],
                    |r| r.get(0),
                )?)
            })
            .unwrap();
        let plan_items: Vec<String> = serde_json::from_str(&plan_json).unwrap();
        assert!(
            plan_items.len() >= 3,
            "expected structured planChecklist saved in SQLite: {plan_items:?}"
        );

        let triage = list_triage_items(&db, Some("proj_o3")).unwrap();
        assert_eq!(triage.len(), 1);
        assert_eq!(triage[0].bucket, "Active");
        let run = list_thread_runs(&db, "thr_o3").unwrap().pop().unwrap();
        assert_eq!(run.git_evidence.unwrap().status, CheckStatus::Passed);
        // Planning and verification in this mode are local. Count only the adapter call.
        let counts: (i64, String, i64) = db
            .with(|c| {
                Ok(c.query_row(
                    "SELECT COUNT(*), MIN(provider), SUM(estimated_tokens) FROM run_token_usage
                     WHERE finished_at IS NOT NULL AND input_tokens IS NULL AND output_tokens IS NULL",
                    [],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                )?)
            })
            .unwrap();
        assert!(run.tokens_estimate > 0);
        assert_eq!(counts, (1, "claude".to_string(), run.tokens_estimate));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn hive_setup_rolls_back_leases_and_cancel_guard_releases_them() {
        let _adapter_mode = crate::adapters::override_test_adapter_mode(true);
        let dir = std::env::temp_dir().join(format!("vc-hive-guard-{}", uuid::Uuid::new_v4()));
        let git_dir = general_workspace_dir(&dir);
        run_git(&git_dir, &["init"]).unwrap();
        run_git(
            &git_dir,
            &[
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@local",
                "commit",
                "--allow-empty",
                "-m",
                "Fixture",
            ],
        )
        .unwrap();
        let db = Db::open_in_dir(&dir).unwrap();
        let settings = SettingsStore::new(dir.clone(), json!({}));
        let vault = SecretVault::new(dir.clone(), true);
        let limiter = HeavyBuildLimiter::new();
        let registry = RunRegistry::new();
        let (events_tx, mut events_rx) = broadcast::channel(64);

        let now = now_ms();
        db.with(|c| {
            c.execute(
                "INSERT INTO threads (id, project_id, title, mode, model, effort, shield_mode, worktree_path, branch, status, triage_status, provider, created_at, updated_at)
                 VALUES ('thr_hg', 'default', 'Hive Guard', 'VectoHive', 'multi', 'medium', 'Balanced', 'main', 'main', 'idle', 'Active', 'claude', ?1, ?1)",
                params![now],
            )?;
            // Simulate a lease failure after the first worker has acquired its lease.
            c.execute_batch(
                "CREATE TRIGGER fail_worker_b_lease BEFORE INSERT ON folder_leases
                 WHEN NEW.worker = 'worker-b'
                 BEGIN SELECT RAISE(ABORT, 'simulated lease failure'); END;",
            )?;
            Ok(())
        })
        .unwrap();

        let rollback_res = start_hive_run(HiveRunParams {
            db: db.clone(),
            settings: settings.clone(),
            vault: vault.clone(),
            limiter: limiter.clone(),
            registry: registry.clone(),
            events_tx: events_tx.clone(),
            project_id: "".into(),
            project_root: None,
            thread_id: "thr_hg".into(),
            goal: "Verify lease rollback".into(),
            workers: vec![
                HiveWorkerSpec {
                    name: "worker-a".into(),
                    provider: "claude".into(),
                    folder: "src/a".into(),
                },
                HiveWorkerSpec {
                    name: "worker-b".into(),
                    provider: "agy".into(),
                    folder: "src/b".into(),
                },
            ],
        });
        assert!(
            rollback_res
                .unwrap_err()
                .to_string()
                .contains("simulated lease failure")
        );
        assert!(
            list_leases(&db, "default").unwrap().is_empty(),
            "worker-a lease must be rolled back on worker-b error"
        );
        db.with(|c| {
            c.execute_batch("DROP TRIGGER fail_worker_b_lease;")?;
            Ok(())
        })
        .unwrap();

        // Now verify execute_hive_run_bg's *cancel_rx.borrow() guard does not overwrite 'canceled'
        // to 'completed' and releases prepared leases cleanly.
        let lease = acquire_lease(&db, "default", "worker-a", "src/a", "wt-worker-a").unwrap();
        let run_id = "run_hive_cancel_test".to_string();
        db.with(|c| {
            c.execute(
                "INSERT INTO runs (id, project_id, thread_id, gear, provider, model, status, started_at)
                 VALUES (?1, 'default', 'thr_hg', 'VectoHive', 'multi', 'multi', 'canceled', ?2)",
                params![run_id, now],
            )?;
            Ok(())
        })
        .unwrap();

        let (_cancel_tx, cancel_rx) = watch::channel(true);
        let prepared = vec![(
            HiveWorkerSpec {
                name: "worker-a".into(),
                provider: "claude".into(),
                folder: "src/a".into(),
            },
            "wt-worker-a".into(),
            general_workspace_dir(&dir),
            lease.id.clone(),
        )];
        execute_hive_run_bg(
            run_id.clone(),
            now,
            2,
            HiveRunParams {
                db: db.clone(),
                settings,
                vault,
                limiter,
                registry,
                events_tx,
                project_id: "default".into(),
                project_root: None,
                thread_id: "thr_hg".into(),
                goal: "Canceled run guard".into(),
                workers: vec![],
            },
            prepared,
            cancel_rx,
            (None, None),
        )
        .await;

        let final_status: String = db
            .with(|c| {
                Ok(c.query_row(
                    "SELECT status FROM runs WHERE id = ?1",
                    params![run_id],
                    |r| r.get(0),
                )?)
            })
            .unwrap();
        assert_eq!(final_status, "canceled");
        assert!(
            list_leases(&db, "default").unwrap().is_empty(),
            "canceled hive run must release active leases"
        );

        let mut saw_canceled = false;
        while let Ok(ev) = events_rx.try_recv() {
            if ev["type"] == "run.canceled" && ev["runId"] == "run_hive_cancel_test" {
                saw_canceled = true;
            }
        }
        assert!(saw_canceled, "expected run.canceled event");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn planner_executor_pairing_runs_two_phases_with_independent_efforts() {
        let _adapter_mode = crate::adapters::override_test_adapter_mode(true);
        let dir = std::env::temp_dir().join(format!("vc-pair-test-{}", uuid::Uuid::new_v4()));
        let repo = dir.join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        std::fs::write(repo.join("README.md"), "# Pairing Fixture\n").unwrap();
        run_git(&repo, &["init"]).unwrap();
        run_git(&repo, &["add", "README.md"]).unwrap();
        run_git(
            &repo,
            &[
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@local",
                "commit",
                "-m",
                "Fixture",
            ],
        )
        .unwrap();

        let db = Db::open_in_dir(&dir).unwrap();
        let settings = SettingsStore::new(dir.clone(), json!({}));
        let vault = SecretVault::new(dir.clone(), true);
        let registry = RunRegistry::new();
        let now = now_ms();

        // 1) Quick (VectoSpark) with cross-provider Planner (Claude high) -> Executor (Codex low)
        db.with(|c| {
            c.execute(
                "INSERT INTO threads (id, project_id, title, mode, model, effort, executor_model, executor_effort, shield_mode, worktree_path, branch, status, triage_status, provider, created_at, updated_at)
                 VALUES ('thr_pair_q', 'proj_pair', 'Paired Quick', 'Quick', 'claude-opus-4-6', 'high', 'gpt-5-codex', 'low', 'Balanced', 'main', 'main', 'idle', 'Active', 'claude', ?1, ?1)",
                params![now],
            )?;
            Ok(())
        })
        .unwrap();

        let (events_tx, mut events_rx) = broadcast::channel(128);
        let started = spawn_thread_run(ThreadRunParams {
            director: None,
            db: db.clone(),
            settings: settings.clone(),
            vault: vault.clone(),
            registry: registry.clone(),
            events_tx,
            project_id: "proj_pair".into(),
            project_root: Some(repo.clone()),
            thread_id: "thr_pair_q".into(),
            worktree: "main".into(),
            gear: "Quick".into(),
            provider: "claude".into(),
            model: "claude-opus-4-6".into(),
            effort: "high".into(),
            executor_model: "gpt-5-codex".into(),
            executor_effort: "low".into(),
            shield_mode: "Balanced".into(),
            prompt: "Add a crisp summary section".into(),
            token_budget: 200_000,
            simulate_tokens: 0,
            user_message: None,
            handoff: None,
            routing: None,
            auto_drain_depth: 0,
        })
        .unwrap();
        assert_eq!(started["gear"], "Quick");

        let mut quick_events = Vec::new();
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(15);
        while tokio::time::Instant::now() < deadline {
            match tokio::time::timeout_at(deadline, events_rx.recv()).await {
                Ok(Ok(ev)) => {
                    let done = ev["type"] == "run.completed";
                    quick_events.push(ev);
                    if done {
                        break;
                    }
                }
                _ => break,
            }
        }
        let planner_done = quick_events
            .iter()
            .find(|e| e["type"] == "run.worker" && e["worker"] == "planner" && e["status"] == "completed")
            .expect("expected completed planner run.worker event in Quick");
        assert_eq!(planner_done["provider"], "claude");
        assert_eq!(planner_done["model"], "claude-opus-4-6");
        assert_eq!(planner_done["effort"], "high");

        let executor_done = quick_events
            .iter()
            .find(|e| e["type"] == "run.worker" && e["worker"] == "executor" && e["status"] == "completed")
            .expect("expected completed executor run.worker event in Quick");
        assert_eq!(executor_done["provider"], "codex");
        assert_eq!(executor_done["model"], "gpt-5-codex");
        assert_eq!(executor_done["effort"], "low");

        let quick_runs = list_thread_runs(&db, "thr_pair_q").unwrap();
        assert_eq!(quick_runs.len(), 1);
        assert_eq!(quick_runs[0].status, "completed");
        assert!(
            quick_runs[0].output_text.contains("claude-opus-4-6"),
            "executor prompt should include planner handoff context: {}",
            quick_runs[0].output_text
        );
        assert!(
            quick_runs[0].output_text.contains("gpt-5-codex"),
            "executor output should come from executor model: {}",
            quick_runs[0].output_text
        );

        // 2) Orchestrator (VectoLead) with cross-provider Planner (Gemini max) -> Executor (Claude medium)
        db.with(|c| {
            c.execute(
                "INSERT INTO threads (id, project_id, title, mode, model, effort, executor_model, executor_effort, shield_mode, worktree_path, branch, status, triage_status, provider, created_at, updated_at)
                 VALUES ('thr_pair_o', 'proj_pair', 'Paired Director', 'Orchestrator', 'gemini-2.5-pro', 'max', 'claude-sonnet-4-6', 'medium', 'Balanced', 'main', 'main', 'idle', 'Active', 'agy', ?1, ?1)",
                params![now],
            )?;
            Ok(())
        })
        .unwrap();

        let (events_tx2, mut events_rx2) = broadcast::channel(128);
        let started_o = spawn_thread_run(ThreadRunParams {
            director: None,
            db: db.clone(),
            settings,
            vault,
            registry,
            events_tx: events_tx2,
            project_id: "proj_pair".into(),
            project_root: Some(repo),
            thread_id: "thr_pair_o".into(),
            worktree: "main".into(),
            gear: "Orchestrator".into(),
            provider: "agy".into(),
            model: "gemini-2.5-pro".into(),
            effort: "max".into(),
            executor_model: "claude-sonnet-4-6".into(),
            executor_effort: "medium".into(),
            shield_mode: "Balanced".into(),
            prompt: "Inspect README.md and outline clean follow-ups".into(),
            token_budget: 200_000,
            simulate_tokens: 0,
            user_message: None,
            handoff: None,
            routing: None,
            auto_drain_depth: 0,
        })
        .unwrap();
        assert_eq!(started_o["gear"], "Orchestrator");

        let mut orch_events = Vec::new();
        let deadline2 = tokio::time::Instant::now() + std::time::Duration::from_secs(15);
        while tokio::time::Instant::now() < deadline2 {
            match tokio::time::timeout_at(deadline2, events_rx2.recv()).await {
                Ok(Ok(ev)) => {
                    let done = ev["type"] == "run.completed";
                    orch_events.push(ev);
                    if done {
                        break;
                    }
                }
                _ => break,
            }
        }
        let orch_planner = orch_events
            .iter()
            .find(|e| e["type"] == "run.worker" && e["worker"] == "planner" && e["status"] == "completed")
            .expect("expected completed planner run.worker event in Orchestrator");
        assert_eq!(orch_planner["provider"], "agy");
        assert_eq!(orch_planner["model"], "gemini-2.5-pro");
        assert_eq!(orch_planner["effort"], "max");

        let orch_exec = orch_events
            .iter()
            .find(|e| e["type"] == "run.worker" && e["worker"] == "executor" && e["status"] == "completed")
            .expect("expected completed executor run.worker event in Orchestrator");
        assert_eq!(orch_exec["provider"], "claude");
        assert_eq!(orch_exec["model"], "claude-sonnet-4-6");
        assert_eq!(orch_exec["effort"], "medium");

        let orch_runs = list_thread_runs(&db, "thr_pair_o").unwrap();
        assert_eq!(orch_runs[0].status, "completed");
        assert!(orch_runs[0].output_text.contains("gemini-2.5-pro"));
        assert!(orch_runs[0].output_text.contains("claude-sonnet-4-6"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn double_orchestration_guard_blocks_locked_presets_as_executor_or_inside_director() {
        // Locked orchestrator as executor is rejected in every mode
        let err_exec = validate_planner_executor_pairing(
            "Quick",
            "claude-opus-4-6",
            "agy:gemini-pro-orchestrator-neon",
        )
        .unwrap_err();
        assert!(err_exec.contains("Executor"));

        // Pairing a custom executor with a locked orchestrator primary is rejected
        let err_paired_locked = validate_planner_executor_pairing(
            "Quick",
            "agy:gemini-pro-orchestrator-argon",
            "claude-sonnet-4-6",
        )
        .unwrap_err();
        assert!(err_paired_locked.contains("already pair"));

        // Nesting a locked orchestrator inside VectoLead (Orchestrator / VectoFlow) is rejected
        for gear in ["Orchestrator", "VectoFlow"] {
            let err_nested = validate_planner_executor_pairing(
                gear,
                "agy:gemini-pro-orchestrator-neon",
                "",
            )
            .unwrap_err();
            assert!(err_nested.contains("VectoSpark"));
        }

        // Using a locked orchestrator standalone in Quick (VectoSpark) is allowed
        assert!(
            validate_planner_executor_pairing("Quick", "agy:gemini-pro-orchestrator-neon", "")
                .is_ok()
        );
        // Standard cross-provider pairing is allowed in both Quick and Orchestrator
        assert!(
            validate_planner_executor_pairing("Quick", "claude-opus-4-6", "gpt-5-codex").is_ok()
        );
        assert!(
            validate_planner_executor_pairing(
                "Orchestrator",
                "claude-opus-4-6",
                "gemini-2.5-pro"
            )
            .is_ok()
        );
    }

    #[tokio::test]
    async fn guided_setup_bypasses_coding_pipeline_and_non_git_verify_stays_quiet() {
        let _mode = crate::adapters::override_test_adapter_mode(true);
        let dir = std::env::temp_dir().join(format!("vc-w51-orch-{}", uuid::Uuid::new_v4()));
        let plain_folder = dir.join("game-folder");
        std::fs::create_dir_all(&plain_folder).unwrap();

        let db = Db::open_in_dir(&dir).unwrap();
        let settings = SettingsStore::new(dir.clone(), json!({}));
        let vault = SecretVault::new(dir.clone(), true);
        let registry = RunRegistry::new();
        let now = now_ms();
        db.with(|c| {
            c.execute(
                "INSERT INTO projects (id, name, path, created_at, updated_at) VALUES ('proj_plain', 'Game 1', ?1, ?2, ?2)",
                params![plain_folder.to_string_lossy().to_string(), now],
            )?;
            c.execute(
                "INSERT INTO threads (id, project_id, title, mode, model, effort, executor_model, executor_effort, shield_mode, worktree_path, branch, status, triage_status, provider, created_at, updated_at)
                 VALUES ('thr_guided', 'proj_plain', 'Lead Setup', 'Orchestrator', 'claude-opus-4-6', 'high', 'codex:gpt-5-codex', 'medium', 'Balanced', 'main', 'main', 'idle', 'Active', 'claude', ?1, ?1),
                        ('thr_nongit', 'proj_plain', 'Build Game', 'Orchestrator', 'claude-opus-4-6', 'high', 'codex:gpt-5-codex', 'medium', 'Balanced', 'main', 'main', 'idle', 'Active', 'claude', ?1, ?1)",
                params![now],
            )?;
            Ok(())
        })
        .unwrap();

        // 1) [guided:...] bypasses 2-model Planner -> Executor and Stage 3 verify/triage
        let (tx1, mut rx1) = broadcast::channel(128);
        spawn_thread_run(ThreadRunParams {
            director: None,
            db: db.clone(),
            settings: settings.clone(),
            vault: vault.clone(),
            registry: registry.clone(),
            events_tx: tx1,
            project_id: "proj_plain".into(),
            project_root: Some(plain_folder.clone()),
            thread_id: "thr_guided".into(),
            worktree: "main".into(),
            gear: "Orchestrator".into(),
            provider: "claude".into(),
            model: "claude-opus-4-6".into(),
            effort: "high".into(),
            executor_model: "codex:gpt-5-codex".into(),
            executor_effort: "medium".into(),
            shield_mode: "Balanced".into(),
            prompt: "[guided:/lead-setup|VectoLead setup]\nHelp set up this game project.".into(),
            token_budget: 200_000,
            simulate_tokens: 0,
            user_message: None,
            handoff: None,
            routing: None,
            auto_drain_depth: 0,
        })
        .unwrap();
        let mut evs1 = Vec::new();
        let dl1 = tokio::time::Instant::now() + std::time::Duration::from_secs(15);
        while tokio::time::Instant::now() < dl1 {
            match tokio::time::timeout_at(dl1, rx1.recv()).await {
                Ok(Ok(ev)) => {
                    let done = ev["type"] == "run.completed";
                    evs1.push(ev);
                    if done {
                        break;
                    }
                }
                _ => break,
            }
        }
        assert!(evs1.iter().any(|e| e["type"] == "run.completed"));
        assert!(
            !evs1.iter().any(|e| e["type"] == "run.worker"),
            "guided setup must bypass planner/executor/verify workers: {evs1:?}"
        );
        assert!(list_triage_items(&db, Some("proj_plain")).unwrap().is_empty());

        // 2) Normal Orchestrator run in non-Git folder: quiet verify, 0 fake Needs OK triage,
        //    no "Git diff check unavailable" in final_text/run.delta, and concise <= 140-char planner summary.
        let (tx2, mut rx2) = broadcast::channel(128);
        spawn_thread_run(ThreadRunParams {
            director: None,
            db: db.clone(),
            settings,
            vault,
            registry,
            events_tx: tx2,
            project_id: "proj_plain".into(),
            project_root: Some(plain_folder),
            thread_id: "thr_nongit".into(),
            worktree: "main".into(),
            gear: "Orchestrator".into(),
            provider: "claude".into(),
            model: "claude-opus-4-6".into(),
            effort: "high".into(),
            executor_model: "codex:gpt-5-codex".into(),
            executor_effort: "medium".into(),
            shield_mode: "Balanced".into(),
            prompt: "Build a tic-tac-toe game".into(),
            token_budget: 200_000,
            simulate_tokens: 0,
            user_message: None,
            handoff: None,
            routing: None,
            auto_drain_depth: 0,
        })
        .unwrap();
        let mut evs2 = Vec::new();
        let dl2 = tokio::time::Instant::now() + std::time::Duration::from_secs(15);
        while tokio::time::Instant::now() < dl2 {
            match tokio::time::timeout_at(dl2, rx2.recv()).await {
                Ok(Ok(ev)) => {
                    let done = ev["type"] == "run.completed";
                    evs2.push(ev);
                    if done {
                        break;
                    }
                }
                _ => break,
            }
        }
        assert!(evs2.iter().any(|e| e["type"] == "run.completed"));
        let planner_card = evs2
            .iter()
            .find(|e| e["type"] == "run.worker" && e["worker"] == "planner" && e["status"] == "completed")
            .expect("completed planner card");
        let plan_summary = planner_card["summary"].as_str().unwrap_or("");
        assert!(
            plan_summary.chars().count() <= 140 && plan_summary.contains("Plan ready"),
            "planner summary must be concise <= 140 chars: {plan_summary}"
        );
        let verify_card = evs2
            .iter()
            .find(|e| e["type"] == "run.worker" && e["worker"] == "orchestrator.verify" && e["status"] == "completed")
            .expect("non-git verify must complete cleanly");
        assert!(
            verify_card["summary"]
                .as_str()
                .unwrap_or("")
                .contains("no Git repository yet")
        );
        assert!(
            !evs2
                .iter()
                .filter(|e| e["type"] == "run.delta")
                .any(|e| e["text"].as_str().unwrap_or("").contains("Git diff check unavailable")),
            "verify warning must never pollute run.delta"
        );
        assert!(
            list_triage_items(&db, Some("proj_plain")).unwrap().is_empty(),
            "non-git local folder must not spawn fake Needs OK triage items"
        );
        let runs = list_thread_runs(&db, "thr_nongit").unwrap();
        assert!(!runs[0].output_text.contains("Git diff check unavailable"));
        assert!(!runs[0].output_text.contains("no Git repository yet"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn triage_dismiss_unblocks_orphaned_cards_and_auto_drain_launches_followup_run() {
        let _mode = crate::adapters::override_test_adapter_mode(true);
        let dir = std::env::temp_dir().join(format!("vc-w54-orch-{}", uuid::Uuid::new_v4()));
        let folder = dir.join("workspace");
        std::fs::create_dir_all(&folder).unwrap();

        let db = Db::open_in_dir(&dir).unwrap();
        let settings = SettingsStore::new(dir.clone(), json!({}));
        let vault = SecretVault::new(dir.clone(), true);
        let registry = RunRegistry::new();
        let now = now_ms();
        db.with(|c| {
            c.execute(
                "INSERT INTO projects (id, name, path, created_at, updated_at) VALUES ('proj_w54', 'W54', ?1, ?2, ?2)",
                params![folder.to_string_lossy().to_string(), now],
            )?;
            c.execute(
                "INSERT INTO threads (id, project_id, title, mode, model, effort, shield_mode, worktree_path, branch, status, triage_status, provider, archived, created_at, updated_at)
                 VALUES
                   ('thr_archived', 'proj_w54', 'Archived Chat', 'Quick', 'claude-sonnet-4-6', 'medium', 'Balanced', 'wt-old', 'main', 'idle', 'Active', 'claude', 1, ?1, ?1),
                   ('thr_drain', 'proj_w54', 'Auto Drain', 'Quick', 'claude-sonnet-4-6', 'medium', 'Balanced', 'main', 'main', 'idle', 'Active', 'claude', 0, ?1, ?1)",
                params![now],
            )?;
            Ok(())
        })
        .unwrap();

        // 1) Dismiss clears a pending card even when its thread is archived and worktree mismatched.
        let stuck = create_triage_item(
            &db,
            "proj_w54",
            "thr_archived",
            "orchestrator.verify",
            "local-check",
            "wt-deleted",
            "Review needed: Old card",
            "Check summary",
            "Needs OK",
        )
        .unwrap();
        let dismissed = apply_pending_desktop_triage_action(
            &db,
            &stuck.id,
            "dismiss",
            "",
            ("proj_w54", "thr_archived", "wt-deleted"),
            None,
        )
        .unwrap();
        assert_eq!(dismissed.bucket, "Dismissed");
        assert_eq!(dismissed.status, "dismissed");
        assert!(
            apply_pending_desktop_triage_action(
                &db,
                &stuck.id,
                "dismiss",
                "",
                ("proj_w54", "thr_archived", "wt-deleted"),
                None,
            )
            .is_err()
        );

        // 2) An auto_drain=1 steer queued mid-run (after initial prompt snapshot) auto-launches a follow-up run.
        let (tx, mut rx) = broadcast::channel(128);
        spawn_thread_run(ThreadRunParams {
            director: None,
            db: db.clone(),
            settings,
            vault,
            registry,
            events_tx: tx,
            project_id: "proj_w54".into(),
            project_root: Some(folder),
            thread_id: "thr_drain".into(),
            worktree: "main".into(),
            gear: "Quick".into(),
            provider: "claude".into(),
            model: "claude-sonnet-4-6".into(),
            effort: "medium".into(),
            executor_model: String::new(),
            executor_effort: String::new(),
            shield_mode: "Balanced".into(),
            prompt: "Initial turn prompt".into(),
            token_budget: 200_000,
            simulate_tokens: 0,
            user_message: None,
            handoff: None,
            routing: None,
            auto_drain_depth: 0,
        })
        .unwrap();

        let mut queued_mid_run = false;
        let mut completed_runs = 0usize;
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(15);
        while tokio::time::Instant::now() < deadline && completed_runs < 2 {
            match tokio::time::timeout_at(deadline, rx.recv()).await {
                Ok(Ok(ev)) => {
                    if !queued_mid_run && ev["type"] == "run.delta" {
                        crate::commands::queue_steer_message_with_mode(
                            &db,
                            "thr_drain",
                            "Auto-drained follow-up step",
                            true,
                        )
                        .unwrap();
                        queued_mid_run = true;
                    }
                    if ev["type"] == "run.completed" {
                        completed_runs += 1;
                    }
                }
                _ => break,
            }
        }
        assert!(queued_mid_run, "expected run.delta before completion");
        assert_eq!(completed_runs, 2, "expected initial run plus auto-drained follow-up run");
        assert!(crate::commands::list_queued_steers(&db, "thr_drain").is_empty());
        let runs = list_thread_runs(&db, "thr_drain").unwrap();
        assert_eq!(runs.len(), 2);
        let followup = runs
            .iter()
            .find(|r| r.output_text.contains("Auto-drained follow-up step"))
            .expect("expected follow-up run to execute the drained instruction");
        let (delivered, delivered_run_id): (i64, String) = db
            .with(|c| {
                Ok(c.query_row(
                    "SELECT delivered, delivered_run_id FROM steering_queue WHERE thread_id = 'thr_drain'",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )?)
            })
            .unwrap();
        assert_eq!(delivered, 1);
        assert_eq!(delivered_run_id, followup.id);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn atomic_steer_claim_releases_on_drop_commits_on_run_and_preserves_legacy_auto_drain() {
        let dir = std::env::temp_dir().join(format!("vc-atomic-steer-{}", uuid::Uuid::new_v4()));
        let db = Db::open_in_dir(&dir).unwrap();
        let now = now_ms();
        db.with(|c| {
            c.execute(
                "INSERT INTO threads (id, project_id, title, worktree_path, created_at, updated_at)
                 VALUES ('thr_q', 'default', 'Queue Safety', 'main', ?1, ?1)",
                params![now],
            )?;
            Ok(())
        })
        .unwrap();

        let legacy = crate::commands::queue_steer_message(&db, "thr_q", "Legacy manual note").unwrap();
        let queued =
            crate::commands::queue_steer_message_with_mode(&db, "thr_q", "Follow-up note", true)
                .unwrap();

        // 1. Claim single steer, then simulate a 409 conflict by dropping SteerClaimGuard without commit.
        {
            let claim = claim_queued_steer(&db, "thr_q", &queued.id)
                .unwrap()
                .expect("should claim queued steer");
            let _guard = SteerClaimGuard::new(db.clone(), claim);
            // Concurrent duplicate claim must see None while in-flight.
            assert!(claim_queued_steer(&db, "thr_q", &queued.id).unwrap().is_none());
            // Dropping _guard simulates a cancel timeout / 409 busy error.
        }
        // Row MUST be restored to delivered = 0 so the user's message is never lost!
        let visible_after_rollback = crate::commands::list_queued_steers(&db, "thr_q");
        assert_eq!(visible_after_rollback.len(), 2);
        assert!(visible_after_rollback.iter().any(|s| s.id == queued.id));

        // 2. Claim auto-drain rows: ONLY auto_drain=1 row is claimed; legacy auto_drain=0 remains untouched.
        let claim = claim_auto_drain_steers(&db, "thr_q", "main")
            .unwrap()
            .expect("should claim auto_drain row");
        assert_eq!(claim.items.len(), 1);
        assert_eq!(claim.items[0].id, queued.id);
        let guard = SteerClaimGuard::new(db.clone(), claim);
        assert_eq!(guard.commit("run_committed_1").unwrap(), 1);

        // Legacy row stays queued (auto_drain = 0); committed row is permanently delivered = 1.
        let remaining = crate::commands::list_queued_steers(&db, "thr_q");
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].id, legacy.id);

        let delivered_run: String = db
            .with(|c| {
                Ok(c.query_row(
                    "SELECT delivered_run_id FROM steering_queue WHERE id = ?1",
                    [&queued.id],
                    |r| r.get(0),
                )?)
            })
            .unwrap();
        assert_eq!(delivered_run, "run_committed_1");

        // 3. Orphaned in-flight claim recovery (simulates crash before drop).
        let orphan_claim = claim_queued_steer(&db, "thr_q", &legacy.id)
            .unwrap()
            .expect("claim legacy");
        assert_eq!(crate::commands::list_queued_steers(&db, "thr_q").len(), 0);
        assert_eq!(recover_orphaned_steer_claims(&db).unwrap(), 1);
        let recovered = crate::commands::list_queued_steers(&db, "thr_q");
        assert_eq!(recovered.len(), 1);
        assert_eq!(recovered[0].id, orphan_claim.items[0].id);

        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn explicit_execution_gate_rejects_broad_keywords_and_archive_dismisses_pending_triage() {
        // Ordinary engineering prompts with "push", "deploy", "publish", or "production" must NOT trigger Needs OK!
        assert_eq!(
            evaluate_execution_gate(
                "Balanced",
                "Fix the button push animation and tune production CSS bundle size",
                true
            ),
            None
        );
        assert_eq!(
            evaluate_execution_gate(
                "Balanced",
                "Document how deploy and publish scripts work in README.md",
                true
            ),
            None
        );

        // Explicit gates trigger deterministically.
        assert_eq!(
            evaluate_execution_gate("Guarded", "Fix typo", true),
            Some(ExecutionGate::GuardedShield)
        );
        assert_eq!(
            evaluate_execution_gate("Plan", "Inspect files", true),
            Some(ExecutionGate::PlanReview)
        );
        assert_eq!(
            evaluate_execution_gate("Balanced", "Fix typo", false),
            Some(ExecutionGate::DiffCheckFailed)
        );
        for risky in [
            "Run git push --force to origin",
            "Clean up with rm -rf dist",
            "Please delete repo immediately",
            "Go ahead and deploy to prod",
            "Send live to all customers",
        ] {
            assert_eq!(
                evaluate_execution_gate("Balanced", risky, true),
                Some(ExecutionGate::ExplicitDestructiveAction),
                "Expected ExplicitDestructiveAction for: {risky}"
            );
        }

        // Archiving a thread auto-dismisses its superseded pending triage cards.
        let dir = std::env::temp_dir().join(format!("vc-triage-arch-{}", uuid::Uuid::new_v4()));
        let db = Db::open_in_dir(&dir).unwrap();
        let now = now_ms();
        db.with(|c| {
            c.execute(
                "INSERT INTO threads (id, project_id, title, archived, created_at, updated_at)
                 VALUES ('thr_arch', 'proj_a', 'Old chat', 0, ?1, ?1)",
                params![now],
            )?;
            Ok(())
        })
        .unwrap();
        let card = create_triage_item(
            &db,
            "proj_a",
            "thr_arch",
            "orchestrator.verify",
            "local-check",
            "main",
            "Review needed: old task",
            "Pending check",
            "Needs OK",
        )
        .unwrap();
        assert_eq!(card.status, "pending");

        db.with(|c| {
            c.execute("UPDATE threads SET archived = 1 WHERE id = 'thr_arch'", [])?;
            Ok(())
        })
        .unwrap();
        let items = list_triage_items(&db, Some("proj_a")).unwrap();
        let updated = items.iter().find(|i| i.id == card.id).unwrap();
        assert_eq!(updated.status, "dismissed");
        assert_eq!(updated.bucket, "Dismissed");

        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn preview_server_manager_starts_detects_url_filters_and_stops_cleanly() {
        let mgr = PreviewServerManager::new();
        let missing = std::env::temp_dir().join(format!("vc-missing-{}", uuid::Uuid::new_v4()));
        assert!(mgr.start("p1", "main", &missing, "echo hi", None).is_err());

        let dir = std::env::temp_dir().join(format!("vc-prev-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        assert!(mgr.start("p1", "main", &dir, "   ", None).is_err());

        #[cfg(windows)]
        let cmd = "echo Local: http://127.0.0.1:4173/app & ping -n 10 127.0.0.1 >nul";
        #[cfg(not(windows))]
        let cmd = "echo 'Local: http://127.0.0.1:4173/app'; sleep 10";

        let started = mgr.start("proj_web", "main", &dir, cmd, None).unwrap();
        assert!(started.id.starts_with("prev_"));
        assert_eq!(started.project_id, "proj_web");
        assert!(started.pid.is_some());

        // Wait briefly for stdout reader thread to detect the localhost URL.
        let mut detected = None;
        for _ in 0..40 {
            if let Some(info) = mgr.get(&started.id)
                && info.url.is_some()
            {
                detected = Some(info);
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        let info = detected.expect("PreviewServerManager should detect localhost URL from logs");
        assert_eq!(info.port, Some(4173));
        assert_eq!(info.url.as_deref(), Some("http://127.0.0.1:4173/app"));
        assert_eq!(info.status, "running");
        assert!(!info.logs_tail.is_empty());

        // Filter by project_id
        assert_eq!(mgr.list(Some("proj_web")).len(), 1);
        assert_eq!(mgr.list(Some("other_proj")).len(), 0);
        assert_eq!(mgr.list(None).len(), 1);

        // Stop kills process tree cleanly and removes from active list.
        assert!(mgr.stop(&started.id).unwrap());
        assert!(!mgr.stop(&started.id).unwrap());
        assert!(mgr.list(None).is_empty());

        mgr.stop_all();
        let _ = std::fs::remove_dir_all(dir);
    }

