use crate::*;

async fn spawn_test_server() -> (PathBuf, Arc<AppState>, String, tokio::task::JoinHandle<()>) {
    // Safe in unit tests run with --test-threads=1
    unsafe {
        std::env::set_var("VECTOCODE_TEST_ADAPTER", "1");
    }
    let dir = std::env::temp_dir().join(format!("vc-srv-unit-{}", uuid::Uuid::new_v4()));
    let ui_dir = dir.join("ui-dist");
    std::fs::create_dir_all(&ui_dir).expect("create temp ui dir");
    let state = Arc::new(AppState::new(dir.clone(), ui_dir).expect("AppState::new"));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind loopback");
    let addr = listener.local_addr().expect("local_addr");
    let app = build_router(state.clone());
    let handle = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (dir, state, format!("http://{addr}"), handle)
}

#[tokio::test]
async fn project_free_endpoints_accept_null_default_and_infer_provider() {
    let (dir, state, base, server_handle) = spawn_test_server().await;
    let client = reqwest::Client::new();

    // 1. Create a project-free thread with an agy model and explicit null projectId.
    let res = client
        .post(format!("{base}/api/threads"))
        .json(&json!({
            "projectId": null,
            "title": "General chat",
            "model": "agy:claude-opus-4-6"
        }))
        .send()
        .await
        .expect("POST /api/threads");
    assert_eq!(res.status(), StatusCode::CREATED);
    let body: Value = res.json().await.expect("thread json");
    assert_eq!(body["thread"]["projectId"], Value::Null);
    let tid = body["thread"]["id"]
        .as_str()
        .expect("thread id")
        .to_string();
    let thread_provider: String = state
        .db
        .with(|c| {
            Ok(c.query_row(
                "SELECT provider FROM threads WHERE id = ?1",
                rusqlite::params![tid],
                |r| r.get(0),
            )?)
        })
        .expect("thread provider row");
    assert_eq!(thread_provider, "agy");

    // 2. Listing all threads or filtering by project_id=default returns the thread with projectId: null.
    let list_all: Value = client
        .get(format!("{base}/api/threads"))
        .send()
        .await
        .expect("GET /api/threads")
        .json()
        .await
        .expect("threads json");
    let found_all = list_all["threads"]
        .as_array()
        .expect("threads array")
        .iter()
        .find(|t| t["id"] == tid)
        .expect("created thread in GET /api/threads");
    assert_eq!(found_all["projectId"], Value::Null);

    let list_default: Value = client
        .get(format!("{base}/api/threads?project_id=default"))
        .send()
        .await
        .expect("GET /api/threads?project_id=default")
        .json()
        .await
        .expect("default threads json");
    assert!(
        list_default["threads"]
            .as_array()
            .expect("default threads array")
            .iter()
            .any(|t| t["id"] == tid && t["projectId"] == Value::Null),
        "expected project_id=default filter to include null-project thread"
    );

    // 3. Sending a message on a project-free thread uses <data_dir>/general and infers provider from model.
    let msg_res = client
        .post(format!("{base}/api/threads/{tid}/messages"))
        .json(&json!({
            "content": "hello general workspace",
            "model": "codex:gpt-5.3-codex"
        }))
        .send()
        .await
        .expect("POST /api/threads/{id}/messages");
    assert!(
        msg_res.status().is_success(),
        "post_thread_message failed: {}",
        msg_res.status()
    );
    let msg_body: Value = msg_res.json().await.expect("message response json");
    assert!(
        msg_body["assistantMessage"]["content"]
            .as_str()
            .unwrap_or("")
            .contains("codex:gpt-5.3-codex"),
        "expected assistant reply to echo inferred model: {msg_body}"
    );
    assert!(
        dir.join("general").is_dir(),
        "expected general workspace directory under data_dir"
    );

    let run_res = client
        .post(format!("{base}/api/threads/{tid}/runs"))
        .json(&json!({
            "content": "run general workspace",
            "model": "codex:gpt-5.3-codex"
        }))
        .send()
        .await
        .expect("POST /api/threads/{id}/runs");
    assert!(
        run_res.status().is_success(),
        "post_thread_run failed: {}",
        run_res.status()
    );
    let run_provider: String = state
        .db
        .with(|c| {
            Ok(c.query_row(
                "SELECT provider FROM runs WHERE thread_id = ?1 ORDER BY started_at DESC LIMIT 1",
                rusqlite::params![tid],
                |r| r.get(0),
            )?)
        })
        .expect("run row inserted for thread run");
    assert_eq!(run_provider, "codex");
    tokio::time::sleep(std::time::Duration::from_millis(80)).await;

    // 4. Project-free /api/mentions returns default threads and built-in helper agents.
    let mentions_body: Value = client
        .get(format!("{base}/api/mentions"))
        .send()
        .await
        .expect("GET /api/mentions")
        .json()
        .await
        .expect("mentions json");
    let mentions_str = mentions_body["mentions"].to_string();
    assert!(
        mentions_str.contains("claude") && mentions_str.contains("General chat"),
        "expected built-in helpers and general thread in mentions: {mentions_str}"
    );

    // 5. All other project-scoped endpoints accept projectId: null cleanly.
    let art_res = client
        .post(format!("{base}/api/artifacts"))
        .json(&json!({
            "projectId": null,
            "threadId": tid,
            "title": "General Artifact",
            "kind": "markdown",
            "content": "# General"
        }))
        .send()
        .await
        .expect("POST /api/artifacts");
    assert!(art_res.status().is_success());
    let art_body: Value = art_res.json().await.expect("artifact json");
    let aid = art_body["artifact"]["id"]
        .as_str()
        .expect("artifact id")
        .to_string();

    let rev_res = client
        .post(format!("{base}/api/review/comments"))
        .json(&json!({
            "projectId": null,
            "threadId": null,
            "targetKind": "artifact_pin",
            "artifactId": aid,
            "xPct": 25.0,
            "yPct": 50.0,
            "body": "Looks good"
        }))
        .send()
        .await
        .expect("POST /api/review/comments");
    assert!(rev_res.status().is_success());

    let hive_res = client
        .post(format!("{base}/api/hive/posts"))
        .json(&json!({
            "projectId": null,
            "threadId": null,
            "author": "user",
            "body": "General hive note"
        }))
        .send()
        .await
        .expect("POST /api/hive/posts");
    assert!(hive_res.status().is_success());

    let lease_res = client
        .post(format!("{base}/api/hive/leases"))
        .json(&json!({
            "projectId": null,
            "owner": "worker-1",
            "pathPrefix": "notes/"
        }))
        .send()
        .await
        .expect("POST /api/hive/leases");
    assert!(lease_res.status().is_success());

    let mem_res = client
        .put(format!("{base}/api/extensions/memory"))
        .json(&json!({
            "projectId": null,
            "content": "Project-free memory note"
        }))
        .send()
        .await
        .expect("PUT /api/extensions/memory");
    assert!(mem_res.status().is_success());

    let browser_res = client
        .post(format!("{base}/api/browser/session"))
        .json(&json!({
            "projectId": null,
            "url": "http://127.0.0.1:4173",
            "task": "Verify preview"
        }))
        .send()
        .await
        .expect("POST /api/browser/session");
    assert!(browser_res.status().is_success());

    server_handle.abort();
    let _ = std::fs::remove_dir_all(&dir);
}



