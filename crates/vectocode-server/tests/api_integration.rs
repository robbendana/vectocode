use serde_json::{Value, json};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::Arc;
use vectocode_server::{AppState, build_router};

fn init_test_repo() -> PathBuf {
    let dir = std::env::temp_dir().join(format!("vc-int-repo-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(dir.join(".vectocode/commands")).unwrap();
    std::fs::create_dir_all(dir.join(".vectocode/skills/demo-skill")).unwrap();
    let run_git = |args: &[&str]| {
        let st = Command::new("git")
            .args(args)
            .current_dir(&dir)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .unwrap();
        assert!(st.success(), "git {:?} failed", args);
    };
    run_git(&["init", "-b", "main"]);
    run_git(&["config", "user.name", "Test"]);
    run_git(&["config", "user.email", "test@local"]);
    std::fs::write(dir.join("README.md"), "# Demo\nhello\nworld\n").unwrap();
    std::fs::write(dir.join("AGENTS.md"), "# Rules\n- Never drop DB columns\n").unwrap();
    std::fs::write(dir.join(".gitignore"), "secret.log\n.env\n.env.example\n").unwrap();
    std::fs::write(dir.join("secret.log"), "ignored").unwrap();
    std::fs::write(dir.join(".env.example"), "MODE=test\n").unwrap();
    std::fs::write(dir.join(".env"), "API_KEY=plain-secret\n").unwrap();
    std::fs::write(dir.join(".worktreeinclude"), ".env.example\n.env\n").unwrap();
    std::fs::write(
        dir.join(".vectocode/commands/ship-check.md"),
        "# Ship check\nChecking release for $ARGUMENTS",
    )
    .unwrap();
    std::fs::write(
        dir.join(".vectocode/skills/demo-skill/SKILL.md"),
        "---\nname: demo-skill\ndescription: Verifies skill discovery\n---\nBody",
    )
    .unwrap();
    run_git(&["add", "README.md", "AGENTS.md", ".gitignore", ".worktreeinclude"]);
    run_git(&["commit", "-m", "initial commit"]);
    dir
}

async fn spawn_test_server() -> (String, PathBuf) {
    // Enable deterministic adapter mode for integration tests
    unsafe {
        std::env::set_var("VECTOCODE_TEST_ADAPTER", "1");
    }
    let data_dir = std::env::temp_dir().join(format!("vc-int-data-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&data_dir).unwrap();
    let ui_dir = data_dir.join("missing-ui-dist");
    let state = Arc::new(AppState::new(data_dir.clone(), ui_dir).unwrap());
    let app = build_router(state);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (format!("http://{addr}"), data_dir)
}

#[tokio::test]
async fn full_api_contract_end_to_end() {
    let (base, data_dir) = spawn_test_server().await;
    let repo = init_test_repo();
    let client = reqwest::Client::new();

    // 1. Health, system info, doctor, placeholder HTML
    let health: Value = client
        .get(format!("{base}/api/health"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(health["ok"], true);
    assert_eq!(health["testAdapter"], true);

    let placeholder = client.get(format!("{base}/")).send().await.unwrap();
    assert_eq!(placeholder.status(), 200);
    assert!(placeholder.text().await.unwrap().contains("VectoCode"));

    let sys: Value = client
        .get(format!("{base}/api/system/info"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(sys["ramHeavyBuildCap"].as_u64().unwrap() >= 1);

    let doc: Value = client
        .get(format!("{base}/api/doctor"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(doc["checks"].as_array().unwrap().len() >= 5);

    // 2. Register project
    let proj_resp = client
        .post(format!("{base}/api/projects"))
        .json(&json!({ "name": "demo-repo", "path": repo.to_string_lossy() }))
        .send()
        .await
        .unwrap();
    assert_eq!(proj_resp.status(), 201);
    let proj_body: Value = proj_resp.json().await.unwrap();
    let pid = proj_body["project"]["id"].as_str().unwrap().to_string();

    // 3. Settings 5-tier + validation + null removal + schema
    let schema: Value = client
        .get(format!("{base}/api/settings/schema"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(schema["settings"].as_array().unwrap().len(), 50);
    assert_eq!(schema["slashCommands"].as_array().unwrap().len(), 35);

    let bad_zero = client
        .put(format!("{base}/api/settings/global"))
        .json(&json!({ "values": { "cleanupPeriodDays": 0 } }))
        .send()
        .await
        .unwrap();
    assert_eq!(bad_zero.status(), 400);

    let put_global: Value = client
        .put(format!("{base}/api/settings/global"))
        .json(&json!({
            "values": {
                "cleanupPeriodDays": 45,
                "env": { "DEMO_ENV": "global" },
                "permissions.allow": ["Bash(cargo test *)"],
                "hooks.Setup": ["echo setup-ran"]
            }
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(put_global["effective"]["cleanupPeriodDays"], 45);
    assert_eq!(put_global["provenance"]["cleanupPeriodDays"], "global");

    let put_proj: Value = client
        .put(format!("{base}/api/settings/project"))
        .json(&json!({
            "projectId": pid,
            "values": {
                "env": { "DEMO_ENV": "project" },
                "permissions.allow": ["Bash(npm test)"]
            }
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(put_proj["effective"]["env"]["DEMO_ENV"], "project");
    assert_eq!(put_proj["effective"]["permissions"]["allow"].as_array().unwrap().len(), 2);

    // Clearing project override via null restores global value
    let clear_proj: Value = client
        .put(format!("{base}/api/settings/project"))
        .json(&json!({
            "projectId": pid,
            "values": { "env": { "DEMO_ENV": null } }
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(clear_proj["effective"]["env"]["DEMO_ENV"], "global");

    // 4. Vault secret & dynamic masking
    let sec_resp = client
        .post(format!("{base}/api/vault/secrets"))
        .json(&json!({ "name": "TEST_TOKEN", "value": "top-secret-xyz-999", "scope": "global" }))
        .send()
        .await
        .unwrap();
    assert_eq!(sec_resp.status(), 201);
    let sec_list_text = client
        .get(format!("{base}/api/vault/secrets"))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(!sec_list_text.contains("top-secret-xyz-999"));

    let mask_prev: Value = client
        .post(format!("{base}/api/vault/mask-preview"))
        .json(&json!({ "text": "Bearer top-secret-xyz-999" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(mask_prev["masked"], "Bearer ***");

    // 5. Worktrees, .worktreeinclude, files, secret block, diff, checkpoint/rewind
    let wt_resp = client
        .post(format!("{base}/api/projects/{pid}/worktrees"))
        .json(&json!({ "name": "feat-api", "baseBranch": "main", "runSetup": true }))
        .send()
        .await
        .unwrap();
    assert_eq!(wt_resp.status(), 201);
    let wt_body: Value = wt_resp.json().await.unwrap();
    assert!(wt_body["copiedIncludes"].as_array().unwrap().contains(&json!(".env.example")));
    assert_eq!(wt_body["hookResults"][0]["exitCode"], 0);
    let wt_id = wt_body["worktree"]["id"].as_str().unwrap().to_string();
    let wt_path = PathBuf::from(wt_body["worktree"]["path"].as_str().unwrap());

    // Blocked .env read returns 403
    let env_read = client
        .get(format!("{base}/api/projects/{pid}/file-content?worktree=main&path=.env"))
        .send()
        .await
        .unwrap();
    assert_eq!(env_read.status(), 403);

    // Checkpoint -> modify file -> diff -> rewind
    let ckpt_resp: Value = client
        .post(format!("{base}/api/projects/{pid}/checkpoints"))
        .json(&json!({ "worktree": "feat-api", "message": "before change" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let ckpt_id = ckpt_resp["checkpoint"]["id"].as_str().unwrap().to_string();

    std::fs::write(wt_path.join("README.md"), "# Demo\nchanged line\nworld\n").unwrap();
    let diff: Value = client
        .get(format!("{base}/api/projects/{pid}/diff?worktree=feat-api"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(diff["files"].as_array().unwrap().len(), 1);

    let rew: Value = client
        .post(format!("{base}/api/projects/{pid}/rewind"))
        .json(&json!({ "worktree": "feat-api", "checkpointId": ckpt_id }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(rew["ok"], true);
    assert!(std::fs::read_to_string(wt_path.join("README.md")).unwrap().contains("hello"));

    // 6. Threads, messages, steering, auto-compacting, context
    let thr_resp: Value = client
        .post(format!("{base}/api/threads"))
        .json(&json!({ "projectId": pid, "worktree": "feat-api", "title": "Core Build", "gear": "VectoFlow" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let tid = thr_resp["thread"]["id"].as_str().unwrap().to_string();

    // Mid-run steering queue returns 202
    let steer = client
        .post(format!("{base}/api/threads/{tid}/steer"))
        .json(&json!({ "content": "Preserve existing schema" }))
        .send()
        .await
        .unwrap();
    assert_eq!(steer.status(), 202);

    // Trigger Auto-Compacting via simulateTokens exceeding 80% of 200k
    let msg_resp: Value = client
        .post(format!("{base}/api/threads/{tid}/messages"))
        .json(&json!({ "content": "Build the API", "simulateTokens": 175000 }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(msg_resp["autoCompacted"], true);
    assert!(msg_resp["compaction"]["afterTokens"].as_i64().unwrap() < 175000);

    let ctx_resp: Value = client
        .get(format!("{base}/api/threads/{tid}/context"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(ctx_resp["autoCompact"]["enabled"], true);

    // 7. VectoHive posts, disjoint folder leases, triage actions
    let l1 = client
        .post(format!("{base}/api/hive/leases"))
        .json(&json!({ "projectId": pid, "owner": "backend", "pathPrefix": "crates/core", "worktree": "feat-api" }))
        .send()
        .await
        .unwrap();
    assert_eq!(l1.status(), 201);
    let l_conflict = client
        .post(format!("{base}/api/hive/leases"))
        .json(&json!({ "projectId": pid, "owner": "frontend", "pathPrefix": "crates/core/src", "worktree": "main" }))
        .send()
        .await
        .unwrap();
    assert_eq!(l_conflict.status(), 409);

    // 8. Commands registry + custom command + !cmd masked + mentions
    let cmds: Value = client
        .get(format!("{base}/api/commands?project_id={pid}"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(cmds["commands"].as_array().unwrap().len() >= 36);

    let exec_custom: Value = client
        .post(format!("{base}/api/commands/execute"))
        .json(&json!({ "input": "/ship-check v1", "projectId": pid, "threadId": tid, "worktree": "feat-api" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(exec_custom["message"].as_str().unwrap().contains("Checking release for v1"));

    let exec_shell: Value = client
        .post(format!("{base}/api/commands/execute"))
        .json(&json!({ "input": "!echo top-secret-xyz-999", "projectId": pid, "threadId": tid, "worktree": "feat-api" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(!exec_shell["message"].as_str().unwrap().contains("top-secret-xyz-999"));

    let mentions: Value = client
        .get(format!("{base}/api/mentions?project_id={pid}&worktree=main&q="))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let m_list = mentions["mentions"].as_array().unwrap();
    assert!(m_list.iter().any(|m| m["label"] == "README.md"));
    assert!(!m_list.iter().any(|m| m["label"] == "secret.log"));

    // 9. Quota, providers, extensions, hooks test, schedules, artifacts
    let quota: Value = client
        .get(format!("{base}/api/quota"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(quota["plans"].as_array().unwrap().len(), 3);

    let skills: Value = client
        .get(format!("{base}/api/extensions/skills?project_id={pid}"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(skills["skills"].as_array().unwrap().iter().any(|s| s["name"] == "demo-skill"));

    let hook_block: Value = client
        .post(format!("{base}/api/hooks/test"))
        .json(&json!({ "projectId": pid, "worktree": "main", "event": "PreToolUse", "command": "exit 2" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(hook_block["blocked"], true);
    assert_eq!(hook_block["exitCode"], 2);

    let sch_resp: Value = client
        .post(format!("{base}/api/schedules"))
        .json(&json!({ "projectId": pid, "name": "Nightly", "cron": "0 2 * * *", "cronTz": "America/New_York", "prompt": "Run checks" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(sch_resp["schedule"]["enabled"], false);

    // Cleanup worktree + temp dirs
    let del_wt = client
        .delete(format!("{base}/api/projects/{pid}/worktrees/{wt_id}"))
        .send()
        .await
        .unwrap();
    assert_eq!(del_wt.status(), 200);

    let _ = std::fs::remove_dir_all(&repo);
    let _ = std::fs::remove_dir_all(&data_dir);
}

#[tokio::test]
async fn phase2_interactive_review_preview_media_and_browser() {
    let (base, data_dir) = spawn_test_server().await;
    let repo = init_test_repo();
    std::fs::create_dir_all(repo.join("assets")).unwrap();
    std::fs::write(
        repo.join("assets/demo.mp4"),
        b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ",
    )
    .unwrap();
    let client = reqwest::Client::new();

    // Register project & thread
    let proj: Value = client
        .post(format!("{base}/api/projects"))
        .json(&json!({ "name": "p2-repo", "path": repo.to_string_lossy() }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let pid = proj["project"]["id"].as_str().unwrap().to_string();

    let thr: Value = client
        .post(format!("{base}/api/threads"))
        .json(&json!({ "projectId": pid, "worktree": "main", "title": "Phase 2 Review" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let tid = thr["thread"]["id"].as_str().unwrap().to_string();

    // Seed secret for masking verification across raw preview & comments
    client
        .post(format!("{base}/api/vault/secrets"))
        .json(&json!({ "name": "P2_SECRET", "value": "phase2-secret-value-888", "scope": "global" }))
        .send()
        .await
        .unwrap();

    // Create HTML artifact containing secret (must be masked on /raw and storage)
    let art_resp = client
        .post(format!("{base}/api/artifacts"))
        .json(&json!({
            "projectId": pid,
            "threadId": tid,
            "title": "Landing Preview",
            "kind": "html",
            "content": "<html><body><h1>Hello phase2-secret-value-888</h1></body></html>"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(art_resp.status(), 201);
    let art_json: Value = art_resp.json().await.unwrap();
    let aid = art_json["artifact"]["id"].as_str().unwrap().to_string();
    assert_eq!(art_json["artifact"]["status"], "pending");
    assert_eq!(art_json["artifact"]["version"], 1);

    // GET /api/artifacts/:id/raw checks headers & secret masking
    let raw_resp = client
        .get(format!("{base}/api/artifacts/{aid}/raw"))
        .send()
        .await
        .unwrap();
    assert_eq!(raw_resp.status(), 200);
    assert_eq!(
        raw_resp.headers().get("x-content-type-options").unwrap(),
        "nosniff"
    );
    assert!(raw_resp.headers().get("content-security-policy").is_some());
    assert!(
        raw_resp
            .headers()
            .get("content-type")
            .unwrap()
            .to_str()
            .unwrap()
            .contains("text/html")
    );
    let raw_body = raw_resp.text().await.unwrap();
    assert!(!raw_body.contains("phase2-secret-value-888"));
    assert!(raw_body.contains("***"));

    // Create 2 numbered artifact_pin drafts + 1 thread_quote + 1 diff_hunk
    let p1: Value = client
        .post(format!("{base}/api/review/comments"))
        .json(&json!({
            "projectId": pid,
            "threadId": tid,
            "targetKind": "artifact_pin",
            "artifactId": aid,
            "xPct": 42.5,
            "yPct": 28.0,
            "viewport": "desktop",
            "body": "Increase contrast on primary button"
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(p1["comment"]["pinNumber"], 1);
    let rc1 = p1["comment"]["id"].as_str().unwrap().to_string();

    let p2: Value = client
        .post(format!("{base}/api/review/comments"))
        .json(&json!({
            "projectId": pid,
            "threadId": tid,
            "targetKind": "artifact_pin",
            "artifactId": aid,
            "xPct": 70.0,
            "yPct": 60.0,
            "viewport": "phone",
            "body": "Fix mobile wrapping"
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(p2["comment"]["pinNumber"], 2);
    let rc2 = p2["comment"]["id"].as_str().unwrap().to_string();

    let q1: Value = client
        .post(format!("{base}/api/review/comments"))
        .json(&json!({
            "projectId": pid,
            "threadId": tid,
            "targetKind": "thread_quote",
            "quoteText": "use SQLite WAL",
            "body": "Keep additive only"
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let rc3 = q1["comment"]["id"].as_str().unwrap().to_string();

    // Send batch into thread
    let batch: Value = client
        .post(format!("{base}/api/review/comments/send-batch"))
        .json(&json!({
            "threadId": tid,
            "commentIds": [rc1, rc2, rc3],
            "intro": "Please address these review notes:"
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(batch["ok"], true);
    assert_eq!(batch["sentCount"], 3);
    let msg_text = batch["message"]["content"].as_str().unwrap();
    assert!(msg_text.contains("Pin #1"));
    assert!(msg_text.contains("Pin #2"));
    assert!(msg_text.contains("use SQLite WAL"));

    // Verify thread messages contain the review feedback message
    let msgs: Value = client
        .get(format!("{base}/api/threads/{tid}/messages"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(
        msgs["messages"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["kind"] == "review_feedback")
    );

    // Artifact decision: changes_requested without note -> 400; with note -> 200; approve -> 200
    let bad_dec = client
        .post(format!("{base}/api/artifacts/{aid}/decision"))
        .json(&json!({ "decision": "changes_requested", "note": "", "threadId": tid }))
        .send()
        .await
        .unwrap();
    assert_eq!(bad_dec.status(), 400);

    let req_chg: Value = client
        .post(format!("{base}/api/artifacts/{aid}/decision"))
        .json(&json!({ "decision": "changes_requested", "note": "Fix mobile header", "threadId": tid }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(req_chg["artifact"]["status"], "changes_requested");

    let approved: Value = client
        .post(format!("{base}/api/artifacts/{aid}/decision"))
        .json(&json!({ "decision": "approved", "note": "Ship it", "threadId": tid }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(approved["artifact"]["status"], "approved");

    // Preview URL allowlist validation
    let ok_url: Value = client
        .post(format!("{base}/api/preview/validate-url"))
        .json(&json!({ "projectId": pid, "url": "http://127.0.0.1:3000" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(ok_url["allowed"], true);

    let bad_js: Value = client
        .post(format!("{base}/api/preview/validate-url"))
        .json(&json!({ "projectId": pid, "url": "javascript:alert(1)" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(bad_js["allowed"], false);

    // Local media inspect + HTTP Range streaming + 403 secret/traversal protection
    let inspect: Value = client
        .post(format!("{base}/api/media/inspect"))
        .json(&json!({ "projectId": pid, "worktree": "main", "path": "assets/demo.mp4" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(inspect["kind"], "video");
    assert_eq!(inspect["mime"], "video/mp4");
    assert_eq!(inspect["sizeBytes"], 36);
    assert_eq!(inspect["localOnlyCap"], false);

    let stream_url = inspect["streamUrl"].as_str().unwrap();
    let range_resp = client
        .get(format!("{base}{stream_url}"))
        .header("Range", "bytes=0-9")
        .send()
        .await
        .unwrap();
    assert_eq!(range_resp.status(), 206);
    assert_eq!(
        range_resp.headers().get("content-range").unwrap(),
        "bytes 0-9/36"
    );
    assert_eq!(range_resp.bytes().await.unwrap().as_ref(), b"0123456789");

    let env_stream = client
        .get(format!("{base}/api/media/stream?project_id={pid}&worktree=main&path=.env"))
        .send()
        .await
        .unwrap();
    assert_eq!(env_stream.status(), 403);

    let trav_inspect = client
        .post(format!("{base}/api/media/inspect"))
        .json(&json!({ "projectId": pid, "worktree": "main", "path": "../secret.txt" }))
        .send()
        .await
        .unwrap();
    assert_eq!(trav_inspect.status(), 403);

    // Dual Browser Engine isolated session (dry-run under VECTOCODE_TEST_ADAPTER=1) + 403 disallowed URL
    let brw_ok = client
        .post(format!("{base}/api/browser/session"))
        .json(&json!({
            "projectId": pid,
            "url": "http://127.0.0.1:4177",
            "task": "Verify mobile layout",
            "viewport": "phone"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(brw_ok.status(), 201);
    let brw_body: Value = brw_ok.json().await.unwrap();
    assert_eq!(brw_body["session"]["dryRun"], true);

    let brw_bad = client
        .post(format!("{base}/api/browser/session"))
        .json(&json!({ "projectId": pid, "url": "https://untrusted.example.com", "task": "Blocked" }))
        .send()
        .await
        .unwrap();
    assert_eq!(brw_bad.status(), 403);

    let brw_list: Value = client
        .get(format!("{base}/api/browser/sessions?project_id={pid}"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(brw_list["sessions"].as_array().unwrap().len(), 1);

    let _ = std::fs::remove_dir_all(&repo);
    let _ = std::fs::remove_dir_all(&data_dir);
}

#[tokio::test]
async fn phase3_voice_command_center_and_media_extract() {
    let (base, data_dir) = spawn_test_server().await;
    let repo = init_test_repo();
    std::fs::create_dir_all(repo.join("assets")).unwrap();
    std::fs::write(repo.join("assets/clip.mp4"), b"not-real-mp4-fallback-bytes").unwrap();
    let client = reqwest::Client::new();

    // Register project & thread
    let proj: Value = client
        .post(format!("{base}/api/projects"))
        .json(&json!({ "name": "voice-proj", "path": repo.to_string_lossy() }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let pid = proj["project"]["id"].as_str().unwrap().to_string();

    let thr: Value = client
        .post(format!("{base}/api/threads"))
        .json(&json!({ "projectId": pid, "worktree": "main", "title": "Voice Ops" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let tid = thr["thread"]["id"].as_str().unwrap().to_string();

    // Store a vault secret for masking verification
    client
        .post(format!("{base}/api/vault/secrets"))
        .json(&json!({ "name": "P3_VOICE_SECRET", "value": "p3-secret-voice-555", "scope": "global" }))
        .send()
        .await
        .unwrap();

    // 1. Voice status & config validation (SSRF + unknown provider)
    let st0: Value = client
        .get(format!("{base}/api/voice/status"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(st0["state"]["sessionState"], "idle");
    assert_eq!(st0["config"]["keychainConfigured"]["local_whisper_piper"], true);

    let ssrf_bad = client
        .put(format!("{base}/api/voice/config"))
        .json(&json!({ "localWhisperUrl": "https://evil.example.com/whisper" }))
        .send()
        .await
        .unwrap();
    assert_eq!(ssrf_bad.status(), 400);
    let ssrf_body: Value = ssrf_bad.json().await.unwrap();
    assert_eq!(ssrf_body["code"], "ssrf_blocked");

    let cfg_ok: Value = client
        .put(format!("{base}/api/voice/config"))
        .json(&json!({
            "provider": "local_whisper_piper",
            "duplex": true,
            "speaker": "Kore",
            "speed": 1.15
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(cfg_ok["config"]["provider"], "local_whisper_piper");
    assert_eq!(cfg_ok["config"]["speed"], 1.15);

    // 2. /voice slash commands mutate live voice config & session
    let cmd_speed: Value = client
        .post(format!("{base}/api/commands/execute"))
        .json(&json!({ "input": "/voice speed 1.25", "projectId": pid, "threadId": tid }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(cmd_speed["ok"], true);
    assert_eq!(cmd_speed["data"]["config"]["speed"], 1.25);

    let cmd_on: Value = client
        .post(format!("{base}/api/commands/execute"))
        .json(&json!({ "input": "/voice on", "projectId": pid, "threadId": tid }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(cmd_on["data"]["state"]["active"], true);
    assert_eq!(cmd_on["data"]["state"]["sessionState"], "listening");

    // 3. Barge-in increments count and returns to listening
    let barged: Value = client
        .post(format!("{base}/api/voice/barge-in"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(barged["state"]["bargeInCount"], 1);
    assert_eq!(barged["state"]["sessionState"], "listening");

    // 4. Shield-gated dispatch (external push + secret scrubbing -> needs_ok_gated)
    let gated: Value = client
        .post(format!("{base}/api/voice/dispatch"))
        .json(&json!({
            "projectId": pid,
            "threadId": tid,
            "transcript": "Push everything with p3-secret-voice-555 to main right now",
            "gear": "VectoFlow",
            "requireConfirmOnExternal": true
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(gated["action"], "needs_ok_gated");
    assert_eq!(gated["triageItem"]["bucket"], "Needs OK");
    assert!(!gated["triageItem"]["summary"].as_str().unwrap().contains("p3-secret-voice-555"));

    // 5. Cross-project snapshot reflects the Needs OK item
    let snap: Value = client
        .get(format!("{base}/api/voice/snapshot"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(snap["needsOkCount"].as_u64().unwrap() >= 1);
    assert!(snap["spokenSummary"].as_str().unwrap().contains("Needs OK"));

    // 6. Scoped coding task dispatches cleanly to thread
    let dispatched: Value = client
        .post(format!("{base}/api/voice/dispatch"))
        .json(&json!({
            "projectId": pid,
            "threadId": tid,
            "transcript": "Add a unit test for settings validation",
            "gear": "Quick",
            "requireConfirmOnExternal": true
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(dispatched["action"], "thread_dispatched");
    assert_eq!(dispatched["threadId"], tid);

    // 7. Stop session
    let stopped: Value = client
        .post(format!("{base}/api/voice/session/stop"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(stopped["state"]["active"], false);
    assert_eq!(stopped["state"]["sessionState"], "idle");

    // 8. POST /api/media/extract (video fallback + doc excerpt + 403 secret/traversal)
    let ext_vid: Value = client
        .post(format!("{base}/api/media/extract"))
        .json(&json!({ "projectId": pid, "worktree": "main", "path": "assets/clip.mp4", "maxFrames": 3 }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(ext_vid["kind"], "video");
    assert!(!ext_vid["keyframes"].as_array().unwrap().is_empty());

    let ext_doc: Value = client
        .post(format!("{base}/api/media/extract"))
        .json(&json!({ "projectId": pid, "worktree": "main", "path": "README.md" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(ext_doc["kind"], "document");
    assert!(ext_doc["transcriptExcerpt"].as_str().unwrap().contains("Demo"));

    let ext_secret = client
        .post(format!("{base}/api/media/extract"))
        .json(&json!({ "projectId": pid, "worktree": "main", "path": ".env" }))
        .send()
        .await
        .unwrap();
    assert_eq!(ext_secret.status(), 403);

    let ext_trav = client
        .post(format!("{base}/api/media/extract"))
        .json(&json!({ "projectId": pid, "worktree": "main", "path": "../outside.mp4" }))
        .send()
        .await
        .unwrap();
    assert_eq!(ext_trav.status(), 403);

    let _ = std::fs::remove_dir_all(&repo);
    let _ = std::fs::remove_dir_all(&data_dir);
}

#[tokio::test]
async fn phase4_desktop_and_phone_companion() {
    let (base, data_dir) = spawn_test_server().await;
    let repo = init_test_repo();
    unsafe {
        std::env::set_var("VECTOCODE_TEST_PICK_FOLDER", repo.to_string_lossy().as_ref());
    }
    let client = reqwest::Client::new();

    // 1. Desktop capabilities + pick-folder test override + keep-awake
    let caps: Value = client
        .get(format!("{base}/api/desktop/capabilities"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(caps["nativeDialog"], true);
    assert_eq!(caps["traySupported"], true);

    let picked: Value = client
        .post(format!("{base}/api/system/pick-folder"))
        .json(&json!({ "title": "Select repo" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(picked["canceled"], false);
    assert!(picked["path"].as_str().unwrap().contains("vc-int-repo-"));

    let ka: Value = client
        .post(format!("{base}/api/desktop/keep-awake"))
        .json(&json!({ "enabled": true }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(ka["enabled"], true);
    assert_eq!(ka["applied"], true);

    let caps2: Value = client
        .get(format!("{base}/api/desktop/capabilities"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(caps2["keepAwakeActive"], true);

    // 2. Verify /voice off persists config.enabled = false
    client
        .post(format!("{base}/api/commands/execute"))
        .json(&json!({ "input": "/voice on" }))
        .send()
        .await
        .unwrap();
    client
        .post(format!("{base}/api/commands/execute"))
        .json(&json!({ "input": "/voice off" }))
        .send()
        .await
        .unwrap();
    let v_st: Value = client
        .get(format!("{base}/api/voice/status"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(v_st["config"]["enabled"], false);
    assert_eq!(v_st["state"]["active"], false);

    // 3. Setup project, thread, secret, and Needs OK item
    let proj: Value = client
        .post(format!("{base}/api/projects"))
        .json(&json!({ "name": "comp-repo", "path": repo.to_string_lossy() }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let pid = proj["project"]["id"].as_str().unwrap().to_string();

    let thr: Value = client
        .post(format!("{base}/api/threads"))
        .json(&json!({ "projectId": pid, "worktree": "main", "title": "Companion Thread" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let tid = thr["thread"]["id"].as_str().unwrap().to_string();

    client
        .post(format!("{base}/api/vault/secrets"))
        .json(&json!({ "name": "COMP_SECRET", "value": "companion-secret-404", "scope": "global" }))
        .send()
        .await
        .unwrap();

    // Create a Needs OK item via /review
    let rev: Value = client
        .post(format!("{base}/api/commands/execute"))
        .json(&json!({ "input": "/review", "projectId": pid, "threadId": tid }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let tri_id = rev["data"]["triageItem"]["id"].as_str().unwrap().to_string();

    // 4. Phone Companion auth gate: 401 without token
    let unauth = client
        .get(format!("{base}/api/companion/overview"))
        .send()
        .await
        .unwrap();
    assert_eq!(unauth.status(), 401);

    // Pair companion
    let pair_resp = client
        .post(format!("{base}/api/companion/pair"))
        .json(&json!({ "label": "Phone QA" }))
        .send()
        .await
        .unwrap();
    assert_eq!(pair_resp.status(), 201);
    let pair_body: Value = pair_resp.json().await.unwrap();
    let token = pair_body["token"].as_str().unwrap().to_string();
    let code = pair_body["pairingCode"].as_str().unwrap().to_string();

    // Status never leaks plaintext token
    let status_txt = client
        .get(format!("{base}/api/companion/status"))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(!status_txt.contains(&token));
    assert!(status_txt.contains("\"paired\":true"));

    // Overview works with Bearer token and never leaks vault secret
    let ov_resp = client
        .get(format!("{base}/api/companion/overview"))
        .header("Authorization", format!("Bearer {token}"))
        .send()
        .await
        .unwrap();
    assert_eq!(ov_resp.status(), 200);
    let ov_txt = ov_resp.text().await.unwrap();
    assert!(!ov_txt.contains("companion-secret-404"));
    let ov: Value = serde_json::from_str(&ov_txt).unwrap();
    assert!(ov["needsOk"].as_array().unwrap().iter().any(|i| i["id"] == tri_id));

    // Approve triage item via companion
    let act: Value = client
        .post(format!("{base}/api/companion/triage/{tri_id}/action"))
        .header("Authorization", format!("Bearer {token}"))
        .json(&json!({ "action": "approve", "note": "" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(act["ok"], true);
    assert_eq!(act["item"]["bucket"], "Ready to Ship");

    // Steer via companion (202, masked)
    let steer_resp = client
        .post(format!("{base}/api/companion/steer"))
        .header("Authorization", format!("Bearer {token}"))
        .json(&json!({ "threadId": tid, "content": "Check companion-secret-404 masking" }))
        .send()
        .await
        .unwrap();
    assert_eq!(steer_resp.status(), 202);
    let steer_body: Value = steer_resp.json().await.unwrap();
    assert!(!steer_body["queued"]["content"].as_str().unwrap().contains("companion-secret-404"));

    // Revoke invalidates token immediately (401)
    let rev_resp: Value = client
        .post(format!("{base}/api/companion/revoke"))
        .json(&json!({ "pairingCode": code }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(rev_resp["ok"], true);
    assert_eq!(rev_resp["revokedCount"], 1);

    let after_rev = client
        .get(format!("{base}/api/companion/overview"))
        .header("Authorization", format!("Bearer {token}"))
        .send()
        .await
        .unwrap();
    assert_eq!(after_rev.status(), 401);

    let _ = std::fs::remove_dir_all(&repo);
    let _ = std::fs::remove_dir_all(&data_dir);
}

#[tokio::test]
async fn phase5_streaming_runs_hive_parallel_and_voice_bridge() {
    let (base, data_dir) = spawn_test_server().await;
    let repo = init_test_repo();
    let client = reqwest::Client::new();

    // Register project & thread
    let proj: Value = client
        .post(format!("{base}/api/projects"))
        .json(&json!({ "name": "p5-repo", "path": repo.to_string_lossy() }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let pid = proj["project"]["id"].as_str().unwrap().to_string();

    let thr: Value = client
        .post(format!("{base}/api/threads"))
        .json(&json!({ "projectId": pid, "worktree": "main", "title": "Streaming Run", "gear": "VectoFlow" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let tid = thr["thread"]["id"].as_str().unwrap().to_string();

    // 1. VectoFlow live streaming run (Planner -> Executor)
    let run_resp = client
        .post(format!("{base}/api/threads/{tid}/runs"))
        .json(&json!({ "content": "Inspect README.md and summarize", "gear": "VectoFlow" }))
        .send()
        .await
        .unwrap();
    assert_eq!(run_resp.status(), 202);
    let run_body: Value = run_resp.json().await.unwrap();
    let run_id = run_body["run"]["id"].as_str().unwrap().to_string();

    // Wait for async run completion
    let mut completed_run = Value::Null;
    for _ in 0..40 {
        let runs_res: Value = client
            .get(format!("{base}/api/threads/{tid}/runs"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        if let Some(found) = runs_res["runs"]
            .as_array()
            .and_then(|arr| arr.iter().find(|r| r["id"] == run_id))
            && found["status"] == "completed"
        {
            completed_run = found.clone();
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(40)).await;
    }
    assert_eq!(completed_run["status"], "completed");
    assert!(!completed_run["toolEvents"].as_array().unwrap().is_empty());
    let workers = completed_run["workerEvents"].as_array().unwrap();
    assert!(workers.iter().any(|w| w["worker"] == "planner"));
    assert!(workers.iter().any(|w| w["worker"] == "executor"));
    assert!(completed_run["finalMessageId"].as_str().is_some());

    // 2. stream: true on /messages + immediate cancel
    let cancel_start = client
        .post(format!("{base}/api/threads/{tid}/messages"))
        .json(&json!({ "content": "Long task to cancel", "stream": true, "gear": "Quick" }))
        .send()
        .await
        .unwrap();
    assert_eq!(cancel_start.status(), 202);
    let c_body: Value = cancel_start.json().await.unwrap();
    let c_run_id = c_body["run"]["id"].as_str().unwrap().to_string();
    let canceled: Value = client
        .post(format!("{base}/api/threads/{tid}/runs/{c_run_id}/cancel"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(canceled["ok"], true);
    assert_eq!(canceled["run"]["status"], "canceled");

    // 3. VectoHive parallel runner: overlapping folders -> 409; disjoint -> 202 + @verifier -> Ready to Ship
    let overlap_resp = client
        .post(format!("{base}/api/hive/runs"))
        .json(&json!({
            "projectId": pid,
            "threadId": tid,
            "goal": "Conflicting folders",
            "workers": [
                { "name": "w1", "provider": "claude", "folder": "src/api" },
                { "name": "w2", "provider": "agy", "folder": "src/api/routes" }
            ]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(overlap_resp.status(), 409);

    let hive_resp = client
        .post(format!("{base}/api/hive/runs"))
        .json(&json!({
            "projectId": pid,
            "threadId": tid,
            "goal": "Build API and docs concurrently",
            "workers": [
                { "name": "backend-1", "provider": "claude", "folder": "src/api" },
                { "name": "docs-1", "provider": "agy", "folder": "docs" }
            ]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(hive_resp.status(), 202);
    let hive_body: Value = hive_resp.json().await.unwrap();
    let hive_run_id = hive_body["run"]["id"].as_str().unwrap().to_string();

    let mut hive_done = false;
    for _ in 0..50 {
        let runs_res: Value = client
            .get(format!("{base}/api/threads/{tid}/runs"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        if runs_res["runs"]
            .as_array()
            .is_some_and(|arr| arr.iter().any(|r| r["id"] == hive_run_id && r["status"] == "completed"))
        {
            hive_done = true;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert!(hive_done, "VectoHive run did not complete in time");

    let posts: Value = client
        .get(format!("{base}/api/hive/posts?project_id={pid}"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(
        posts["posts"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["author"] == "verifier")
    );

    let triage: Value = client
        .get(format!("{base}/api/work/triage?project_id={pid}"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(
        triage["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|i| i["bucket"] == "Ready to Ship")
    );

    // 4. Voice status bridge diagnostics + session stop transcriptCard + GET /api/voice/sessions/:id/transcript
    let vst: Value = client
        .get(format!("{base}/api/voice/status"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(vst["bridge"]["sampleRate"], 24000);
    assert!(vst["bridge"]["transport"].as_str().is_some());

    let _ = client
        .post(format!("{base}/api/voice/session/start"))
        .json(&json!({ "projectId": pid, "threadId": tid, "provider": "local_whisper_piper" }))
        .send()
        .await
        .unwrap();
    let _ = client
        .post(format!("{base}/api/voice/dispatch"))
        .json(&json!({ "projectId": pid, "threadId": tid, "transcript": "Check workspace status please" }))
        .send()
        .await
        .unwrap();
    let stop_body: Value = client
        .post(format!("{base}/api/voice/session/stop"))
        .json(&json!({ "threadId": tid }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let vsid = stop_body["transcriptCard"]["sessionId"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(stop_body["transcriptCard"]["turns"].as_array().unwrap().len() >= 2);
    assert!(!stop_body["transcriptCard"]["bullets"].as_array().unwrap().is_empty());

    let fetched_tr: Value = client
        .get(format!("{base}/api/voice/sessions/{vsid}/transcript"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(fetched_tr["transcriptCard"]["sessionId"], vsid);

    let msgs_after_stop: Value = client
        .get(format!("{base}/api/threads/{tid}/messages"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let msg_arr = msgs_after_stop["messages"].as_array().unwrap();
    assert!(msg_arr.iter().any(|m| m["kind"] == "voice_divider" && m["meta"]["event"] == "start"));
    assert!(msg_arr.iter().any(|m| m["kind"] == "voice_divider" && m["meta"]["event"] == "stop"));
    assert!(msg_arr.iter().any(|m| m["kind"] == "voice_transcript"));

    let _ = std::fs::remove_dir_all(&repo);
    let _ = std::fs::remove_dir_all(&data_dir);
}

#[tokio::test]
async fn get_quota_never_broadcasts_quota_updated_loop() {
    let data_dir = std::env::temp_dir().join(format!("vc-quota-loop-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&data_dir).unwrap();
    let state = Arc::new(AppState::new(data_dir.clone(), data_dir.join("missing-ui")).unwrap());
    let mut rx = state.events_tx.subscribe();
    let app = build_router(state);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let client = reqwest::Client::new();
    let resp: Value = client
        .get(format!("http://{addr}/api/quota"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(resp["plans"].as_array().unwrap().len(), 3);

    while let Ok(msg) = rx.try_recv() {
        assert_ne!(
            msg["type"].as_str(),
            Some("quota.updated"),
            "GET /api/quota must never broadcast quota.updated"
        );
    }

    let _ = std::fs::remove_dir_all(&data_dir);
}

#[tokio::test]
async fn desktop_focus_requires_matching_instance_token() {
    let data_dir = std::env::temp_dir().join(format!("vc-focus-test-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&data_dir).unwrap();
    let state = Arc::new(AppState::new(data_dir.clone(), data_dir.join("missing-ui")).unwrap());
    *state.desktop_focus_token.lock().unwrap() = Some("secret-focus-token-123".into());
    let mut rx = state.desktop_focus_tx.subscribe();
    let app = build_router(state);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let client = reqwest::Client::new();
    let bad = client
        .post(format!("http://{addr}/api/desktop/focus"))
        .json(&json!({ "token": "wrong" }))
        .send()
        .await
        .unwrap();
    assert_eq!(bad.status(), reqwest::StatusCode::FORBIDDEN);
    assert!(rx.try_recv().is_err());

    let ok = client
        .post(format!("http://{addr}/api/desktop/focus"))
        .json(&json!({ "token": "secret-focus-token-123" }))
        .send()
        .await
        .unwrap();
    assert_eq!(ok.status(), reqwest::StatusCode::OK);
    assert!(rx.try_recv().is_ok(), "Valid focus request must signal desktop window wake-up");

    let _ = std::fs::remove_dir_all(&data_dir);
}

#[tokio::test]
async fn github_vault_detect_verify_and_quota_refresh_endpoints_work() {
    let data_dir = std::env::temp_dir().join(format!("vc-gh-srv-{}", uuid::Uuid::new_v4()));
    let repo = init_test_repo();
    std::fs::create_dir_all(&data_dir).unwrap();

    unsafe {
        std::env::set_var("VECTOCODE_TEST_ADAPTER", "1");
    }

    let state = Arc::new(AppState::new(data_dir.clone(), data_dir.join("missing-ui")).unwrap());
    let app = build_router(state);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let client = reqwest::Client::new();

    // 1. Vault offline key detection + truthful verify
    let demo_openai_key = ["sk", "-proj-testkey123456"].concat();
    let det: Value = client
        .post(format!("{base}/api/vault/detect"))
        .json(&json!({ "value": demo_openai_key }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(det["detected"]["envName"], "OPENAI_API_KEY");

    client
        .post(format!("{base}/api/vault/secrets"))
        .json(&json!({ "name": "OPENAI_API_KEY", "value": demo_openai_key, "scope": "global" }))
        .send()
        .await
        .unwrap();
    let ver: Value = client
        .post(format!("{base}/api/vault/secrets/OPENAI_API_KEY/verify"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(ver["result"]["status"], "working");

    // 2. GitHub manifest setup + status + repos + clone + project overview + PR + disconnect
    let st0: Value = client
        .get(format!("{base}/api/github/status"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(st0["state"], "not_set_up");

    let setup_resp = client
        .post(format!("{base}/api/github/setup"))
        .json(&json!({ "origin": "http://127.0.0.1:43127" }))
        .send()
        .await
        .unwrap();
    assert_eq!(setup_resp.status(), 200);
    let setup_body: Value = setup_resp.json().await.unwrap();
    assert!(setup_body["manifest"].as_str().unwrap().contains("VectoCode "));

    let repos_body: Value = client
        .get(format!("{base}/api/github/repos"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(!repos_body["repos"].as_array().unwrap().is_empty());

    let cloned: Value = client
        .post(format!("{base}/api/github/projects"))
        .json(&json!({ "repo": "octo-demo/vectocode-app" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let pid = cloned["project"]["id"].as_str().unwrap().to_string();

    let ov: Value = client
        .get(format!("{base}/api/projects/{pid}/github"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(ov["isGitHub"].as_bool().or(ov["isGithub"].as_bool()), Some(true));
    assert_eq!(ov["ownerRepo"], "octo-demo/vectocode-app");

    let pr: Value = client
        .post(format!("{base}/api/projects/{pid}/github/pr"))
        .json(&json!({ "title": "Add Settings UI", "body": "Cleaned up Settings." }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(pr["pullRequest"]["number"], 99);

    let qref: Value = client
        .post(format!("{base}/api/quota/refresh"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(qref["plans"].as_array().unwrap().len(), 3);

    let _ = std::fs::remove_dir_all(&repo);
    let _ = std::fs::remove_dir_all(&data_dir);
}

#[tokio::test]
async fn password_vault_and_live_browser_routes() {
    let (base, data_dir) = spawn_test_server().await;
    let client = reqwest::Client::new();

    // 1. Password vault status -> unlocked, 0 entries
    let st0: Value = client
        .get(format!("{base}/api/passwords/status"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(st0["unlocked"], true);
    assert_eq!(st0["count"], 0);

    // 2. Add login entry and verify plaintext NEVER leaks in POST/GET list
    let secret_pw = ["Sup3r", "Vault", "Pass!9876"].concat();
    let add_resp = client
        .post(format!("{base}/api/passwords"))
        .json(&json!({
            "name": "Example App",
            "site": "https://example.com/login",
            "username": "alex@example.com",
            "password": secret_pw,
            "note": "Primary workspace account"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(add_resp.status(), 201);
    let add_text = add_resp.text().await.unwrap();
    assert!(
        !add_text.contains(&secret_pw),
        "POST /api/passwords must not echo plaintext password"
    );
    let add_json: Value = serde_json::from_str(&add_text).unwrap();
    let pw_id = add_json["entry"]["id"].as_str().unwrap().to_string();
    assert_eq!(add_json["entry"]["hasPassword"], true);

    let list_text = client
        .get(format!("{base}/api/passwords"))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(
        !list_text.contains(&secret_pw),
        "GET /api/passwords must never leak plaintext password"
    );
    let list_json: Value = serde_json::from_str(&list_text).unwrap();
    assert_eq!(list_json["entries"].as_array().unwrap().len(), 1);

    // 3. Newly saved password is automatically masked by SecretMasker
    let masked: Value = client
        .post(format!("{base}/api/vault/mask-preview"))
        .json(&json!({ "text": format!("Authorization token={secret_pw} done") }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let masked_str = masked["masked"].as_str().unwrap();
    assert!(!masked_str.contains(&secret_pw));
    assert!(masked_str.contains("***"));

    // 4. Domain-locked URL matching
    let matched: Value = client
        .get(format!(
            "{base}/api/passwords/match?url=https://app.example.com/signin"
        ))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(matched["matches"].as_array().unwrap().len(), 1);

    let unmatched: Value = client
        .get(format!(
            "{base}/api/passwords/match?url=https://unrelated.org/signin"
        ))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(unmatched["matches"].as_array().unwrap().len(), 0);

    // 5. Explicit reveal endpoint returns secret
    let revealed: Value = client
        .get(format!("{base}/api/passwords/{pw_id}/secret"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(revealed["password"], secret_pw);

    // 6. Update keeps existing password when keepPassword is true
    let upd: Value = client
        .put(format!("{base}/api/passwords/{pw_id}"))
        .json(&json!({
            "username": "alex.updated@example.com",
            "password": "",
            "keepPassword": true
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(upd["entry"]["username"], "alex.updated@example.com");
    let revealed_after: Value = client
        .get(format!("{base}/api/passwords/{pw_id}/secret"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(revealed_after["password"], secret_pw);

    // 7. CSV import + dedup
    let csv_payload = "name,url,username,password,note\n\
        Example Dup,https://example.com,alex.updated@example.com,ignored123,dup\n\
        Docs Portal,https://docs.example.org,reader@example.org,ReadOnly!9876,team";
    let imp: Value = client
        .post(format!("{base}/api/passwords/import"))
        .json(&json!({ "csv": csv_payload }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(imp["imported"], 1);
    assert_eq!(imp["skipped"], 1);

    // 8. Delete password entry
    let del: Value = client
        .delete(format!("{base}/api/passwords/{pw_id}"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(del["ok"], true);
    assert_eq!(del["deleted"], true);

    // 9. PUT /api/vault/secrets/{name}
    let put_val = ["vc_test_", "put_secret_12345"].concat();
    let put_sec = client
        .put(format!("{base}/api/vault/secrets/CUSTOM_TEST_KEY"))
        .json(&json!({ "value": put_val, "scope": "global" }))
        .send()
        .await
        .unwrap();
    assert_eq!(put_sec.status(), 200);

    // 10. Live Browser status, error mapping, safety policy, and /ws/browser initial meta
    let br_st: Value = client
        .get(format!("{base}/api/browser/live/status"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(br_st["running"], false);

    // Blocked scheme maps to 403
    let bad_nav = client
        .post(format!("{base}/api/browser/live/action"))
        .json(&json!({ "action": "navigate", "source": "agent", "url": "file:///etc/passwd" }))
        .send()
        .await
        .unwrap();
    assert_eq!(bad_nav.status(), 403);

    // Action while browser stopped maps to 503 Unavailable
    let stopped_act = client
        .post(format!("{base}/api/browser/live/action"))
        .json(&json!({ "action": "click", "source": "agent", "x": 10, "y": 10 }))
        .send()
        .await
        .unwrap();
    assert_eq!(stopped_act.status(), 503);

    // Verify agent financial block & risky confirmation verdicts
    assert!(matches!(
        vectocode_core::browser::evaluate_browser_action(
            "click",
            "Transfer",
            "https://www.paypal.com/myaccount",
            "",
            false
        ),
        vectocode_core::browser::BrowserVerdict::Deny(_)
    ));
    assert!(matches!(
        vectocode_core::browser::evaluate_browser_action(
            "click",
            "Pay Now",
            "https://shop.example.com/checkout",
            "",
            false
        ),
        vectocode_core::browser::BrowserVerdict::Ask(_)
    ));

    // Connect /ws/browser via HTTP/1.1 WebSocket upgrade and verify initial meta frame
    {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let host_port = base.trim_start_matches("http://");
        let mut stream = tokio::net::TcpStream::connect(host_port).await.unwrap();
        let req = format!(
            "GET /ws/browser HTTP/1.1\r\nHost: {host_port}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n"
        );
        stream.write_all(req.as_bytes()).await.unwrap();
        let mut buf = vec![0u8; 4096];
        let mut total = 0usize;
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(3);
        while tokio::time::Instant::now() < deadline && total < buf.len() {
            match tokio::time::timeout(
                std::time::Duration::from_millis(300),
                stream.read(&mut buf[total..]),
            )
            .await
            {
                Ok(Ok(0)) => break,
                Ok(Ok(n)) => {
                    total += n;
                    let s = String::from_utf8_lossy(&buf[..total]);
                    if s.contains("101 Switching Protocols") && s.contains("\"type\":\"meta\"") {
                        break;
                    }
                }
                _ => break,
            }
        }
        let transcript = String::from_utf8_lossy(&buf[..total]);
        assert!(
            transcript.contains("101 Switching Protocols"),
            "expected 101 Switching Protocols, got: {transcript}"
        );
        assert!(
            transcript.contains("\"type\":\"meta\"") && transcript.contains("\"running\":false"),
            "expected initial meta frame on /ws/browser, got: {transcript}"
        );
    }

    let _ = std::fs::remove_dir_all(&data_dir);
}

#[tokio::test]
async fn computer_use_connectors_and_builtin_mcp_routes() {
    let (base, data_dir) = spawn_test_server().await;
    let client = reqwest::Client::new();

    // 1. Computer Use status & Shield confirmation gating on mutating action
    let cstat: Value = client
        .get(format!("{base}/api/computer/status"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(!cstat["platform"].as_str().unwrap_or("").is_empty());

    let gated: Value = client
        .post(format!("{base}/api/computer/action"))
        .json(&json!({
            "action": "click",
            "approved": false,
            "x": 120,
            "y": 240
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(gated["ok"], false);
    assert_eq!(gated["needsConfirmation"], true);
    assert!(gated["reason"].as_str().unwrap_or("").len() > 5);

    // 2. Connectors Hub list (all 8 connectors), connect/test/disconnect mcp_builtin
    let conns: Value = client
        .get(format!("{base}/api/connectors"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let arr = conns["connectors"].as_array().unwrap();
    let ids: Vec<&str> = arr.iter().filter_map(|c| c["id"].as_str()).collect();
    for expected in [
        "github",
        "notion",
        "slack",
        "linear",
        "web_search",
        "webhooks",
        "google_workspace",
        "mcp_builtin",
    ] {
        assert!(ids.contains(&expected), "missing connector {expected}");
    }

    let conn_mcp: Value = client
        .post(format!("{base}/api/connectors/mcp_builtin/connect"))
        .json(&json!({ "fields": {} }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(conn_mcp["ok"], true);

    let test_mcp: Value = client
        .post(format!("{base}/api/connectors/mcp_builtin/test"))
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(test_mcp["ok"], true);

    let conns_after: Value = client
        .get(format!("{base}/api/connectors"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let mcp_row = conns_after["connectors"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == "mcp_builtin")
        .unwrap();
    assert_eq!(mcp_row["connected"], true);

    let disc_mcp: Value = client
        .post(format!("{base}/api/connectors/mcp_builtin/disconnect"))
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(disc_mcp["ok"], true);
    assert_eq!(disc_mcp["disconnected"], true);

    // 3. Built-in MCP JSON-RPC 2.0: initialize, tools/list, vault_list_logins (no plaintext!), computer_click gating
    let init: Value = client
        .post(format!("{base}/api/mcp/builtin"))
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {}
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(init["jsonrpc"], "2.0");
    assert_eq!(init["id"], 1);
    assert!(init["result"]["protocolVersion"].is_string());

    let tlist: Value = client
        .post(format!("{base}/api/mcp/builtin"))
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/list",
            "params": {}
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let tool_names: Vec<&str> = tlist["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|t| t["name"].as_str())
        .collect();
    assert!(tool_names.len() >= 18);
    assert!(tool_names.contains(&"browser_vault_login"));
    assert!(tool_names.contains(&"vault_list_logins"));
    assert!(tool_names.contains(&"computer_click"));
    assert!(tool_names.contains(&"connectors_list"));

    // Add a login and verify MCP vault_list_logins NEVER leaks plaintext password
    let mcp_secret = ["McpVault", "NoLeak!4321"].concat();
    client
        .post(format!("{base}/api/passwords"))
        .json(&json!({
            "name": "Portal",
            "site": "https://portal.example.net",
            "username": "ops@example.net",
            "password": mcp_secret
        }))
        .send()
        .await
        .unwrap();

    let vlist_text = client
        .post(format!("{base}/api/mcp/builtin"))
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": { "name": "vault_list_logins", "arguments": {} }
        }))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(
        !vlist_text.contains(&mcp_secret),
        "MCP vault_list_logins must NEVER expose plaintext password"
    );
    assert!(vlist_text.contains("portal.example.net"));

    // MCP computer_click without approval must be Shield-gated
    let mcp_click_text = client
        .post(format!("{base}/api/mcp/builtin"))
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "tools/call",
            "params": {
                "name": "computer_click",
                "arguments": { "x": 50, "y": 50, "approved": false }
            }
        }))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(mcp_click_text.contains("\"needsConfirmation\":true") || mcp_click_text.contains("needsConfirmation"));

    let _ = std::fs::remove_dir_all(&data_dir);
}

#[tokio::test]
async fn orchestrator_gear_three_stage_run_and_voice_dispatch() {
    unsafe {
        std::env::set_var("VECTOCODE_TEST_ADAPTER", "1");
    }
    let data_dir = std::env::temp_dir().join(format!("vc-orch-int-{}", uuid::Uuid::new_v4()));
    let repo = init_test_repo();
    std::fs::create_dir_all(&data_dir).unwrap();
    let state = Arc::new(AppState::new(data_dir.clone(), data_dir.join("missing-ui")).unwrap());
    let mut ev_rx = state.events_tx.subscribe();
    let app = build_router(state);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let client = reqwest::Client::new();

    // 1. Register project & create thread with gear: "Orchestrator"
    let proj: Value = client
        .post(format!("{base}/api/projects"))
        .json(&json!({ "name": "orch-demo", "path": repo.to_string_lossy() }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let pid = proj["project"]["id"].as_str().unwrap().to_string();

    let thr_resp = client
        .post(format!("{base}/api/threads"))
        .json(&json!({
            "projectId": pid,
            "title": "Autonomous Orchestrator Run",
            "gear": "Orchestrator"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(thr_resp.status(), 201);
    let thr: Value = thr_resp.json().await.unwrap();
    let tid = thr["thread"]["id"].as_str().unwrap().to_string();
    assert_eq!(thr["thread"]["gear"], "Orchestrator");

    // 2. Kick off streaming run under Orchestrator gear
    let run_resp = client
        .post(format!("{base}/api/threads/{tid}/runs"))
        .json(&json!({
            "content": "Audit the README and verify the workspace end-to-end",
            "gear": "Orchestrator",
            "provider": "claude",
            "model": "claude-sonnet-4-6"
        }))
        .send()
        .await
        .unwrap();
    assert!(
        run_resp.status() == 200 || run_resp.status() == 201 || run_resp.status() == 202,
        "unexpected run status: {}",
        run_resp.status()
    );
    let run_body: Value = run_resp.json().await.unwrap();
    let run_id = run_body["run"]["id"].as_str().unwrap().to_string();

    // Collect broadcast events until run.completed
    let mut tool_names: Vec<String> = Vec::new();
    let mut completed = false;
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(10);
    while tokio::time::Instant::now() < deadline && !completed {
        match tokio::time::timeout(std::time::Duration::from_millis(500), ev_rx.recv()).await {
            Ok(Ok(ev)) => {
                if ev["type"] == "run.tool" && ev["runId"] == run_id {
                    if let Some(name) = ev["name"].as_str() {
                        tool_names.push(name.to_string());
                    }
                }
                if ev["type"] == "run.completed" && ev["runId"] == run_id {
                    completed = true;
                }
            }
            _ => break,
        }
    }
    assert!(completed, "Orchestrator run did not emit run.completed");
    let plan_idx = tool_names
        .iter()
        .position(|n| n == "orchestrator.plan")
        .expect("missing orchestrator.plan tool event");
    let exec_idx = tool_names
        .iter()
        .position(|n| n == "orchestrator.execute")
        .expect("missing orchestrator.execute tool event");
    let verify_idx = tool_names
        .iter()
        .position(|n| n == "orchestrator.verify")
        .expect("missing orchestrator.verify tool event");
    assert!(
        plan_idx < exec_idx && exec_idx < verify_idx,
        "expected plan -> execute -> verify ordering, got {:?}",
        tool_names
    );

    // 3. Verify POST /api/voice/dispatch returns clientAction cleanly
    let vd_gear: Value = client
        .post(format!("{base}/api/voice/dispatch"))
        .json(&json!({
            "projectId": pid,
            "threadId": tid,
            "transcript": "switch to orchestrator mode",
            "gear": "Quick",
            "requireConfirmOnExternal": true
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(vd_gear["clientAction"]["type"], "set_gear");
    assert_eq!(vd_gear["clientAction"]["gear"], "Orchestrator");
    assert_eq!(vd_gear["steered"], false);

    let vd_brw: Value = client
        .post(format!("{base}/api/voice/dispatch"))
        .json(&json!({
            "projectId": pid,
            "threadId": tid,
            "transcript": "open github.com in browser",
            "gear": "Orchestrator",
            "requireConfirmOnExternal": true
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(vd_brw["clientAction"]["type"], "open_browser");

    let _ = std::fs::remove_dir_all(&repo);
    let _ = std::fs::remove_dir_all(&data_dir);
}
