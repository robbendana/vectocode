use super::*;
use super::upstream::{
    decode_upstream_binary_or_text, gemini_audio_frame, gemini_commit_frame, lookup_voice_key,
    piper_http_voice, piper_model_for_speaker,
};

#[test]
fn transcript_labels_use_the_recorded_engine_or_a_neutral_legacy_name() {
    let _mode = crate::adapters::override_test_adapter_mode(true);
    let dir = std::env::temp_dir().join(format!("vc-voice-labels-{}", uuid::Uuid::new_v4()));
    let db = Db::open_in_dir(&dir).unwrap();
    let vault = SecretVault::new(dir.clone(), true);
    let engine = VoiceEngine::new();
    let mut saved = Vec::new();
    for (provider, source, tts, event_override, label) in [
        (
            "local_whisper_piper",
            "built_in",
            "kokoro",
            None,
            "Local Whisper + Kokoro",
        ),
        (
            "local_whisper_piper",
            "http",
            "kokoro",
            None,
            "Local Whisper + Kokoro",
        ),
        (
            "local_whisper_piper",
            "http",
            "piper",
            None,
            "Local Whisper + Piper",
        ),
        (
            "local_whisper_piper",
            "http",
            "piper",
            Some(json!({"provider":"local_whisper_piper","duplex":true})),
            "Local Whisper",
        ),
        (
            "local_whisper_piper",
            "http",
            "kokoro",
            Some(
                json!({"provider":"local_whisper_piper","localVoiceSource":"http","localTtsEngine":"unknown"}),
            ),
            "Local Whisper",
        ),
        ("gemini_live", "http", "piper", None, "Gemini Live"),
    ] {
        // Deliberately reuse the same speaker name for both local engines.
        engine
            .patch_config(
                &db,
                PatchVoiceConfig {
                    provider: Some(provider.into()),
                    local_voice_source: Some(source.into()),
                    local_tts_engine: Some(tts.into()),
                    speaker: Some(
                        if provider == "gemini_live" {
                            "Kore"
                        } else {
                            "af_heart"
                        }
                        .into(),
                    ),
                    ..Default::default()
                },
            )
            .unwrap();
        let sid = engine
            .start_session(&db, &vault, None, None, None)
            .unwrap()
            .state
            .session_id
            .unwrap();
        if let Some(old) = event_override {
            db.with(|c| {
                c.execute("UPDATE voice_events SET payload_json = ?1 WHERE session_id = ?2 AND kind = 'session_started'",
                    params![old.to_string(), sid])?;
                Ok(())
            }).unwrap();
        }
        let card = engine
            .stop_session(&db, &vault, None)
            .unwrap()
            .transcript_card
            .unwrap();
        let title = format!("Voice check-in · {label}");
        assert_eq!(card.summary_title, title);
        assert!(card.bullets.contains(&format!("Provider: {label}")));
        assert!(card.turns.is_empty());
        saved.push((sid, title));
    }
    for (sid, title) in saved {
        let stored = engine.get_session_transcript(&db, &vault, &sid).unwrap();
        assert_eq!(stored.summary_title, title);
    }
    drop(db);
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn voice_decisions_require_a_specific_pending_item_in_the_open_chat() {
    let _mode = crate::adapters::override_test_adapter_mode(true);
    let dir = std::env::temp_dir().join(format!("vc-voice-decisions-{}", uuid::Uuid::new_v4()));
    let db = Db::open_in_dir(&dir).unwrap();
    let settings = SettingsStore::new(dir.clone(), json!({}));
    let vault = SecretVault::new(dir.clone(), true);
    let engine = VoiceEngine::new();
    db.with(|c| {
        c.execute_batch(
            "INSERT INTO projects (id, name, path, created_at, updated_at)
             VALUES ('one', 'One', '', 1, 1), ('two', 'Two', '', 1, 1);
             INSERT INTO threads (id, project_id, title, worktree_path, created_at, updated_at)
             VALUES ('a', 'one', 'First', 'main', 1, 1), ('b', 'one', 'Second', 'main', 1, 1),
                    ('c', 'two', 'Third', 'main', 1, 1);",
        )?;
        Ok(())
    })
    .unwrap();
    let add = |pid, tid, wt| {
        create_triage_item(
            &db,
            pid,
            tid,
            "review",
            "",
            wt,
            "Review",
            "Check this",
            "Needs OK",
        )
        .unwrap()
        .id
    };
    let a = add("one", "a", "main");
    let sibling = add("one", "a", "main");
    let other = add("one", "b", "main");
    let elsewhere = add("two", "c", "main");
    let old_checkout = add("one", "a", "another");
    let send = |id: Option<&str>, pid: Option<&str>, tid: Option<&str>, words: &str| {
        engine.dispatch_intent(
            &db,
            &settings,
            &vault,
            VoiceDispatchRequest {
                review_token: None,
                target: None,
                triage_item_id: id.map(str::to_owned),
                project_id: pid.map(str::to_owned),
                thread_id: tid.map(str::to_owned),
                transcript: words.into(),
                gear: None,
                require_confirm_on_external: true,
            },
        )
    };
    for (id, project, thread, words) in [
        (None, None, None, "approve"),
        (None, Some("one"), Some("a"), "reject it"),
        (Some(a.as_str()), None, Some("a"), "approve"),
        (Some(&a), Some("one"), None, "approve"),
        (
            Some(&a),
            Some("one"),
            Some("a"),
            "do not approve the request",
        ),
        (Some(&a), Some("one"), Some("a"), "approve?"),
        (Some(&other), Some("one"), Some("a"), "approve"),
        (Some(&elsewhere), Some("one"), Some("a"), "reject"),
        (Some(&old_checkout), Some("one"), Some("a"), "reject"),
        (Some("missing"), Some("one"), Some("a"), "approve"),
    ] {
        assert_eq!(
            send(id, project, thread, words).await.unwrap().action,
            "triage_selection_required"
        );
    }
    assert!(
        list_triage_items(&db, None)
            .unwrap()
            .iter()
            .all(|i| i.status == "pending")
    );
    assert_eq!(
        send(Some(&a), Some("one"), Some("a"), "approve")
            .await
            .unwrap()
            .action,
        "triage_approved"
    );
    assert_eq!(
        send(Some(&a), Some("one"), Some("a"), "reject")
            .await
            .unwrap()
            .action,
        "triage_selection_required"
    );
    assert_eq!(
        send(Some(&sibling), Some("one"), Some("a"), "reject")
            .await
            .unwrap()
            .action,
        "triage_rejected"
    );
    let items = list_triage_items(&db, None).unwrap();
    assert_eq!(items.iter().filter(|i| i.status == "pending").count(), 3);
    assert!(items.iter().any(|i| i.id == a && i.status == "approved"));
    assert!(
        items
            .iter()
            .any(|i| i.id == sibling && i.status == "rejected")
    );
    let started = engine
        .start_session(
            &db,
            &vault,
            Some("one"),
            Some("a"),
            Some("local_whisper_piper"),
        )
        .unwrap();
    assert!(
        engine
            .stop_session_if_current(&db, &vault, Some("b"), Some("old"))
            .await
            .is_err()
    );
    assert!(engine.is_active());
    let stopped = engine
        .stop_session_if_current(&db, &vault, Some("b"), started.state.session_id.as_deref())
        .await
        .unwrap();
    assert!(stopped.transcript_card.is_some());
    assert!(
        engine
            .stop_session(&db, &vault, Some("b"))
            .unwrap()
            .transcript_card
            .is_none()
    );
    let origins = db.with(|c| Ok(c.query_row(
        "SELECT (SELECT thread_id FROM voice_sessions), (SELECT COUNT(*) FROM messages WHERE thread_id = 'b')",
        [], |r| Ok((r.get::<_, String>(0)?, r.get::<_,i64>(1)?)),
    )?)).unwrap();
    assert_eq!(origins, ("a".into(), 0));
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn voice_bound_turn_rejects_stale_session_checkout_and_model() {
    let _mode = crate::adapters::override_test_adapter_mode(true);
    let dir = std::env::temp_dir().join(format!("vc-voice-bound-{}", uuid::Uuid::new_v4()));
    let db = Db::open_in_dir(&dir).unwrap();
    let settings = SettingsStore::new(dir.clone(), json!({}));
    let vault = SecretVault::new(dir.clone(), true);
    let engine = VoiceEngine::new();
    let started = engine
        .start_session(&db, &vault, None, None, Some("local_whisper_piper"))
        .unwrap();
    let session = started.state.session_id.unwrap();
    let mut req = VoiceDispatchRequest {
        review_token: None,
        target: Some(VoiceTurnTarget {
            session_id: session.clone(),
            worktree: "main".into(),
            model: "local:fixture".into(),
            effort: "medium".into(),
            shield_mode: "Balanced".into(),
        }),
        triage_item_id: None,
        project_id: Some("default".into()),
        thread_id: None,
        transcript: "Check the task".into(),
        gear: Some("Quick".into()),
        require_confirm_on_external: true,
    };
    let send = |req| engine.dispatch_intent(&db, &settings, &vault, req);
    let first = send(req.clone()).await.unwrap();
    assert_eq!(first.action, "thread_dispatched");
    assert!(
        send(req.clone()).await.is_err(),
        "a second unbound turn must not open another chat"
    );
    req.thread_id = first.thread_id;
    req.transcript = "Inspect my screen".into();
    assert_eq!(
        send(req.clone()).await.unwrap().client_action.unwrap()["type"],
        "inspect_screen"
    );
    for (field, value) in [
        ("worktree", "wrong"),
        ("model", "changed"),
        ("session", "old"),
        ("shield", "Plan"),
    ] {
        let mut changed = req.clone();
        let target = changed.target.as_mut().unwrap();
        match field {
            "worktree" => target.worktree = value.into(),
            "model" => target.model = value.into(),
            "session" => target.session_id = value.into(),
            _ => target.shield_mode = value.into(),
        }
        assert!(send(changed).await.is_err());
    }
    req.transcript = "Share the result".into();
    let gated = send(req.clone()).await.unwrap();
    assert_eq!(gated.action, "needs_ok_gated");
    engine
        .stop_session_if_current(&db, &vault, None, Some(&session))
        .await
        .unwrap();
    assert!(send(req.clone()).await.is_err());
    let (count,tid,model):(i64,String,String) = db.with(|c| Ok(c.query_row(
        "SELECT (SELECT COUNT(*) FROM threads),s.thread_id,t.model FROM voice_sessions s JOIN threads t ON t.id=s.thread_id",
        [], |row| Ok((row.get(0)?,row.get(1)?,row.get(2)?)),
    )?)).unwrap();
    assert_eq!(count, 1);
    assert_eq!(Some(tid), req.thread_id);
    assert_eq!(model, "local:fixture");
    drop(db);
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn playback_settings_persist_without_swapping_active_realtime_speaker() {
    let _mode = crate::adapters::override_test_adapter_mode(true);
    let dir = std::env::temp_dir().join(format!("vc-playback-{}", uuid::Uuid::new_v4()));
    let db = Db::open_in_dir(&dir).unwrap();
    let vault = SecretVault::new(dir.clone(), true);
    let engine = VoiceEngine::new();
    for (provider, original, next) in [
        ("local_whisper_piper", "af_heart", "af_bella"),
        ("gemini_live", "Kore", "Puck"),
        ("xai_realtime", "eve", "sal"),
        ("openai_realtime", "alloy", "cedar"),
    ] {
        engine
            .update_config(
                &db,
                &vault,
                PatchVoiceConfig {
                    provider: Some(provider.into()),
                    speaker: Some(original.into()),
                    speed: Some(1.0),
                    duplex: Some(false),
                    ..Default::default()
                },
            )
            .unwrap();
        let call = engine.start_session(&db, &vault, None, None, None).unwrap();
        let sid = call.state.session_id.unwrap();
        let update = |session: &str, voice: &str, speed| PatchVoiceConfig {
            speaker: Some(voice.into()),
            speed: Some(speed),
            session_id: Some(session.into()),
            expected_provider: Some(provider.into()),
            ..Default::default()
        };
        for patch in [
            update("stale", next, 1.5),
            update(&sid, "", 1.5),
            update(&sid, next, f64::NAN),
            PatchVoiceConfig {
                expected_provider: Some("different".into()),
                ..update(&sid, next, 1.5)
            },
        ] {
            assert!(
                engine
                    .update_config_async(&db, &vault, patch)
                    .await
                    .is_err()
            );
            let unchanged = engine.load_config(&db);
            assert_eq!(
                (unchanged.speaker.as_str(), unchanged.speed),
                (original, 1.0)
            );
        }
        let saved = engine
            .update_config_async(&db, &vault, update(&sid, next, 1.25))
            .await
            .unwrap();
        let active = if provider == "local_whisper_piper" {
            next
        } else {
            original
        };
        assert_eq!(saved.state.session_id.as_ref(), Some(&sid));
        assert!(saved.state.active && !saved.config.duplex);
        assert_eq!(saved.state.active_speaker.as_deref(), Some(active));
        let stored = db.with(|c| Ok(c.query_row(
            "SELECT speaker, speed, duplex FROM voice_sessions WHERE id=?1 AND ended_at IS NULL",
            params![sid], |r| Ok((r.get::<_,String>(0)?,r.get::<_,f64>(1)?,r.get::<_,bool>(2)?)),
        )?)).unwrap();
        assert_eq!(stored, (active.into(), 1.25, false));
        let reloaded = VoiceEngine::new().load_config(&db);
        assert_eq!((reloaded.speaker.as_str(), reloaded.speed), (next, 1.25));
        let ended = engine.stop_session(&db, &vault, None).unwrap();
        assert_eq!(ended.state.active_speaker, None);
        let reopened = engine.start_session(&db, &vault, None, None, None).unwrap();
        assert_eq!(reopened.state.active_speaker.as_deref(), Some(next));
        assert_ne!(reopened.state.session_id.as_ref(), Some(&sid));
        assert_eq!(reopened.config.speed, 1.25);
        assert!(
            engine
                .update_config(&db, &vault, update(&sid, original, 1.0))
                .is_err()
        );
        engine.stop_session(&db, &vault, None).unwrap();
    }
    drop(db);
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn selected_piper_voice_uses_neutral_rate_and_only_known_local_models() {
    let dir = std::env::temp_dir().join(format!("vc-piper-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let model = dir.join("configured.onnx");
    let ryan = dir.join("en_US-ryan-medium.onnx");
    std::fs::write(&ryan, []).unwrap();
    assert_eq!(
        piper_model_for_speaker(&model, "configured"),
        Some(model.clone())
    );
    assert_eq!(
        piper_model_for_speaker(&model, "en_US-ryan-medium"),
        Some(ryan)
    );
    assert!(piper_model_for_speaker(&model, "es_ES-davefx-medium").is_none());
    assert!(piper_model_for_speaker(&model, "../other").is_none());
    let _ = std::fs::remove_dir_all(dir);

    let endpoint = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", endpoint.local_addr().unwrap());
    let server = tokio::spawn(async move {
        let (mut client, _) = endpoint.accept().await.unwrap();
        let mut bytes = Vec::new();
        let payload = loop {
            let mut buf = [0; 1024];
            let size = client.read(&mut buf).await.unwrap();
            assert!(size > 0 && bytes.len() < 8192);
            bytes.extend_from_slice(&buf[..size]);
            if let Some(start) = bytes.windows(4).position(|w| w == b"\r\n\r\n")
                && let Ok(value) = serde_json::from_slice::<Value>(&bytes[start + 4..])
            {
                break value;
            }
        };
        client
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\nConnection: close\r\n\r\n1234")
            .await
            .unwrap();
        payload
    });
    let pcm = piper_http_voice(&url, "Test only", "en_US-ryan-medium").await;
    assert_eq!(pcm.as_deref(), Some(b"1234".as_slice()));
    assert_eq!(
        server.await.unwrap(),
        json!({
            "text":"Test only", "voice":"en_US-ryan-medium", "speed":1.0
        })
    );
}

#[test]
fn late_replies_keep_the_transcript_without_resuming_audio_or_call_state() {
    let _mode = crate::adapters::override_test_adapter_mode(true);
    let dir = std::env::temp_dir().join(format!("vc-voice-order-{}", uuid::Uuid::new_v4()));
    let db = Db::open_in_dir(&dir).unwrap();
    let vault = SecretVault::new(dir.clone(), true);
    let engine = VoiceEngine::new();
    let start = || {
        engine
            .start_session(&db, &vault, None, None, Some("local_whisper_piper"))
            .unwrap()
            .state
            .session_id
            .unwrap()
    };
    let sid = start();
    let mut rx = engine.subscribe();
    let mut drain = || std::iter::from_fn(|| rx.try_recv().ok()).collect::<Vec<_>>();
    // Split each turn at the same boundary as the async coordinator.
    // Complete it on demand, without real audio, network requests or sleeps.
    let begin = |text: &str| {
        let mut st = engine.state.lock().unwrap();
        let (_, active, user_turn_id) = engine.begin_dispatch(&mut st, text, now_ms());
        assert!(active);
        VoiceDispatchResponse {
            action: "status_reply".into(),
            transcript: text.into(),
            spoken_response: format!("Answer to {text}"),
            user_turn_id,
            reply_turn_id: uuid::Uuid::new_v4().to_string(),
            user_created_at: ts_to_iso(now_ms()),
            reply_created_at: ts_to_iso(now_ms()),
            ..Default::default()
        }
    };
    let finish = |session: &str, reply| {
        engine.finish_dispatch(&db, session, true, None, reply, now_ms())
    };
    let transcript_only = |events: Vec<Value>| {
        assert_eq!(events.len(), 1, "Unexpected audio or state: {events:?}");
        assert_eq!(events[0]["type"], "voice.reply");
    };

    let old = begin("interrupted");
    engine.barge_in_inner(&db).unwrap();
    let counts: Vec<_> = drain()
        .into_iter()
        .filter_map(|frame| frame["bargeInCount"].as_u64())
        .collect();
    assert_eq!(counts, [0, 1, 1]);
    finish(&sid, old).unwrap();
    transcript_only(drain());
    let saved: String = db
        .with(|c| {
            Ok(c.query_row(
                "SELECT payload_json FROM voice_events WHERE session_id=?1 AND kind='dispatch'",
                [&sid],
                |r| r.get(0),
            )?)
        })
        .unwrap();
    let saved: Value = serde_json::from_str(&saved).unwrap();
    assert_eq!(saved["transcript"], "interrupted");
    assert_eq!(saved["spokenResponse"], "Answer to interrupted");

    for still_paused in [true, false] {
        let before_review = begin("before review");
        drain();
        engine
            .review_note(&sid, "note-1", "review_note_start")
            .unwrap();
        if !still_paused {
            engine
                .review_note(&sid, "note-1", "review_note_end")
                .unwrap();
        }
        finish(&sid, before_review).unwrap();
        transcript_only(drain());
        if still_paused {
            engine
                .review_note(&sid, "note-1", "review_note_cancel")
                .unwrap();
        }
    }

    let older = begin("older");
    let latest = begin("latest");
    drain();
    finish(&sid, older).unwrap();
    transcript_only(drain());
    assert_eq!(engine.state.lock().unwrap().session_state, "thinking");
    finish(&sid, latest).unwrap();
    let events = drain();
    assert_eq!(events.len(), 3);
    assert_eq!(events[1]["type"], "voice.tts_audio");
    assert_eq!(events[1]["text"], "Answer to latest");
    assert_eq!(events[2]["sessionState"], "listening");
    assert_eq!(events[2]["bargeInCount"], 1);

    let pending = begin("old call");
    engine.stop_session(&db, &vault, None).unwrap();
    drain();
    assert!(finish(&sid, pending.clone()).is_err());
    assert!(drain().is_empty());
    let replacement = start();
    let fresh = begin("new call");
    drain();
    assert!(finish(&sid, pending).is_err());
    assert!(drain().is_empty());
    finish(&replacement, fresh).unwrap();
    let events = drain();
    assert_eq!(events[1]["text"], "Answer to new call");
    assert_eq!(events[2]["bargeInCount"], 0);
    engine.stop_session(&db, &vault, None).unwrap();
    drop(db);
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn voice_config_ssrf_barge_in_snapshot_and_shield_gated_dispatch() {
    let _mode = crate::adapters::override_test_adapter_mode(true);
    let dir = std::env::temp_dir().join(format!("vc-voice-test-{}", uuid::Uuid::new_v4()));
    let db = Db::open_in_dir(&dir).unwrap();
    let settings = SettingsStore::new(dir.clone(), json!({}));
    let vault = SecretVault::new(dir.clone(), true);
    vault
        .set_secret(
            "VOICE_TEST_SECRET",
            "voice-secret-token-777",
            Some("global"),
            None,
        )
        .unwrap();
    let engine = VoiceEngine::new();

    // SSRF check blocks non-loopback Whisper/Piper URL
    let ssrf = engine.update_config(
        &db,
        &vault,
        PatchVoiceConfig {
            local_whisper_url: Some("https://evil.example.com".into()),
            ..Default::default()
        },
    );
    assert!(matches!(ssrf, Err(VoiceError::SsrfBlocked(_))));

    // Valid config persists & clamps speed
    let updated = engine
        .update_config(
            &db,
            &vault,
            PatchVoiceConfig {
                provider: Some("local_whisper_piper".into()),
                speaker: Some("af_heart".into()),
                speed: Some(1.25),
                duplex: Some(true),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(updated.config.provider, "local_whisper_piper");
    assert_eq!(updated.config.speaker, "af_heart");
    assert_eq!(updated.config.speed, 1.25);

    // Start session & barge-in
    let started = engine
        .start_session(&db, &vault, Some("proj_1"), None, None)
        .unwrap();
    assert!(started.state.active);
    assert_eq!(started.state.session_state, "listening");

    let barged = engine.barge_in(&db, &vault).unwrap();
    assert_eq!(barged.state.barge_in_count, 1);
    assert_eq!(barged.state.session_state, "listening");

    // External push intent is gated with Needs OK + secret scrubbed
    let gated = engine
        .dispatch_intent(
            &db,
            &settings,
            &vault,
            VoiceDispatchRequest {
                review_token: None,
                target: None,
                triage_item_id: None,
                project_id: Some("proj_1".into()),
                thread_id: None,
                transcript: "Push voice-secret-token-777 to production now".into(),
                gear: Some("VectoFlow".into()),
                require_confirm_on_external: true,
            },
        )
        .await
        .unwrap();
    assert_eq!(gated.action, "needs_ok_gated");
    let tri = gated.triage_item.unwrap();
    assert_eq!(tri.bucket, "Needs OK");
    assert!(!tri.summary.contains("voice-secret-token-777"));
    assert!(tri.summary.contains("***"));

    // Status readout answers from live snapshot
    let status_rep = engine
        .dispatch_intent(
            &db,
            &settings,
            &vault,
            VoiceDispatchRequest {
                review_token: None,
                target: None,
                triage_item_id: None,
                project_id: Some("proj_1".into()),
                thread_id: None,
                transcript: "What's waiting on me and what's our quota status?".into(),
                gear: None,
                require_confirm_on_external: true,
            },
        )
        .await
        .unwrap();
    assert_eq!(status_rep.action, "status_reply");
    assert!(status_rep.spoken_response.contains("Needs OK"));

    let stopped = engine.stop_session(&db, &vault, None).unwrap();
    assert!(!stopped.state.active);
    assert_eq!(stopped.state.session_state, "idle");
    assert!(!stopped.config.enabled);
    let card = stopped.transcript_card.unwrap();
    assert!(!card.turns.is_empty());
    let fetched = engine
        .get_session_transcript(&db, &vault, &card.session_id)
        .unwrap();
    assert_eq!(fetched.session_id, card.session_id);

    // WAV build + 16 kHz -> 24 kHz PCM resampler round-trip
    let samples_16k: Vec<u8> = (0..160i16)
        .flat_map(|i| (i.wrapping_mul(100)).to_le_bytes())
        .collect();
    let wav = pcm16_to_wav(&samples_16k, 16_000);
    let pcm24k = wav_to_pcm24k(&wav).unwrap();
    // 160 samples at 16 kHz = 10ms -> 240 samples at 24 kHz = 480 bytes
    assert_eq!(pcm24k.len(), 480);

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn voice_orchestration_gear_client_actions_steering_and_quota_pacing() {
    let _adapter_mode = crate::adapters::override_test_adapter_mode(true);
    let dir = std::env::temp_dir().join(format!("vc-voice-orch-{}", uuid::Uuid::new_v4()));
    let db = Db::open_in_dir(&dir).unwrap();
    let settings = SettingsStore::new(dir.clone(), json!({}));
    let vault = SecretVault::new(dir.clone(), true);
    let engine = VoiceEngine::new();

    let now = now_ms();
    db.with(|c| {
        c.execute(
            "INSERT INTO projects (id, name, path, created_at, updated_at)
             VALUES ('proj_v1', 'Demo App', '/tmp/demo', ?1, ?1)",
            params![now],
        )?;
        c.execute(
            "INSERT INTO threads (id, project_id, title, mode, model, effort, shield_mode, worktree_path, branch, status, triage_status, provider, created_at, updated_at)
             VALUES ('thr_v1', 'proj_v1', 'Main', 'Quick', 'claude-sonnet-4-6', 'medium', 'Balanced', 'main', 'main', 'idle', 'Active', 'claude', ?1, ?1)",
            params![now],
        )?;
        Ok(())
    })
    .unwrap();

    // 1. Mode switch (English + Spanish)
    let sw = engine
        .dispatch_intent(
            &db,
            &settings,
            &vault,
            VoiceDispatchRequest {
                review_token: None,
                target: None,
                triage_item_id: None,
                project_id: Some("proj_v1".into()),
                thread_id: Some("thr_v1".into()),
                transcript: "Switch to orchestrator mode".into(),
                gear: None,
                require_confirm_on_external: true,
            },
        )
        .await
        .unwrap();
    assert_eq!(sw.action, "gear_changed");
    assert_eq!(
        sw.client_action,
        Some(json!({ "type": "set_gear", "gear": "Orchestrator" }))
    );
    let db_gear: String = db
        .with(|c| {
            Ok(
                c.query_row("SELECT mode FROM threads WHERE id = 'thr_v1'", [], |r| {
                    r.get(0)
                })?,
            )
        })
        .unwrap();
    assert_eq!(db_gear, "Orchestrator");

    let sw_es = engine
        .dispatch_intent(
            &db,
            &settings,
            &vault,
            VoiceDispatchRequest {
                review_token: None,
                target: None,
                triage_item_id: None,
                project_id: Some("proj_v1".into()),
                thread_id: Some("thr_v1".into()),
                transcript: "Cambiar a modo rápido".into(),
                gear: None,
                require_confirm_on_external: true,
            },
        )
        .await
        .unwrap();
    assert_eq!(
        sw_es.client_action,
        Some(json!({ "type": "set_gear", "gear": "Quick" }))
    );

    // 2. Browser, Screen, Panel, Settings client_action shapes
    let brw = engine
        .dispatch_intent(
            &db,
            &settings,
            &vault,
            VoiceDispatchRequest {
                review_token: None,
                target: None,
                triage_item_id: None,
                project_id: Some("proj_v1".into()),
                thread_id: Some("thr_v1".into()),
                transcript: "Open github.com in browser".into(),
                gear: None,
                require_confirm_on_external: true,
            },
        )
        .await
        .unwrap();
    assert_eq!(
        brw.client_action,
        Some(json!({ "type": "open_browser", "url": "https://github.com" }))
    );

    let scr = engine
        .dispatch_intent(
            &db,
            &settings,
            &vault,
            VoiceDispatchRequest {
                review_token: None,
                target: None,
                triage_item_id: None,
                project_id: Some("proj_v1".into()),
                thread_id: Some("thr_v1".into()),
                transcript: "Inspect my screen please".into(),
                gear: None,
                require_confirm_on_external: true,
            },
        )
        .await
        .unwrap();
    assert_eq!(scr.client_action, Some(json!({ "type": "inspect_screen" })));
    assert!(scr.spoken_response.contains("Choose Inspect PC screen"));
    assert!(brw.spoken_response.contains("choose Go"));

    let exp = engine
        .dispatch_intent(
            &db,
            &settings,
            &vault,
            VoiceDispatchRequest {
                review_token: None,
                target: None,
                triage_item_id: None,
                project_id: Some("proj_v1".into()),
                thread_id: Some("thr_v1".into()),
                transcript: "Expand right panel to full view".into(),
                gear: None,
                require_confirm_on_external: true,
            },
        )
        .await
        .unwrap();
    assert_eq!(
        exp.client_action,
        Some(json!({ "type": "expand_panel", "expanded": true }))
    );

    let rst = engine
        .dispatch_intent(
            &db,
            &settings,
            &vault,
            VoiceDispatchRequest {
                review_token: None,
                target: None,
                triage_item_id: None,
                project_id: Some("proj_v1".into()),
                thread_id: Some("thr_v1".into()),
                transcript: "Exit full view and restore split view".into(),
                gear: None,
                require_confirm_on_external: true,
            },
        )
        .await
        .unwrap();
    assert_eq!(
        rst.client_action,
        Some(json!({ "type": "expand_panel", "expanded": false }))
    );

    let pv = engine
        .dispatch_intent(
            &db,
            &settings,
            &vault,
            VoiceDispatchRequest {
                review_token: None,
                target: None,
                triage_item_id: None,
                project_id: Some("proj_v1".into()),
                thread_id: Some("thr_v1".into()),
                transcript: "Open password vault".into(),
                gear: None,
                require_confirm_on_external: true,
            },
        )
        .await
        .unwrap();
    assert_eq!(
        pv.client_action,
        Some(json!({ "type": "open_settings", "section": "vault" }))
    );

    // 3. Idle task dispatch emits run_thread client_action
    let idle_task = engine
        .dispatch_intent(
            &db,
            &settings,
            &vault,
            VoiceDispatchRequest {
                review_token: None,
                target: None,
                triage_item_id: None,
                project_id: Some("proj_v1".into()),
                thread_id: Some("thr_v1".into()),
                transcript: "Review the readme file".into(),
                gear: Some("Orchestrator".into()),
                require_confirm_on_external: true,
            },
        )
        .await
        .unwrap();
    assert_eq!(idle_task.action, "thread_dispatched");
    assert!(!idle_task.steered);
    assert_eq!(
        idle_task.client_action,
        Some(json!({
            "type": "run_thread",
            "threadId": "thr_v1",
            "prompt": "Review the readme file"
        }))
    );

    // 4. Mid-run live steering when a running row exists in runs
    db.with(|c| {
        c.execute(
            "INSERT INTO runs (id, project_id, thread_id, gear, provider, model, status, started_at)
             VALUES ('run_live1', 'proj_v1', 'thr_v1', 'Orchestrator', 'claude', 'claude-sonnet-4-6', 'running', ?1)",
            params![now],
        )?;
        Ok(())
    })
    .unwrap();

    let steered = engine
        .dispatch_intent(
            &db,
            &settings,
            &vault,
            VoiceDispatchRequest {
                review_token: None,
                target: None,
                triage_item_id: None,
                project_id: Some("proj_v1".into()),
                thread_id: Some("thr_v1".into()),
                transcript: "Also check the dark theme contrast".into(),
                gear: None,
                require_confirm_on_external: true,
            },
        )
        .await
        .unwrap();
    assert!(steered.steered);
    assert_eq!(
        steered.spoken_response,
        "I queued that update for the next step in this conversation."
    );
    let queued = crate::commands::list_queued_steers(&db, "thr_v1");
    assert!(
        queued
            .iter()
            .any(|q| q.content.contains("dark theme contrast"))
    );

    // No implicit stop, cross-project steer, or cancellation of a sibling chat.
    assert!(!detect_stop_run_intent("do not stop the current run"));
    assert!(active_voice_run(&db, None, "proj_v1").unwrap().is_none());
    assert!(
        active_voice_run(&db, Some("thr_v1"), "elsewhere")
            .unwrap()
            .is_none()
    );
    let cancel_signal = engine.run_registry.register("run_live1");
    let mut events = engine.run_events.subscribe();

    // 5. Stop/cancel active run via voice
    let stopped = engine
        .dispatch_intent(
            &db,
            &settings,
            &vault,
            VoiceDispatchRequest {
                review_token: None,
                target: None,
                triage_item_id: None,
                project_id: Some("proj_v1".into()),
                thread_id: Some("thr_v1".into()),
                transcript: "Stop the current run".into(),
                gear: None,
                require_confirm_on_external: true,
            },
        )
        .await
        .unwrap();
    assert_eq!(stopped.action, "run_canceled");
    assert!(*cancel_signal.borrow());
    assert_eq!(events.try_recv().unwrap()["type"], "run.canceled");
    let run_status: String = db
        .with(|c| {
            Ok(
                c.query_row("SELECT status FROM runs WHERE id = 'run_live1'", [], |r| {
                    r.get(0)
                })?,
            )
        })
        .unwrap();
    assert_eq!(run_status, "canceled");

    // 6. Quota pacing spoken summary includes 5h + weekly + pace_note with no markdown
    let paced_plan = PlanQuota {
        provider: "claude".into(),
        label: "Claude".into(),
        status: "ok".into(),
        five_hour_used_pct: Some(68.0),
        five_hour_remaining_pct: Some(32.0),
        five_hour_reset_at: Some((Utc::now() + chrono::Duration::hours(2)).to_rfc3339()),
        weekly_used_pct: Some(41.0),
        weekly_remaining_pct: Some(59.0),
        weekly_reset_at: Some((Utc::now() + chrono::Duration::days(3)).to_rfc3339()),
        pacing: "fast".into(),
        detail: "Live".into(),
        pace_note: Some("At this pace, 5h window hits 100% in ~35m (before reset)".into()),
    };
    let raw_plan = serde_json::to_string(&paced_plan).unwrap();
    db.with(|c| {
        c.execute(
            "INSERT INTO quota_readings (provider, billing, status, plan_type, five_hour_used, weekly_used, raw_json, note, read_at)
             VALUES ('claude', 'subscription', 'ok', '', 68.0, 41.0, ?1, 'Live', ?2)",
            params![raw_plan, now],
        )?;
        Ok(())
    })
    .unwrap();

    let q_rep = engine
        .dispatch_intent(
            &db,
            &settings,
            &vault,
            VoiceDispatchRequest {
                review_token: None,
                target: None,
                triage_item_id: None,
                project_id: Some("proj_v1".into()),
                thread_id: Some("thr_v1".into()),
                transcript: "What are my quota limits and pacing?".into(),
                gear: None,
                require_confirm_on_external: true,
            },
        )
        .await
        .unwrap();
    assert_eq!(q_rep.action, "status_reply");
    assert!(q_rep.spoken_response.contains("five-hour limit"));
    assert!(q_rep.spoken_response.contains("weekly limit"));
    assert!(q_rep.spoken_response.contains("35 minutes"));
    assert!(!q_rep.spoken_response.contains('`'));
    assert!(!q_rep.spoken_response.contains("**"));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn gemini_key_recognition_updates_flags_and_bridge_across_scopes() {
    let _adapter_mode = crate::adapters::override_test_adapter_mode(false);

    let dir = std::env::temp_dir().join(format!("vc-voice-gemkey-{}", uuid::Uuid::new_v4()));
    let vault = SecretVault::new(dir.clone(), true);
    let engine = VoiceEngine::new();
    let cfg = PersistedVoiceConfig {
        provider: "gemini_live".into(),
        ..Default::default()
    };

    let flags_before = engine.keychain_flags(&vault);
    assert!(!flags_before.gemini_live);
    let bridge_before = engine.bridge_info(&cfg, &flags_before);
    assert!(!bridge_before.ready);
    assert_eq!(bridge_before.transport, "browser_fallback");

    // Project-scoped Gemini key is recognized immediately across scopes
    vault
        .set_secret(
            "GEMINI_API_KEY",
            "AIzaSyProjectKeyTest1234",
            Some("project"),
            Some("proj_1"),
        )
        .unwrap();
    let flags_proj = engine.keychain_flags(&vault);
    assert!(flags_proj.gemini_live);
    assert_eq!(
        lookup_voice_key(&vault, &["GEMINI_API_KEY"]).as_deref(),
        Some("AIzaSyProjectKeyTest1234")
    );

    // Global Gemini key takes precedence over project-scoped key
    vault
        .set_secret(
            "GEMINI_API_KEY",
            "AIzaSyGlobalKeyTest5678",
            Some("global"),
            None,
        )
        .unwrap();
    let flags_global = engine.keychain_flags(&vault);
    assert!(flags_global.gemini_live);
    assert_eq!(
        lookup_voice_key(&vault, &["GEMINI_API_KEY"]).as_deref(),
        Some("AIzaSyGlobalKeyTest5678")
    );
    let bridge_after = engine.bridge_info(&cfg, &flags_global);
    assert!(bridge_after.ready);
    assert_eq!(bridge_after.transport, "gemini_live_ws");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn gemini_live_outbound_frames_and_binary_json_decoding_work() {
    let masker = SecretMasker::new();
    masker.add_secret("secret_tok_999");

    let audio_frame = gemini_audio_frame(&[1u8, 2, 3, 4], 16_000);
    assert!(
        audio_frame
            .get("realtimeInput")
            .and_then(|r| r.get("audio"))
            .is_some()
    );
    assert!(audio_frame["realtimeInput"].get("mediaChunks").is_none());
    assert_eq!(
        audio_frame["realtimeInput"]["audio"]["mimeType"],
        "audio/pcm;rate=16000"
    );

    let commit_frame = gemini_commit_frame();
    assert_eq!(commit_frame["realtimeInput"]["audioStreamEnd"], json!(true));
    assert!(commit_frame.get("clientContent").is_none());

    // Google Gemini Live sends serverContent UTF-8 JSON inside Binary WebSocket frames
    let sample_pcm = vec![10u8, 20, 30, 40];
    let gem_bin = json!({
        "serverContent": {
            "inputTranscription": { "text": "Hello with secret_tok_999" },
            "outputTranscription": { "text": "Hi there!" },
            "modelTurn": {
                "parts": [
                    {
                        "text": "**Thinking Process**\nInternal hidden reasoning that must never appear.",
                        "thought": true
                    },
                    {
                        "inlineData": {
                            "mimeType": "audio/pcm;rate=24000",
                            "data": B64.encode(&sample_pcm)
                        }
                    }
                ]
            },
            "interrupted": true
        }
    })
    .to_string()
    .into_bytes();

    let decoded = decode_upstream_binary_or_text(&gem_bin, &masker);
    assert!(
        matches!(decoded.first(), Some(UpstreamVoiceOut::Transcript(t)) if t.contains("***") && !t.contains("secret_tok_999"))
    );
    assert!(
        decoded
            .iter()
            .any(|e| matches!(e, UpstreamVoiceOut::ReplyText(r) if r == "Hi there!"))
    );
    assert!(!decoded.iter().any(|e| matches!(e, UpstreamVoiceOut::ReplyText(r) if r.contains("Thinking Process") || r.contains("Internal hidden"))));
    assert!(
        decoded
            .iter()
            .any(|e| matches!(e, UpstreamVoiceOut::AudioPcm(p) if p == &sample_pcm))
    );
    assert!(
        decoded
            .iter()
            .any(|e| matches!(e, UpstreamVoiceOut::BargeInAck))
    );

    // Raw non-JSON binary PCM bytes still pass straight through untouched
    let raw_pcm = vec![0x11u8, 0x22, 0x33, 0x44];
    let decoded_pcm = decode_upstream_binary_or_text(&raw_pcm, &masker);
    assert_eq!(decoded_pcm.len(), 1);
    assert!(matches!(&decoded_pcm[0], UpstreamVoiceOut::AudioPcm(p) if p == &raw_pcm));
}

#[tokio::test]
async fn gemini_4_live_model_and_voice_catalog_cover_all_voices() {
    assert_eq!(gemini_live_model(), "models/gemini-4-live");
    assert_eq!(
        gemini_thinking_config("models/gemini-4-live"),
        json!({ "thinkingLevel": "MINIMAL" })
    );
    assert_eq!(
        gemini_thinking_config("models/gemini-2.5-flash-native-audio-preview-12-2025"),
        json!({ "thinkingBudget": 0 })
    );

    let dir = std::env::temp_dir().join(format!("vc-voice-cat-{}", uuid::Uuid::new_v4()));
    let db = Db::open_in_dir(&dir).unwrap();
    let vault = SecretVault::new(dir.clone(), true);
    let engine = VoiceEngine::new();

    let gem = engine.list_voices(&db, &vault, Some("gemini_live")).await;
    assert_eq!(gem.provider, "gemini_live");
    assert_eq!(gem.model, "models/gemini-4-live");
    assert_eq!(gem.voices.len(), 30);
    for required in ["Kore", "Puck", "Sulafat", "Zephyr", "Zubenelgenubi"] {
        assert!(
            gem.voices.iter().any(|v| v.id == required && v.classic),
            "missing classic Gemini voice {required}"
        );
    }

    let oai = engine
        .list_voices(&db, &vault, Some("openai_realtime"))
        .await;
    assert_eq!(oai.voices.len(), 10);
    assert!(oai.voices.iter().any(|v| v.id == "marin"));
    assert!(oai.voices.iter().any(|v| v.id == "cedar"));

    let xai = engine.list_voices(&db, &vault, Some("xai_realtime")).await;
    assert_eq!(xai.voices.len(), 5);
    assert!(xai.voices.iter().any(|v| v.id == "rex"));

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn realtime_providers_never_emit_browser_tts_frames() {
    let _mode = crate::adapters::override_test_adapter_mode(true);
    let dir = std::env::temp_dir().join(format!("vc-rt-boundary-{}", uuid::Uuid::new_v4()));
    let db = Db::open_in_dir(&dir).unwrap();
    let settings = SettingsStore::new(dir.clone(), json!({}));
    let vault = SecretVault::new(dir.clone(), true);
    let engine = VoiceEngine::new();
    for provider in ["gemini_live", "openai_realtime", "xai_realtime"] {
        assert!(is_realtime_provider(provider));
        engine
            .update_config(
                &db,
                &vault,
                PatchVoiceConfig {
                    provider: Some(provider.into()),
                    enabled: Some(true),
                    ..Default::default()
                },
            )
            .unwrap();
        let sid = engine
            .start_session(&db, &vault, None, None, Some(provider))
            .unwrap()
            .state
            .session_id
            .unwrap();
        let mut rx = engine.subscribe();
        let req = session_request(&db, &sid, "Status?").unwrap().unwrap();
        let _ = engine.dispatch_intent(&db, &settings, &vault, req).await.unwrap();
        let events: Vec<Value> = std::iter::from_fn(|| rx.try_recv().ok()).collect();
        assert!(
            !events.iter().any(|e| e["type"] == "voice.tts_audio" && e["mode"] == "browser"),
            "realtime provider {provider} must never emit browser tts_audio: {events:?}"
        );
        engine.stop_session(&db, &vault, None).unwrap();
    }
    assert!(!is_realtime_provider("local_whisper_piper"));
    drop(db);
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn gemini_live_voice_filter_excludes_cloud_tts_and_preview_voice_routes_cleanly() {
    let raw = vec![
        json!({ "id": "Zephyr", "display_name": "Zephyr", "gender": "Female", "description": "Bright and breezy" }),
        json!({ "id": "en-US-Chirp3-HD-Zephyr", "display_name": "Chirp3 HD Zephyr", "gender": "Female" }),
        json!({ "id": "en-US-Wavenet-A", "display_name": "WaveNet A", "gender": "Male" }),
        json!({ "id": "en-US-Studio-O", "display_name": "Studio O", "gender": "Female" }),
    ];
    let filtered = super::upstream::filter_and_merge_gemini_live_voices(&raw);
    assert_eq!(filtered.len(), 30);
    assert!(filtered.iter().all(|v| v.classic && !v.id.contains('-')));
    let zephyr = filtered.iter().find(|v| v.id == "Zephyr").unwrap();
    assert_eq!(zephyr.style, "Bright and breezy");

    let dir = std::env::temp_dir().join(format!("vc-preview-test-{}", uuid::Uuid::new_v4()));
    let db = Db::open_in_dir(&dir).unwrap();
    let vault = SecretVault::new(dir.clone(), true);
    let engine = VoiceEngine::new();

    // xAI Realtime returns a clear honest message (never silent failure)
    let xai_err = engine
        .preview_voice(&db, &vault, Some("xai_realtime"), Some("eve"), "Hello", None, false)
        .await
        .unwrap_err();
    assert!(xai_err.contains("xAI Realtime"));

    // Cloud providers short-circuit deterministically in test adapter mode
    {
        let _mode = crate::adapters::override_test_adapter_mode(true);
        let (prov, spk, pcm) = engine
            .preview_voice(&db, &vault, Some("gemini_live"), Some("Puck"), "Hi there", None, false)
            .await
            .unwrap();
        assert_eq!(prov, "gemini_live");
        assert_eq!(spk, "Puck");
        assert!(!pcm.is_empty() && pcm.len().is_multiple_of(2));

        let (oai_prov, oai_spk, oai_pcm) = engine
            .preview_voice(&db, &vault, Some("openai_realtime"), Some("marin"), "Hi there", None, false)
            .await
            .unwrap();
        assert_eq!(oai_prov, "openai_realtime");
        assert_eq!(oai_spk, "marin");
        assert!(!oai_pcm.is_empty() && oai_pcm.len().is_multiple_of(2));

        // Local preview MUST NOT short-circuit in test adapter mode (so loopback/missing-pack checks run)
        let local_err = engine
            .preview_voice(&db, &vault, None, None, "Hello", Some("built_in"), true)
            .await
            .unwrap_err();
        assert!(!local_err.is_empty());
    }

    // Outside test adapter mode, missing cloud API keys return plain-English errors
    let gem_err = engine
        .preview_voice(&db, &vault, Some("gemini_live"), Some("Kore"), "Hello", None, false)
        .await
        .unwrap_err();
    assert!(gem_err.contains("Gemini API key"));

    drop(db);
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn gemini_preview_frames_and_persistent_disk_cache_survive_restart_and_prune() {
    // 1. Verify 1-turn Gemini Live WS preview frames & REST TTS model priority order
    assert_eq!(
        super::upstream::GEMINI_REST_TTS_MODELS,
        &[
            "gemini-3.8-flash-lite-tts",
            "gemini-3.8-flash-tts",
            "gemini-2.5-flash-preview-tts",
        ]
    );
    let setup = super::upstream::gemini_live_preview_setup_frame("models/gemini-4-live", "Kore");
    assert_eq!(setup["setup"]["model"], "models/gemini-4-live");
    assert_eq!(
        setup["setup"]["generationConfig"]["speechConfig"]["voiceConfig"]["prebuiltVoiceConfig"]["voiceName"],
        "Kore"
    );
    assert_eq!(
        setup["setup"]["generationConfig"]["thinkingConfig"]["thinkingLevel"],
        "MINIMAL"
    );
    let turn = super::upstream::gemini_live_preview_turn_frame("Hi, I'm Kore, ready when you are.");
    assert_eq!(turn["clientContent"]["turnComplete"], true);
    assert_eq!(
        turn["clientContent"]["turns"][0]["parts"][0]["text"],
        "Hi, I'm Kore, ready when you are."
    );

    // 2. Verify persistent disk cache write -> hit from a brand-new VoiceEngine (no API key needed!)
    let dir = std::env::temp_dir().join(format!("vc-preview-disk-{}", uuid::Uuid::new_v4()));
    let db = Db::open_in_dir(&dir).unwrap();
    let vault = SecretVault::new(dir.clone(), true);
    let sample_pcm = vec![0x12u8, 0x34, 0x56, 0x78, 0x9A, 0xBC];
    let text = "Hi, I'm Kore, ready when you are.";
    super::session::disk_preview_write_capped(
        &dir,
        "gemini_live",
        "gemini_live",
        "Kore",
        text,
        &sample_pcm,
        100,
    );
    let expected_path =
        super::session::disk_preview_path(&dir, "gemini_live", "gemini_live", "Kore", text);
    assert!(expected_path.is_file());
    let file_name = expected_path.file_name().unwrap().to_string_lossy();
    assert!(file_name.starts_with("gemini_live-Kore-") && file_name.ends_with(".pcm"));

    let fresh_engine = VoiceEngine::new();
    let (prov, spk, loaded) = fresh_engine
        .preview_voice(&db, &vault, Some("gemini_live"), Some("Kore"), text, None, false)
        .await
        .unwrap();
    assert_eq!(prov, "gemini_live");
    assert_eq!(spk, "Kore");
    assert_eq!(loaded, sample_pcm);

    // 3. Verify cap/pruning trims excess files down to max_files
    for i in 0..5 {
        let sp = format!("Voice{i}");
        super::session::disk_preview_write_capped(
            &dir,
            "gemini_live",
            "gemini_live",
            &sp,
            text,
            &sample_pcm,
            3,
        );
        std::thread::sleep(Duration::from_millis(15));
    }
    let pcm_count = std::fs::read_dir(dir.join("voice-previews-v1"))
        .unwrap()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().ends_with(".pcm"))
        .count();
    assert_eq!(pcm_count, 3);

    drop(db);
    let _ = std::fs::remove_dir_all(dir);
}