#[tokio::test]
async fn computer_action_reads_shield_mode_setting() {
    let (dir, _state, base, server_handle) = spawn_test_server().await;
    let client = reqwest::Client::new();

    // Default shieldMode ("Balanced") requires confirmation before action validation.
    let balanced_res = client
        .post(format!("{base}/api/computer/action"))
        .json(&json!({ "action": "click" }))
        .send()
        .await
        .expect("POST /api/computer/action (Balanced)");
    assert_eq!(balanced_res.status(), StatusCode::OK);
    let balanced_body: Value = balanced_res.json().await.expect("balanced json");
    assert_eq!(balanced_body["ok"], false);
    assert_eq!(balanced_body["needsConfirmation"], true);

    // Switching global shieldMode to "Full Auto" must bypass Shield confirmation
    // (and hit missing-coordinate validation rather than returning needsConfirmation: true).
    let put_res = client
        .put(format!("{base}/api/settings/global"))
        .json(&json!({ "values": { "shieldMode": "Full Auto" } }))
        .send()
        .await
        .expect("PUT /api/settings/global");
    assert!(put_res.status().is_success());

    let auto_res = client
        .post(format!("{base}/api/computer/action"))
        .json(&json!({ "action": "click" }))
        .send()
        .await
        .expect("POST /api/computer/action (Full Auto)");
    assert_eq!(auto_res.status(), StatusCode::BAD_REQUEST);
    let auto_body: Value = auto_res.json().await.expect("full auto error json");
    assert_eq!(auto_body["code"], "computer_action_failed");

    server_handle.abort();
    let _ = std::fs::remove_dir_all(&dir);
}



#[tokio::test]
async fn connector_access_roundtrip_respects_chat_model_plan_and_fingerprint() {
    let (dir, _state, base, server_handle) = spawn_test_server().await;
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let access = format!("{base}/api/extensions/access");
    let custom = format!("{access}/custom");
    let body = json!({
        "name":"Blender", "scope":"global",
        "config":{"command":"fixture-inert","args":["never-run"]}
    });
    let created: Value = client
        .post(&custom)
        .json(&body)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(created["id"], "global:Blender");
    assert_eq!(
        client
            .post(&custom)
            .json(&body)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::BAD_REQUEST
    );
    let target = format!("{access}?model=codex:fixture");
    let first: Value = client
        .get(&target)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let entry = &first["entries"][0];
    assert_eq!(entry["state"], "blocked");
    assert!(!first.to_string().contains("never-run"));
    let change = json!({
        "id":created["id"], "scope":"global", "mode":"selected",
        "models":["codex:fixture"], "fingerprint":entry["fingerprint"]
    });
    client
        .put(&access)
        .json(&change)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let preview: Value = client
        .get(&target)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(preview["entries"][0]["state"], "allowed");
    for (shield, expected) in [("Balanced", "allowed"), ("Plan", "blocked")] {
        let thread: Value = client
            .post(format!("{base}/api/threads"))
            .json(&json!({"model":"codex:fixture","shieldMode":shield}))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        let id = thread["thread"]["id"].as_str().unwrap();
        let url = format!("{access}?thread_id={id}&model=agy:another&provider=agy");
        let result: Value = client.get(&url).send().await.unwrap().json().await.unwrap();
        assert_eq!(result["provider"], "codex");
        assert_eq!(result["entries"][0]["state"], expected);
        assert_eq!(
            client
                .get(format!("{url}&project_id=mismatch"))
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::BAD_REQUEST
        );
    }
    let remove = format!("{custom}?id=global:Blender&fingerprint=");
    assert_eq!(
        client
            .delete(format!("{remove}stale"))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::BAD_REQUEST
    );
    let fingerprint = entry["fingerprint"].as_str().unwrap();
    client
        .delete(format!("{remove}{fingerprint}"))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let empty: Value = client
        .get(&target)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(empty["entries"], json!([]));
    server_handle.abort();
    let _ = std::fs::remove_dir_all(&dir);
}



#[tokio::test]
async fn vault_verify_and_delete_respect_explicit_scope() {
    let (dir, _state, base, server_handle) = spawn_test_server().await;
    let client = reqwest::Client::new();

    let create_global = client
        .post(format!("{base}/api/vault/secrets"))
        .json(&json!({
            "name": "CUSTOM_TEST_KEY",
            "value": "global-secret-value-1111",
            "scope": "global"
        }))
        .send()
        .await
        .expect("create global secret");
    assert_eq!(create_global.status(), StatusCode::CREATED);

    let create_project = client
        .post(format!("{base}/api/vault/secrets"))
        .json(&json!({
            "name": "CUSTOM_TEST_KEY",
            "value": "project-secret-value-2222",
            "scope": "project",
            "projectId": "proj_scoped_1"
        }))
        .send()
        .await
        .expect("create project secret");
    assert_eq!(create_project.status(), StatusCode::CREATED);

    // Explicit scope=global verifies global row even when project_id is present.
    let verify_global = client
        .post(format!(
            "{base}/api/vault/secrets/CUSTOM_TEST_KEY/verify?scope=global&project_id=proj_scoped_1"
        ))
        .send()
        .await
        .expect("verify global");
    assert_eq!(verify_global.status(), StatusCode::OK);

    // Deleting scope=global must leave scope=project intact.
    let del_global = client
        .delete(format!(
            "{base}/api/vault/secrets/CUSTOM_TEST_KEY?scope=global&project_id=proj_scoped_1"
        ))
        .send()
        .await
        .expect("delete global");
    assert_eq!(del_global.status(), StatusCode::OK);

    let verify_global_after = client
        .post(format!(
            "{base}/api/vault/secrets/CUSTOM_TEST_KEY/verify?scope=global&project_id=proj_scoped_1"
        ))
        .send()
        .await
        .expect("verify global after delete");
    assert_eq!(verify_global_after.status(), StatusCode::NOT_FOUND);

    let verify_project_after = client
        .post(format!(
            "{base}/api/vault/secrets/CUSTOM_TEST_KEY/verify?scope=project&project_id=proj_scoped_1"
        ))
        .send()
        .await
        .expect("verify project after global delete");
    assert_eq!(verify_project_after.status(), StatusCode::OK);

    let del_project = client
        .delete(format!(
            "{base}/api/vault/secrets/CUSTOM_TEST_KEY?scope=project&project_id=proj_scoped_1"
        ))
        .send()
        .await
        .expect("delete project");
    assert_eq!(del_project.status(), StatusCode::OK);

    let verify_project_gone = client
        .post(format!(
            "{base}/api/vault/secrets/CUSTOM_TEST_KEY/verify?scope=project&project_id=proj_scoped_1"
        ))
        .send()
        .await
        .expect("verify project after project delete");
    assert_eq!(verify_project_gone.status(), StatusCode::NOT_FOUND);

    server_handle.abort();
    let _ = std::fs::remove_dir_all(&dir);
}



#[tokio::test]
async fn ui_index_sets_no_store_cache_headers() {
    let dir = std::env::temp_dir().join(format!("vc-srv-cache-{}", uuid::Uuid::new_v4()));
    let ui_dir = dir.join("ui-dist");
    let assets_dir = ui_dir.join("assets");
    std::fs::create_dir_all(&assets_dir).expect("create temp ui assets dir");
    std::fs::write(
        ui_dir.join("index.html"),
        "<!doctype html><title>VectoCode</title>",
    )
    .expect("write index.html");
    std::fs::write(assets_dir.join("index-test.js"), "console.log(1);")
        .expect("write asset js");

    let state = Arc::new(AppState::new(dir.clone(), ui_dir).expect("AppState::new"));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind loopback");
    let addr = listener.local_addr().expect("local_addr");
    let base = format!("http://{addr}");
    let app = build_router(state);
    let server_handle = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let client = reqwest::Client::new();
    let index_res = client.get(format!("{base}/")).send().await.expect("GET /");
    assert_eq!(index_res.status(), StatusCode::OK);
    let index_cc = index_res
        .headers()
        .get(header::CACHE_CONTROL)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    assert!(
        index_cc.contains("no-store"),
        "expected no-store Cache-Control on /, got {index_cc:?}"
    );
    assert_eq!(
        index_res
            .headers()
            .get(header::PRAGMA)
            .and_then(|v| v.to_str().ok()),
        Some("no-cache")
    );
    assert!(
        index_res.headers().get(header::LAST_MODIFIED).is_none(),
        "Last-Modified must be stripped from / so WebView2 cannot revalidate stale bundles"
    );

    let asset_res = client
        .get(format!("{base}/assets/index-test.js"))
        .send()
        .await
        .expect("GET /assets/index-test.js");
    assert_eq!(asset_res.status(), StatusCode::OK);
    let asset_cc = asset_res
        .headers()
        .get(header::CACHE_CONTROL)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    assert!(
        asset_cc.contains("immutable"),
        "expected immutable Cache-Control on hashed assets, got {asset_cc:?}"
    );

    // Missing /assets/* MUST return 404 Not Found with Cache-Control: no-store (never 200 text/html or immutable!).
    let missing_asset = client
        .get(format!("{base}/assets/does-not-exist-123.js"))
        .send()
        .await
        .expect("GET /assets/does-not-exist-123.js");
    assert_eq!(missing_asset.status(), StatusCode::NOT_FOUND);
    let missing_cc = missing_asset
        .headers()
        .get(header::CACHE_CONTROL)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    assert!(
        missing_cc.contains("no-store") && !missing_cc.contains("immutable"),
        "missing asset must return no-store and never immutable, got {missing_cc:?}"
    );
    let missing_ct = missing_asset
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    assert!(
        !missing_ct.contains("text/html"),
        "missing asset must never fall through to text/html index.html, got {missing_ct:?}"
    );

    // Non-asset SPA navigation routes still fall back cleanly to index.html with no-store.
    let spa_res = client
        .get(format!("{base}/workspace/deep-route"))
        .send()
        .await
        .expect("GET /workspace/deep-route");
    assert_eq!(spa_res.status(), StatusCode::OK);
    let spa_ct = spa_res
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    assert!(spa_ct.contains("text/html"), "expected SPA HTML fallback, got {spa_ct:?}");
    let spa_cc = spa_res
        .headers()
        .get(header::CACHE_CONTROL)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    assert!(spa_cc.contains("no-store"), "expected no-store on SPA route, got {spa_cc:?}");

    server_handle.abort();
    let _ = std::fs::remove_dir_all(&dir);
}



#[test]
fn ssh_config_parser_skips_wildcards_match_and_secrets() {
    let sample = r#"
# Global defaults should not appear as concrete host entries
Host *
User default-user
IdentityFile /private/keys/id_ed25519

Host dev-* !blocked-box
User ignored

Host alpha beta
HostName 10.0.0.10
User deploy
Port 2222
IdentityFile /private/keys/secret.pem
ProxyCommand ssh bastion -W %h:%p

Match host alpha
User match-override

Host "gamma-box"
HostName=gamma.example.internal
User="ops"
Port=2200

Host alpha
User second-user-ignored
Port 9999
"#;
    let hosts = parse_ssh_config_hosts(sample);
    assert_eq!(hosts.len(), 3);
    assert_eq!(
        hosts[0],
        SshHostEntry {
            alias: "alpha".into(),
            host_name: Some("10.0.0.10".into()),
            user: Some("deploy".into()),
            port: Some(2222),
        }
    );
    assert_eq!(
        hosts[1],
        SshHostEntry {
            alias: "beta".into(),
            host_name: Some("10.0.0.10".into()),
            user: Some("deploy".into()),
            port: Some(2222),
        }
    );
    assert_eq!(
        hosts[2],
        SshHostEntry {
            alias: "gamma-box".into(),
            host_name: Some("gamma.example.internal".into()),
            user: Some("ops".into()),
            port: Some(2200),
        }
    );
    let serialized = serde_json::to_string(&hosts).unwrap();
    assert!(!serialized.contains("IdentityFile"));
    assert!(!serialized.contains("secret.pem"));
    assert!(!serialized.contains("ProxyCommand"));
}

#[tokio::test]
async fn project_pin_safe_delete_reveal_folder_and_browser_dpr_endpoints() {
    let (dir, _state, base, server_handle) = spawn_test_server().await;
    let client = reqwest::Client::builder().no_proxy().build().unwrap();

    let proj_dir = dir.join("sample-project");
    let sub_dir = proj_dir.join("nested");
    let outside_dir = dir.join("outside-folder");
    std::fs::create_dir_all(&sub_dir).unwrap();
    std::fs::create_dir_all(&outside_dir).unwrap();
    let keep_file = proj_dir.join("keep.txt");
    std::fs::write(&keep_file, "do not delete on project removal").unwrap();

    // 1. Register project & verify default pinned = false
    let created: Value = client
        .post(format!("{base}/api/projects"))
        .json(&json!({ "name": "Sample", "path": proj_dir.to_string_lossy() }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let pid = created["project"]["id"].as_str().unwrap().to_string();
    assert_eq!(created["project"]["pinned"], false);

    // 2. PATCH pinned + name, reject empty name
    let patched: Value = client
        .patch(format!("{base}/api/projects/{pid}"))
        .json(&json!({ "pinned": true, "name": "Renamed Sample" }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(patched["project"]["pinned"], true);
    assert_eq!(patched["project"]["name"], "Renamed Sample");

    let bad_name = client
        .patch(format!("{base}/api/projects/{pid}"))
        .json(&json!({ "name": "   " }))
        .send()
        .await
        .unwrap();
    assert_eq!(bad_name.status(), StatusCode::BAD_REQUEST);

    // 3. POST /api/system/reveal-folder validates project ownership & blocks traversal/outside paths
    let reveal_root: Value = client
        .post(format!("{base}/api/system/reveal-folder"))
        .json(&json!({ "projectId": pid }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(reveal_root["ok"], true);
    assert_eq!(reveal_root["dryRun"], true);

    let reveal_sub: Value = client
        .post(format!("{base}/api/system/reveal-folder"))
        .json(&json!({ "projectId": pid, "path": "nested" }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(reveal_sub["ok"], true);

    let reveal_traverse = client
        .post(format!("{base}/api/system/reveal-folder"))
        .json(&json!({ "projectId": pid, "path": "../outside-folder" }))
        .send()
        .await
        .unwrap();
    assert_eq!(reveal_traverse.status(), StatusCode::FORBIDDEN);

    let reveal_outside = client
        .post(format!("{base}/api/system/reveal-folder"))
        .json(&json!({ "projectId": pid, "path": outside_dir.to_string_lossy() }))
        .send()
        .await
        .unwrap();
    assert_eq!(reveal_outside.status(), StatusCode::FORBIDDEN);

    let reveal_missing = client
        .post(format!("{base}/api/system/reveal-folder"))
        .json(&json!({ "projectId": "proj_missing" }))
        .send()
        .await
        .unwrap();
    assert_eq!(reveal_missing.status(), StatusCode::NOT_FOUND);

    // 4. DELETE /api/projects/{id} removes only DB record and NEVER touches disk
    let deleted: Value = client
        .delete(format!("{base}/api/projects/{pid}"))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(deleted["ok"], true);
    assert_eq!(
        std::fs::read_to_string(&keep_file).unwrap(),
        "do not delete on project removal"
    );
    let listed: Value = client
        .get(format!("{base}/api/projects"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(!listed["projects"]
        .as_array()
        .unwrap()
        .iter()
        .any(|p| p["id"] == pid));

    // 5. GET /api/ssh/hosts returns a valid hosts array without error
    let ssh_resp: Value = client
        .get(format!("{base}/api/ssh/hosts"))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(ssh_resp["hosts"].is_array());

    // 6. Browser status exposes dpr and /api/browser/live/resize accepts dpr & deviceScaleFactor
    let brw_status: Value = client
        .get(format!("{base}/api/browser/live/status"))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(brw_status["dpr"], 1.5);

    let resize_res = client
        .post(format!("{base}/api/browser/live/resize"))
        .json(&json!({ "width": 1280, "height": 800, "deviceScaleFactor": 2.0 }))
        .send()
        .await
        .unwrap();
    // Browser is not started -> 503 Unavailable (proves payload deserialized cleanly).
    assert_eq!(resize_res.status(), StatusCode::SERVICE_UNAVAILABLE);

    server_handle.abort();
    let _ = std::fs::remove_dir_all(&dir);
}



#[tokio::test]
async fn thread_planner_executor_pairing_guard_and_guided_commands_api() {
    let (dir, _state, base, server_handle) = spawn_test_server().await;
    let client = reqwest::Client::builder().no_proxy().build().unwrap();

    // 1. Create thread with cross-provider Planner + Executor pairing
    let created: Value = client
        .post(format!("{base}/api/threads"))
        .json(&json!({
            "title": "Paired Chat",
            "gear": "Quick",
            "model": "claude-opus-4-6",
            "effort": "high",
            "executorModel": "gpt-5-codex",
            "executorEffort": "low"
        }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let tid = created["thread"]["id"].as_str().unwrap().to_string();
    assert_eq!(created["thread"]["executorModel"], "gpt-5-codex");
    assert_eq!(created["thread"]["executorEffort"], "low");

    // 2. Reject locked Antigravity Orchestrator preset as Executor
    let bad_exec = client
        .patch(format!("{base}/api/threads/{tid}"))
        .json(&json!({ "executorModel": "agy:gemini-pro-orchestrator-neon" }))
        .send()
        .await
        .unwrap();
    assert_eq!(bad_exec.status(), StatusCode::BAD_REQUEST);

    // 3. Switching primary model to locked Antigravity preset auto-clears executorModel & executorEffort
    let locked: Value = client
        .patch(format!("{base}/api/threads/{tid}"))
        .json(&json!({ "model": "agy:gemini-pro-orchestrator-neon" }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(locked["thread"]["model"], "agy:gemini-pro-orchestrator-neon");
    assert_eq!(locked["thread"]["executorModel"], "");
    assert_eq!(locked["thread"]["executorEffort"], "");

    // 4. Starting a VectoLead (Orchestrator) run with a locked Antigravity preset is rejected cleanly
    let nested_run = client
        .post(format!("{base}/api/threads/{tid}/runs"))
        .json(&json!({
            "content": "Plan and execute",
            "gear": "Orchestrator",
            "model": "agy:gemini-pro-orchestrator-neon"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(nested_run.status(), StatusCode::BAD_REQUEST);

    // 5. GET /api/commands publishes all guided setup & daily commands while preserving 15 builtins
    let cmds_resp: Value = client
        .get(format!("{base}/api/commands"))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let cmds = cmds_resp["commands"].as_array().unwrap();
    assert_eq!(
        cmds.iter().filter(|c| c["source"] == "builtin").count(),
        15
    );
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
        assert!(
            cmds.iter().any(|c| c["name"] == name),
            "GET /api/commands missing {name}"
        );
    }

    server_handle.abort();
    let _ = std::fs::remove_dir_all(&dir);
}



#[tokio::test]
async fn fork_thread_copies_full_or_mid_thread_messages_lineage_and_optional_worktree() {
    let (dir, state, base, server_handle) = spawn_test_server().await;
    let client = reqwest::Client::builder().no_proxy().build().unwrap();

    // Seed a small Git repo project so we can also test newWorktree: true
    let repo = dir.join("fork-repo");
    std::fs::create_dir_all(&repo).unwrap();
    std::fs::write(repo.join("README.md"), "# Fork Repo\n").unwrap();
    vectocode_core::git::run_git(&repo, &["init"]).unwrap();
    vectocode_core::git::run_git(&repo, &["add", "README.md"]).unwrap();
    vectocode_core::git::run_git(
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

    let proj: Value = client
        .post(format!("{base}/api/projects"))
        .json(&json!({ "name": "Fork Repo", "path": repo.to_string_lossy() }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let pid = proj["project"]["id"].as_str().unwrap().to_string();

    // Create parent thread with custom Planner + Executor pairing
    let created: Value = client
        .post(format!("{base}/api/threads"))
        .json(&json!({
            "projectId": pid,
            "title": "Main Exploration",
            "gear": "Quick",
            "model": "claude-opus-4-6",
            "effort": "high",
            "executorModel": "gpt-5-codex",
            "executorEffort": "low"
        }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let parent_id = created["thread"]["id"].as_str().unwrap().to_string();
    assert_eq!(created["thread"]["parentThreadId"], "");

    // Seed 3 messages in the parent thread
    let now = now_ms();
    state
        .db
        .with(|c| {
            for (mid, role, content, offset) in [
                ("msg_p1", "user", "First prompt", 1i64),
                ("msg_p2", "assistant", "First reply", 2i64),
                ("msg_p3", "user", "Second prompt", 3i64),
            ] {
                c.execute(
                    "INSERT INTO messages (id, thread_id, role, kind, content, metadata_json, created_at)
                     VALUES (?1, ?2, ?3, 'chat', ?4, '{}', ?5)",
                    rusqlite::params![mid, parent_id, role, content, now + offset],
                )?;
            }
            Ok(())
        })
        .unwrap();

    // 1. Mid-thread fork up to msg_p2 (should copy 2 messages with fresh IDs and inherit pairing)
    let mid_fork: Value = client
        .post(format!("{base}/api/threads/{parent_id}/fork"))
        .json(&json!({
            "fromMessageId": "msg_p2",
            "title": "Mid Branch"
        }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(mid_fork["thread"]["title"], "Mid Branch");
    assert_eq!(mid_fork["thread"]["parentThreadId"], parent_id);
    assert_eq!(mid_fork["thread"]["forkedFromMessageId"], "msg_p2");
    assert_eq!(mid_fork["thread"]["model"], "claude-opus-4-6");
    assert_eq!(mid_fork["thread"]["executorModel"], "gpt-5-codex");
    assert_eq!(mid_fork["thread"]["executorEffort"], "low");
    let mid_msgs = mid_fork["messages"].as_array().unwrap();
    assert_eq!(mid_msgs.len(), 2);
    assert_eq!(mid_msgs[0]["content"], "First prompt");
    assert_eq!(mid_msgs[1]["content"], "First reply");
    assert_ne!(mid_msgs[0]["id"], "msg_p1");

    // 2. Full fork with newWorktree: true creates an isolated Git worktree and copies all 3 messages
    let wt_fork: Value = client
        .post(format!("{base}/api/threads/{parent_id}/fork"))
        .json(&json!({ "newWorktree": true }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(wt_fork["thread"]["parentThreadId"], parent_id);
    assert_eq!(wt_fork["thread"]["forkedFromMessageId"], "");
    assert_ne!(wt_fork["thread"]["worktree"], "main");
    assert!(wt_fork["thread"]["worktree"]
        .as_str()
        .unwrap()
        .starts_with("fork-"));
    assert_eq!(wt_fork["messages"].as_array().unwrap().len(), 3);

    // 3. Invalid message ID returns 404
    let bad_mid = client
        .post(format!("{base}/api/threads/{parent_id}/fork"))
        .json(&json!({ "fromMessageId": "msg_missing" }))
        .send()
        .await
        .unwrap();
    assert_eq!(bad_mid.status(), StatusCode::NOT_FOUND);

    server_handle.abort();
    let _ = std::fs::remove_dir_all(&dir);
}



#[tokio::test]
async fn steer_endpoint_supports_delete_promote_live_interrupt_and_triage_dismiss() {
    let (dir, state, base, server_handle) = spawn_test_server().await;
    let client = reqwest::Client::builder().no_proxy().build().unwrap();

    let thr: Value = client
        .post(format!("{base}/api/threads"))
        .json(&json!({ "title": "Steer Flow", "gear": "Quick", "model": "claude-sonnet-4-6" }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let tid = thr["thread"]["id"].as_str().unwrap().to_string();

    // 1. Queue mode="queue" sets auto_drain=1 and DELETE removes it cleanly.
    let q1: Value = client
        .post(format!("{base}/api/threads/{tid}/steer"))
        .json(&json!({ "content": "Remove this queued item", "mode": "queue" }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(q1["ok"], true);
    assert_eq!(q1["mode"], "queue");
    let sid1 = q1["queued"]["id"].as_str().unwrap().to_string();
    let auto_drain_flag: i64 = state
        .db
        .with(|c| {
            Ok(c.query_row(
                "SELECT auto_drain FROM steering_queue WHERE id = ?1",
                [&sid1],
                |r| r.get(0),
            )?)
        })
        .unwrap();
    assert_eq!(auto_drain_flag, 1);

    let del1: Value = client
        .delete(format!("{base}/api/threads/{tid}/steer/{sid1}"))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(del1["ok"], true);
    assert_eq!(del1["deleted"], true);
    let del2: Value = client
        .delete(format!("{base}/api/threads/{tid}/steer/{sid1}"))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(del2["deleted"], false);

    // 2. Promote queued steerId on idle thread via mode="send" spawns a run; repeat returns 409.
    let q2: Value = client
        .post(format!("{base}/api/threads/{tid}/steer"))
        .json(&json!({ "content": "Promoted instruction", "mode": "queue" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let sid2 = q2["queued"]["id"].as_str().unwrap().to_string();
    let mut events_rx = state.events_tx.subscribe();
    let send_resp = client
        .post(format!("{base}/api/threads/{tid}/steer"))
        .json(&json!({ "steerId": sid2, "mode": "send", "gear": "Quick" }))
        .send()
        .await
        .unwrap();
    assert_eq!(send_resp.status(), StatusCode::ACCEPTED);
    let send_body: Value = send_resp.json().await.unwrap();
    assert_eq!(send_body["ok"], true);
    assert_eq!(send_body["mode"], "send");
    assert_eq!(send_body["message"]["content"], "Promoted instruction");
    let send_run_id = send_body["run"]["id"].as_str().unwrap().to_string();

    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(10);
    while tokio::time::Instant::now() < deadline {
        if let Ok(Ok(ev)) = tokio::time::timeout_at(deadline, events_rx.recv()).await
            && ev["type"] == "run.completed"
            && ev["runId"] == send_run_id
        {
            break;
        }
    }
    let repeat_promote = client
        .post(format!("{base}/api/threads/{tid}/steer"))
        .json(&json!({ "steerId": sid2, "mode": "send" }))
        .send()
        .await
        .unwrap();
    assert_eq!(repeat_promote.status(), StatusCode::CONFLICT);

    // 3. Live steer-now (mode="steer") cancels an active running run and launches the redirected run.
    let active_cancel_rx = state.run_registry.register("run_active_steer");
    state
        .db
        .with(|c| {
            c.execute(
                "INSERT INTO runs (id, project_id, thread_id, gear, provider, model, status, started_at, worktree_label)
                 VALUES ('run_active_steer', 'default', ?1, 'Quick', 'claude', 'claude-sonnet-4-6', 'running', ?2, 'main')",
                rusqlite::params![tid, now_ms()],
            )?;
            c.execute("UPDATE threads SET status = 'running' WHERE id = ?1", [&tid])?;
            Ok(())
        })
        .unwrap();

    let live_steer_resp = client
        .post(format!("{base}/api/threads/{tid}/steer"))
        .json(&json!({
            "content": "Pivot to dark theme immediately",
            "mode": "steer",
            "model": "claude-sonnet-4-6",
            "gear": "Quick",
            "shieldMode": "Balanced",
            "worktree": "main"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(live_steer_resp.status(), StatusCode::ACCEPTED);
    let live_body: Value = live_steer_resp.json().await.unwrap();
    assert_eq!(live_body["ok"], true);
    assert_eq!(live_body["mode"], "steer");
    // Chat bubble remains clean without the internal redirect preamble.
    assert_eq!(live_body["message"]["content"], "Pivot to dark theme immediately");
    assert!(*active_cancel_rx.borrow(), "active run cancel signal must fire");
    let old_status: String = state
        .db
        .with(|c| {
            Ok(c.query_row(
                "SELECT status FROM runs WHERE id = 'run_active_steer'",
                [],
                |r| r.get(0),
            )?)
        })
        .unwrap();
    assert_eq!(old_status, "canceled");

    let new_run_id = live_body["run"]["id"].as_str().unwrap().to_string();
    let deadline2 = tokio::time::Instant::now() + std::time::Duration::from_secs(10);
    while tokio::time::Instant::now() < deadline2 {
        if let Ok(Ok(ev)) = tokio::time::timeout_at(deadline2, events_rx.recv()).await
            && ev["type"] == "run.completed"
            && ev["runId"] == new_run_id
        {
            break;
        }
    }
    let steered_output: String = state
        .db
        .with(|c| {
            Ok(c.query_row(
                "SELECT output_text FROM runs WHERE id = ?1",
                [&new_run_id],
                |r| r.get(0),
            )?)
        })
        .unwrap();
    assert!(steered_output.contains("[Mid-run redirect]"), "{steered_output}");
    assert!(
        steered_output.contains("Pivot to dark theme immediately"),
        "{steered_output}"
    );

    // 4. POST /api/work/triage/{id}/action with action="dismiss" clears even an archived thread card.
    let tri = vectocode_core::orchestrator::create_triage_item(
        &state.db,
        "default",
        &tid,
        "orchestrator.verify",
        "local-check",
        "wt-stale",
        "Review needed: Stale decision",
        "Old note",
        "Needs OK",
    )
    .unwrap();
    state
        .db
        .with(|c| {
            c.execute("UPDATE threads SET archived = 1 WHERE id = ?1", [&tid])?;
            Ok(())
        })
        .unwrap();
    let dismiss_resp: Value = client
        .post(format!("{base}/api/work/triage/{}/action", tri.id))
        .json(&json!({ "action": "dismiss", "note": "" }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(dismiss_resp["item"]["bucket"], "Dismissed");
    assert_eq!(dismiss_resp["item"]["status"], "dismissed");
    let dismiss_again = client
        .post(format!("{base}/api/work/triage/{}/action", tri.id))
        .json(&json!({ "action": "dismiss", "note": "" }))
        .send()
        .await
        .unwrap();
    assert_eq!(dismiss_again.status(), StatusCode::CONFLICT);

    server_handle.abort();
    let _ = std::fs::remove_dir_all(&dir);
}


#[tokio::test]
async fn preview_servers_api_lists_starts_stops_and_shutdown_cleans_up() {
    let (dir, state, base, server_handle) = spawn_test_server().await;
    let client = reqwest::Client::new();

    // Initially empty
    let empty: Value = client
        .get(format!("{base}/api/preview-servers"))
        .send()
        .await
        .expect("GET /api/preview-servers")
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(empty["servers"].as_array().unwrap().len(), 0);

    // Reject empty command
    let bad = client
        .post(format!("{base}/api/preview-servers"))
        .json(&json!({ "command": "   " }))
        .send()
        .await
        .unwrap();
    assert_eq!(bad.status(), StatusCode::BAD_REQUEST);

    // Start a lightweight detached preview process that survives turn exit
    #[cfg(windows)]
    let cmd = "powershell -NoProfile -Command \"Write-Output 'http://127.0.0.1:49123'; Start-Sleep -Seconds 30\"";
    #[cfg(not(windows))]
    let cmd = "sh -c \"echo http://127.0.0.1:49123; sleep 30\"";

    let started = client
        .post(format!("{base}/api/preview-servers"))
        .json(&json!({
            "projectId": "default",
            "worktree": "main",
            "command": cmd,
            "portHint": 49123
        }))
        .send()
        .await
        .expect("POST /api/preview-servers");
    assert_eq!(started.status(), StatusCode::CREATED);
    let started_body: Value = started.json().await.unwrap();
    let srv_id = started_body["server"]["id"]
        .as_str()
        .expect("preview server id")
        .to_string();
    assert_eq!(started_body["server"]["projectId"], "default");
    assert_eq!(started_body["server"]["port"], 49123);

    // Appears in GET /api/preview-servers
    let listed: Value = client
        .get(format!("{base}/api/preview-servers?project_id=default"))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(
        listed["servers"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["id"] == srv_id),
        "expected started server in list: {listed}"
    );

    // Stop via DELETE /api/preview-servers/{id}
    let stopped: Value = client
        .delete(format!("{base}/api/preview-servers/{srv_id}"))
        .send()
        .await
        .expect("DELETE /api/preview-servers/{id}")
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(stopped["ok"], true);
    assert_eq!(stopped["stopped"], true);

    let after: Value = client
        .get(format!("{base}/api/preview-servers"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(after["servers"].as_array().unwrap().len(), 0);

    // AppState::shutdown() is safe and idempotent
    state.shutdown();

    server_handle.abort();
    let _ = std::fs::remove_dir_all(&dir);
}


#[tokio::test]
async fn steer_promote_retains_queued_note_on_conflict_instead_of_dropping() {
    let (dir, state, base, server_handle) = spawn_test_server().await;
    let client = reqwest::Client::new();

    let created: Value = client
        .post(format!("{base}/api/threads"))
        .json(&json!({ "title": "Atomic steer retention" }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let tid = created["thread"]["id"].as_str().unwrap().to_string();

    let queued: Value = client
        .post(format!("{base}/api/threads/{tid}/steer"))
        .json(&json!({ "content": "Keep me if conflict happens", "mode": "queue" }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let sid = queued["queued"]["id"].as_str().unwrap().to_string();

    // Trigger a validation failure AFTER claiming steer_id (locked AGY orchestrator model paired with executorModel).
    let fail = client
        .post(format!("{base}/api/threads/{tid}/steer"))
        .json(&json!({
            "mode": "send",
            "steerId": sid,
            "model": "agy:gemini-3-orchestrator",
            "executorModel": "claude:claude-sonnet-4-6"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(fail.status(), StatusCode::BAD_REQUEST);

    // Because SteerClaimGuard dropped without commit, the queued steer MUST still be undelivered (delivered == 0)!
    let pending = list_queued_steers(&state.db, &tid);
    assert_eq!(
        pending.len(),
        1,
        "queued steer must remain pending when promote fails before run commit"
    );
    assert_eq!(pending[0].id, sid);
    assert_eq!(pending[0].content, "Keep me if conflict happens");

    server_handle.abort();
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn voice_synthesize_validates_inputs_and_supports_provider_speaker_overrides() {
    let (dir, _state, base, server_handle) = spawn_test_server().await;
    let client = reqwest::Client::new();

    // Empty text returns 400 speech_text
    let empty_res = client
        .post(format!("{base}/api/voice/synthesize"))
        .json(&json!({ "text": "   " }))
        .send()
        .await
        .expect("empty synthesize");
    assert_eq!(empty_res.status(), StatusCode::BAD_REQUEST);
    let empty_body: Value = empty_res.json().await.unwrap();
    assert_eq!(empty_body["code"], "speech_text");

    // Conflicting local engine + builtIn returns 400 speech_source
    let conflict_res = client
        .post(format!("{base}/api/voice/synthesize"))
        .json(&json!({ "text": "test", "engine": "http", "builtIn": true }))
        .send()
        .await
        .expect("conflict synthesize");
    assert_eq!(conflict_res.status(), StatusCode::BAD_REQUEST);
    let conflict_body: Value = conflict_res.json().await.unwrap();
    assert_eq!(conflict_body["code"], "speech_source");

    // Cloud neural preview (gemini_live) returns deterministic 24kHz WAV in test adapter mode
    let gem_res = client
        .post(format!("{base}/api/voice/synthesize"))
        .json(&json!({
            "text": "Hello from Gemini Live preview.",
            "provider": "gemini_live",
            "speaker": "Kore"
        }))
        .send()
        .await
        .expect("gemini preview");
    assert_eq!(gem_res.status(), StatusCode::OK);
    let gem_body: Value = gem_res.json().await.unwrap();
    assert_eq!(gem_body["engine"], "gemini_live");
    assert_eq!(gem_body["speaker"], "Kore");
    let gem_wav = B64
        .decode(gem_body["wavBase64"].as_str().unwrap_or(""))
        .expect("decode gemini wavBase64");
    assert!(gem_wav.starts_with(b"RIFF") && &gem_wav[8..12] == b"WAVE");

    // Cloud neural preview (openai_realtime) returns deterministic 24kHz WAV in test adapter mode
    let oai_res = client
        .post(format!("{base}/api/voice/synthesize"))
        .json(&json!({
            "text": "Hello from OpenAI Realtime preview.",
            "provider": "openai_realtime",
            "speaker": "marin"
        }))
        .send()
        .await
        .expect("openai preview");
    assert_eq!(oai_res.status(), StatusCode::OK);
    let oai_body: Value = oai_res.json().await.unwrap();
    assert_eq!(oai_body["engine"], "openai_realtime");
    assert_eq!(oai_body["speaker"], "marin");
    let oai_wav = B64
        .decode(oai_body["wavBase64"].as_str().unwrap_or(""))
        .expect("decode openai wavBase64");
    assert!(oai_wav.starts_with(b"RIFF") && &oai_wav[8..12] == b"WAVE");

    // xAI Realtime returns plain-English 503 voice_preview message
    let xai_res = client
        .post(format!("{base}/api/voice/synthesize"))
        .json(&json!({
            "text": "Hello from xAI.",
            "provider": "xai_realtime",
            "speaker": "Ara"
        }))
        .send()
        .await
        .expect("xai preview");
    assert_eq!(xai_res.status(), StatusCode::SERVICE_UNAVAILABLE);
    let xai_body: Value = xai_res.json().await.unwrap();
    assert_eq!(xai_body["code"], "voice_preview");
    assert!(
        xai_body["error"]
            .as_str()
            .unwrap_or("")
            .contains("xAI Realtime"),
        "expected plain-English xAI Realtime message, got {xai_body}"
    );

    // Local built-in without installed pack still returns 503 (never short-circuited in test adapter mode)
    let local_res = client
        .post(format!("{base}/api/voice/synthesize"))
        .json(&json!({
            "text": "Hola prueba.",
            "provider": "local_whisper_piper",
            "speaker": "ef_dora",
            "engine": "built_in"
        }))
        .send()
        .await
        .expect("local missing pack");
    assert_eq!(local_res.status(), StatusCode::SERVICE_UNAVAILABLE);
    let local_body: Value = local_res.json().await.unwrap();
    assert_eq!(local_body["code"], "local_speaker");

    server_handle.abort();
    let _ = std::fs::remove_dir_all(&dir);
}
