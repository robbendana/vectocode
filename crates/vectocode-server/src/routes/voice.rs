use crate::*;

// =========================================================================
// 12. Phase 3 Live Voice Command Center
// =========================================================================

pub(crate) async fn get_voice_status(State(state): State<Arc<AppState>>) -> Json<Value> {
    let status = state.voice.status_async(&state.db, &state.vault).await;
    Json(serde_json::to_value(status).unwrap_or_default())
}

#[derive(Deserialize)]
pub(crate) struct VoiceVoicesQuery {
    provider: Option<String>,
}

pub(crate) async fn get_voice_voices(
    State(state): State<Arc<AppState>>,
    Query(q): Query<VoiceVoicesQuery>,
) -> ApiResult {
    let catalog = state
        .voice
        .list_voices(&state.db, &state.vault, q.provider.as_deref())
        .await;
    Ok(Json(serde_json::to_value(catalog).unwrap_or_default()))
}

pub(crate) async fn put_voice_config(
    State(state): State<Arc<AppState>>,
    Json(req): Json<PatchVoiceConfig>,
) -> ApiResult {
    let status = state
        .voice
        .update_config_async(&state.db, &state.vault, req)
        .await?;
    Ok(Json(serde_json::to_value(status).unwrap_or_default()))
}

pub(crate) async fn get_voice_snapshot(State(state): State<Arc<AppState>>) -> Json<Value> {
    let snap = state.voice.build_snapshot(&state.db, &state.vault).await;
    Json(serde_json::to_value(snap).unwrap_or_default())
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub(crate) struct VoiceStartReq {
    project_id: Option<String>,
    thread_id: Option<String>,
    provider: Option<String>,
}

pub(crate) async fn post_voice_session_start(
    State(state): State<Arc<AppState>>,
    body: Option<Json<VoiceStartReq>>,
) -> ApiResult {
    let req = body.map(|Json(v)| v).unwrap_or_default();
    let status = state
        .voice
        .start_session_async(
            &state.db,
            &state.vault,
            req.project_id.as_deref(),
            req.thread_id.as_deref(),
            req.provider.as_deref(),
        )
        .await?;
    if let Some(ref tid) = req.thread_id {
        state.broadcast(json!({ "type": "thread.updated", "threadId": tid }));
    }
    Ok(Json(serde_json::to_value(status).unwrap_or_default()))
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub(crate) struct VoiceStopReq {
    thread_id: Option<String>,
    session_id: Option<String>,
}

pub(crate) async fn post_voice_session_stop(
    State(state): State<Arc<AppState>>,
    body: Option<Json<VoiceStopReq>>,
) -> ApiResult {
    let req = body.map(|Json(v)| v).unwrap_or_default();
    let tid = req.thread_id;
    let status = state
        .voice
        .stop_session_if_current(
            &state.db,
            &state.vault,
            tid.as_deref(),
            req.session_id.as_deref(),
        )
        .await?;
    if let Some(ref thread_id) = tid {
        state.broadcast(json!({ "type": "thread.updated", "threadId": thread_id }));
    }
    Ok(Json(serde_json::to_value(status).unwrap_or_default()))
}

pub(crate) async fn get_voice_session_transcript(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
) -> ApiResult {
    let card = state
        .voice
        .get_session_transcript(&state.db, &state.vault, &id)?;
    Ok(Json(json!({ "transcriptCard": card })))
}

pub(crate) async fn post_voice_barge_in(State(state): State<Arc<AppState>>) -> ApiResult {
    let status = state.voice.barge_in_async(&state.db, &state.vault).await?;
    Ok(Json(serde_json::to_value(status).unwrap_or_default()))
}

pub(crate) async fn post_voice_dispatch(
    State(state): State<Arc<AppState>>,
    Json(req): Json<VoiceDispatchRequest>,
) -> ApiResult {
    let res = state
        .voice
        .dispatch_intent(&state.db, &state.settings, &state.vault, req)
        .await?;
    if let Some(ref tri) = res.triage_item {
        state.broadcast(json!({ "type": "triage.updated", "projectId": tri.project_id }));
    }
    if let Some(ref tid) = res.thread_id {
        state.broadcast(json!({ "type": "thread.updated", "threadId": tid }));
    }
    Ok(Json(serde_json::to_value(res).unwrap_or_default()))
}

pub(crate) async fn post_voice_revision(
    State(state): State<Arc<AppState>>,
    Json(input): Json<vectocode_core::review::board::RevisionInput>,
) -> ApiResult {
    let result = state
        .voice
        .revise_wireframe(&state.db, &state.settings, &state.vault, input)
        .await?;
    state.broadcast(
        json!({"type":"artifact.updated","artifactId":result["artifact"]["id"],"status":"pending"}),
    );
    Ok(Json(result))
}

pub(crate) async fn post_voice_workspace(
    State(state): State<Arc<AppState>>,
    Json(req): Json<vectocode_core::voice::WorkspaceVoiceControl>,
) -> ApiResult {
    let result = state
        .voice
        .control_workspace(&state.db, &state.settings, &state.vault, req)?;
    Ok(Json(result))
}

pub(crate) async fn ws_voice(ws: WebSocketUpgrade, State(state): State<Arc<AppState>>) -> Response {
    ws.on_upgrade(move |socket| handle_voice_ws(socket, state))
}

/// Every local reply, including typed commands and summaries, has one
/// synthesis path. A barge-in invalidates late audio and fallback speech.
async fn send_voice_ws(tx: &tokio::sync::mpsc::Sender<WsMessage>, msg: WsMessage, ctx: &str) {
    if let Err(err) = tx.send(msg).await {
        tracing::warn!(error = %err, context = ctx, "voice websocket channel send failed");
    }
}

async fn send_voice_json(tx: &tokio::sync::mpsc::Sender<WsMessage>, payload: Value, ctx: &str) {
    send_voice_ws(tx, WsMessage::Text(payload.to_string().into()), ctx).await;
}

pub(crate) fn queue_local_voice_reply(
    state: Arc<AppState>,
    tx: tokio::sync::mpsc::Sender<WsMessage>,
    generation: Arc<std::sync::atomic::AtomicU64>,
    session: String,
    text: String,
) {
    let original = generation.load(std::sync::atomic::Ordering::SeqCst);
    tokio::spawn(async move {
        let cfg = state.voice.load_config(&state.db);
        if !state.voice.accepts_audio(&session)
            || !cfg.enabled
            || cfg.provider != "local_whisper_piper"
        {
            return;
        }
        let pcm = cfg.speak_local(&state.db.data_dir, &text).await;
        if !state.voice.accepts_audio(&session)
            || generation.load(std::sync::atomic::Ordering::SeqCst) != original
        {
            return;
        }
        let message = match pcm {
            Ok(pcm) => WsMessage::Binary(pcm.into()),
            Err(_) => WsMessage::Text(json!({
                "type":"voice.error", "message":"Local speech is unavailable. Read the reply in your transcript."
            }).to_string().into()),
        };
        send_voice_ws(&tx, message, "local_voice_reply").await;
    });
}

// An older PCM client can omit "target". Snapshot its original call now,
// never the chat that happens to be current when transcription finishes.
pub(crate) fn socket_request(state: &AppState, session: &str, frame: &Value) -> Option<VoiceDispatchRequest> {
    if !state.voice.owns_session(session) {
        return None;
    }
    let mut req = vectocode_core::voice::session_request(&state.db, session, "").ok()??;
    let pid = frame["projectId"].as_str();
    let tid = frame["threadId"].as_str().filter(|s| !s.is_empty());
    if pid.is_some() && pid != req.project_id.as_deref()
        || tid.is_some() && tid != req.thread_id.as_deref()
        || frame["gear"]
            .as_str()
            .zip(req.gear.as_deref())
            .is_some_and(|(a, b)| a != b)
    {
        return None;
    }
    if let Some(value) = frame.get("target") {
        let target: vectocode_core::voice::VoiceTurnTarget =
            serde_json::from_value(value.clone()).ok()?;
        if target.session_id != session {
            return None;
        }
        req.target = Some(target);
    }
    if let Some(id) = frame["triageItemId"].as_str() {
        // Decisions always need an explicit current chat selected in the UI.
        if pid.is_none() || tid.is_none() {
            return None;
        }
        req.triage_item_id = Some(id.into());
        req.review_token = frame["reviewToken"].as_str().map(str::to_string);
    }
    if req.gear.is_none() {
        req.gear = frame["gear"].as_str().map(str::to_string);
    }
    Some(req)
}

pub(crate) async fn handle_voice_ws(socket: WebSocket, state: Arc<AppState>) {
    let mut rx = state.voice.subscribe();
    let (mut sender, mut receiver) = socket.split();

    let initial = state.voice.status_async(&state.db, &state.vault).await;
    if let Err(err) = sender
        .send(WsMessage::Text(
            json!({
                "type": "voice.state",
                "sessionState": initial.state.session_state,
                "sessionId": initial.state.session_id,
                "active": initial.state.active,
                "bargeInCount": initial.state.barge_in_count
            })
            .to_string()
            .into(),
        ))
        .await
    {
        tracing::warn!(error = %err, "failed to send initial voice.state frame");
        return;
    }
    if let Err(err) = sender
        .send(WsMessage::Text(
            json!({
                "type": "voice.bridge",
                "transport": initial.bridge.transport,
                "ready": initial.bridge.ready,
                "sampleRate": initial.bridge.sample_rate,
                "detail": initial.bridge.detail
            })
            .to_string()
            .into(),
        ))
        .await
    {
        tracing::warn!(error = %err, "failed to send initial voice.bridge frame");
        return;
    }

    let Some(session) = initial
        .state
        .session_id
        .clone()
        .filter(|sid| state.voice.owns_session(sid))
    else {
        if let Err(err) = sender.send(WsMessage::Close(None)).await {
            tracing::warn!(error = %err, "failed to send close frame on unowned voice socket");
        }
        return;
    };
    let (direct_tx, mut direct_rx) = tokio::sync::mpsc::channel::<WsMessage>(64);

    // Attempt to connect real outbound cloud Realtime WS bridge when configured
    let (up_tx, mut up_rx) = tokio::sync::mpsc::channel::<UpstreamVoiceOut>(64);
    let mut cfg_now = state.voice.load_config(&state.db);
    if !cfg_now.enabled
        || cfg_now.provider != initial.config.provider
        || !state.voice.owns_session(&session)
    {
        return;
    }
    if let Some(speaker) = initial.state.active_speaker {
        // Reconnecting a socket must not cut an existing realtime call over to
        // the saved speaker for the next call.
        cfg_now.speaker = speaker;
    }
    let mut upstream: Option<RealtimeUpstreamBridge> =
        if state.voice.accepts_audio(&session) && cfg_now.provider != "local_whisper_piper" {
            match RealtimeUpstreamBridge::connect(&cfg_now, &state.vault, up_tx).await {
                Ok(bridge) => Some(bridge),
                Err(err_msg) => {
                    send_voice_json(
                        &direct_tx,
                        json!({ "type": "voice.error", "message": err_msg }),
                        "upstream_connect_error",
                    )
                    .await;
                    None
                }
            }
        } else {
            None
        };

    let desktop = voice_coordinator::Desktop::default();
    let (tool_tx, tool_rx) = tokio::sync::mpsc::channel(8);
    let coordinator = cfg_now.workspace_coordinator;
    let tool_task = upstream.clone().filter(|_| coordinator).map(|bridge| {
        tokio::spawn(voice_coordinator::serve(
            state.clone(),
            session.clone(),
            bridge,
            direct_tx.clone(),
            desktop.clone(),
            tool_rx,
        ))
    });
    let state_up = state.clone();
    let upstream_session = session.clone();
    let direct_up_tx = direct_tx.clone();
    let up_forward_task = tokio::spawn(async move {
        while let Some(ev) = up_rx.recv().await {
            if !state_up.voice.accepts_audio(&upstream_session) {
                break;
            }
            match ev {
                UpstreamVoiceOut::Tools(calls) => {
                    if coordinator && tool_tx.try_send(calls).is_err() {
                        send_voice_json(
                            &direct_up_tx,
                            json!({"type":"voice.error","message":"Too many workspace requests. Check progress before retrying."}),
                            "tools_backpressure",
                        )
                        .await;
                    }
                }
                UpstreamVoiceOut::AudioPcm(pcm) => {
                    send_voice_ws(&direct_up_tx, WsMessage::Binary(pcm.into()), "upstream_pcm").await;
                }
                UpstreamVoiceOut::Transcript(text) => {
                    let action = if coordinator {
                        Ok(None)
                    } else {
                        vectocode_core::voice::realtime_request(
                            &state_up.db,
                            &upstream_session,
                            &text,
                        )
                    };
                    let mut payload = match action {
                        Ok(Some(req)) => match state_up
                            .voice
                            .dispatch_intent(&state_up.db, &state_up.settings, &state_up.vault, req)
                            .await
                        {
                            Ok(rep) => {
                                let mut value = json!(rep);
                                value["type"] = json!("voice.dispatch");
                                value
                            }
                            Err(error) => {
                                json!({"type":"voice.error", "message":state_up.vault.masker().mask(&error.to_string())})
                            }
                        },
                        Ok(None) => {
                            let Some((id, at)) = state_up.voice.record_realtime_turn(
                                &state_up.db,
                                &state_up.vault,
                                "user",
                                &text,
                                &upstream_session,
                            ) else {
                                continue;
                            };
                            json!({"type":"voice.transcript", "text":text, "turnId":id, "createdAt":at})
                        }
                        Err(_) => {
                            json!({"type":"voice.error","message":"Could not validate the workspace target."})
                        }
                    };
                    payload["sessionId"] = json!(upstream_session);
                    send_voice_json(&direct_up_tx, payload, "upstream_transcript").await;
                }
                UpstreamVoiceOut::ReplyText(text) => {
                    let Some((id, at)) = state_up.voice.record_realtime_turn(
                        &state_up.db,
                        &state_up.vault,
                        "assistant",
                        &text,
                        &upstream_session,
                    ) else {
                        continue;
                    };
                    send_voice_json(
                        &direct_up_tx,
                        json!({
                            "type":"voice.reply", "action":"realtime_reply", "text":text,
                            "sessionId":upstream_session, "threadId":null,"turnId":id,"createdAt":at,
                        }),
                        "upstream_reply",
                    )
                    .await;
                }
                UpstreamVoiceOut::BargeInAck => {
                    send_voice_json(
                        &direct_up_tx,
                        json!({
                            "type": "voice.state",
                            "sessionState": "interrupted",
                            "active": true
                        }),
                        "upstream_barge_in_ack",
                    )
                    .await;
                }
                UpstreamVoiceOut::Error(msg) => {
                    send_voice_json(
                        &direct_up_tx,
                        json!({ "type": "voice.error", "message": msg }),
                        "upstream_error",
                    )
                    .await;
                }
            }
        }
    });

    let tts_gen = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let voice_gen = tts_gen.clone();
    let voice_server = state.clone();
    let browser_tx = direct_tx.clone();
    let local_audio = initial.config.provider == "local_whisper_piper" && initial.state.active;
    let realtime_upstream = upstream.is_some();
    let send_session = session.clone();
    let mut send_task = tokio::spawn(async move {
        loop {
            tokio::select! {
                ev = rx.recv() => match ev {
                    Ok(v) => {
                        if !voice_server.voice.owns_session(&send_session) {
                            if let Err(err) = sender.send(WsMessage::Close(None)).await {
                                tracing::warn!(error = %err, "failed to send close frame on voice session handoff");
                            }
                            break;
                        }
                        if v["sessionId"].as_str().is_some_and(|sid|sid!=send_session){continue;}
                        if !voice_server.voice.accepts_audio(&send_session){continue;}
                        if v["type"]=="voice.state" && v["sessionState"]=="interrupted" {
                            voice_gen.fetch_add(1,std::sync::atomic::Ordering::SeqCst);
                        }
                        if v["type"] == "voice.tts_audio" && local_audio {
                            if v["sessionId"].as_str() == Some(&send_session)
                                && let Some(text) = v["text"].as_str()
                            {
                                queue_local_voice_reply(voice_server.clone(), browser_tx.clone(), voice_gen.clone(),send_session.clone(), text.into());
                            }
                            continue;
                        }
                        if v["type"] == "voice.tts_audio"
                            && !local_audio
                            && realtime_upstream
                            && v["audioBase64"].is_null()
                        {
                            continue;
                        }
                        if sender.send(WsMessage::Text(v.to_string().into())).await.is_err() {
                            break;
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(_) => break,
                },
                direct = direct_rx.recv() => match direct {
                    Some(msg) => {
                        if !voice_server.voice.owns_session(&send_session){break;}
                        if !voice_server.voice.accepts_audio(&send_session) && !matches!(&msg,WsMessage::Text(s) if s.contains("\"voice.review_note\"")) {continue;}
                        if sender.send(msg).await.is_err() {
                            break;
                        }
                    }
                    None => break,
                }
            }
        }
    });

    let mut pcm_buf: Vec<u8> = Vec::new();
    let mut pcm_sample_rate: u32 = 16_000;
    loop {
        let Some(Ok(msg)) = tokio::select!(
            frame=receiver.next()=>frame,
            _=&mut send_task=>None,
        ) else {
            break;
        };
        if !state.voice.owns_session(&session) {
            break;
        }
        match msg {
            WsMessage::Binary(bin) => {
                if !state.voice.accepts_audio(&session) {
                    continue;
                }
                if let Some(ref up) = upstream {
                    up.append_pcm(bin.to_vec(), pcm_sample_rate).await;
                } else if local_audio && pcm_buf.len() + bin.len() <= 4 * 1024 * 1024 {
                    pcm_buf.extend_from_slice(&bin);
                } else if local_audio {
                    send_voice_json(
                        &direct_tx,
                        json!({"type":"voice.error","message":"That recording is too long. Try a shorter request."}),
                        "pcm_limit_bin",
                    )
                    .await;
                    break;
                }
            }
            WsMessage::Text(txt) => {
                let Ok(v) = serde_json::from_str::<Value>(&txt) else {
                    send_voice_json(
                        &direct_tx,
                        json!({ "type": "voice.error", "message": "Invalid JSON frame." }),
                        "invalid_json",
                    )
                    .await;
                    continue;
                };
                match v["type"].as_str() {
                    Some(
                        action @ ("review_note_start" | "review_note_end" | "review_note_cancel"),
                    ) => {
                        let id = v["requestId"].as_str().unwrap_or_default();
                        let phase = if v["sessionId"] == session {
                            state
                                .voice
                                .review_note(&session, id, action)
                                .unwrap_or("error")
                        } else {
                            "error"
                        };
                        if phase == "ready" {
                            pcm_buf.clear();
                            tts_gen.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                            // A provider can deliver a delayed transcript after interruption.
                            // End the old bridge and create a fresh one only on reconnection.
                            if let Some(handle) = &tool_task {
                                handle.abort();
                            }
                            up_forward_task.abort();
                            if let Some(up) = upstream.take() {
                                up.close().await;
                            }
                        }
                        send_voice_json(
                            &direct_tx,
                            json!({"type":"voice.review_note",
                                "sessionId":session,"requestId":id.chars().take(96).collect::<String>(),"phase":phase}),
                            "review_note",
                        )
                        .await;
                    }
                    _ if !state.voice.accepts_audio(&session) => continue,
                    Some("workspace_result") if coordinator && v["sessionId"] == session => {
                        if let Some(id) = v["requestId"].as_str() {
                            desktop.deliver(id, v["result"].clone());
                        }
                    }
                    Some("ping") => {
                        send_voice_json(&direct_tx, json!({ "type": "pong" }), "pong").await;
                    }
                    Some("audio_pcm") => {
                        if let Some(sr) = v["sampleRate"].as_u64() {
                            pcm_sample_rate = (sr as u32).clamp(8_000, 48_000);
                        }
                        if let Some(b64) = v["dataBase64"].as_str()
                            && let Ok(bytes) = B64.decode(b64.trim())
                        {
                            if let Some(ref up) = upstream {
                                up.append_pcm(bytes, pcm_sample_rate).await;
                            } else if local_audio && pcm_buf.len() + bytes.len() <= 4 * 1024 * 1024
                            {
                                pcm_buf.extend_from_slice(&bytes);
                            } else if local_audio {
                                send_voice_json(
                                    &direct_tx,
                                    json!({"type":"voice.error","message":"That recording is too long. Try a shorter request."}),
                                    "pcm_limit_b64",
                                )
                                .await;
                                break;
                            }
                        }
                    }
                    Some("audio_commit") => {
                        if let Some(ref up) = upstream {
                            up.commit().await;
                        } else if !pcm_buf.is_empty() {
                            let pcm = std::mem::take(&mut pcm_buf);
                            let wav = pcm16_to_wav(&pcm, pcm_sample_rate);
                            let state_c = state.clone();
                            let tx_c = direct_tx.clone();
                            let gen_c = tts_gen.clone();
                            let my_gen = gen_c.load(std::sync::atomic::Ordering::SeqCst);
                            let Some(mut req) = socket_request(&state, &session, &v) else {
                                send_voice_json(
                                    &direct_tx,
                                    json!({"type":"voice.error","message":"The voice destination changed. Return to its original chat."}),
                                    "audio_commit_target_changed",
                                )
                                .await;
                                continue;
                            };
                            let session_c = session.clone();
                            tokio::spawn(async move {
                                let cfg = state_c.voice.load_config(&state_c.db);
                                let masker = state_c.vault.masker();
                                if !state_c.voice.accepts_audio(&session_c)
                                    || cfg.provider != "local_whisper_piper"
                                    || !cfg.enabled
                                {
                                    return;
                                }
                                match cfg
                                    .transcribe_local(&state_c.db.data_dir, wav, &masker)
                                    .await
                                {
                                    Ok(transcript) if !transcript.trim().is_empty() => {
                                        if !state_c.voice.accepts_audio(&session_c)
                                            || gen_c.load(std::sync::atomic::Ordering::SeqCst)
                                                != my_gen
                                        {
                                            return;
                                        }
                                        req.transcript = transcript;
                                        match state_c
                                            .voice
                                            .dispatch_intent(
                                                &state_c.db,
                                                &state_c.settings,
                                                &state_c.vault,
                                                req,
                                            )
                                            .await
                                        {
                                            Ok(rep) => {
                                                if let Some(ref tri) = rep.triage_item {
                                                    state_c.broadcast(json!({
                                                        "type": "triage.updated",
                                                        "projectId": tri.project_id
                                                    }));
                                                }
                                                if let Some(ref tid) = rep.thread_id {
                                                    state_c.broadcast(json!({
                                                        "type": "thread.updated",
                                                        "threadId": tid
                                                    }));
                                                }
                                                let mut payload = serde_json::to_value(&rep)
                                                    .unwrap_or_else(|_| json!({}));
                                                if let Some(obj) = payload.as_object_mut() {
                                                    obj.insert(
                                                        "type".into(),
                                                        json!("voice.dispatch"),
                                                    );
                                                }
                                                send_voice_json(&tx_c, payload, "audio_commit_dispatch").await;
                                            }
                                            Err(e) => {
                                                send_voice_json(
                                                    &tx_c,
                                                    json!({
                                                        "type": "voice.error",
                                                        "message": masker.mask(&e.to_string())
                                                    }),
                                                    "audio_commit_dispatch_err",
                                                )
                                                .await;
                                            }
                                        }
                                    }
                                    Ok(_) => {}
                                    Err(err) => {
                                        send_voice_json(
                                            &tx_c,
                                            json!({
                                                "type": "voice.error",
                                                "message": masker.mask(&err)
                                            }),
                                            "audio_commit_transcribe_err",
                                        )
                                        .await;
                                    }
                                }
                            });
                        }
                    }
                    Some("barge_in") => {
                        tts_gen.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                        pcm_buf.clear();
                        if let Some(ref up) = upstream {
                            up.barge_in().await;
                        }
                        if let Err(e) = state.voice.barge_in(&state.db, &state.vault) {
                            send_voice_json(
                                &direct_tx,
                                json!({
                                    "type": "voice.error",
                                    "message": state.vault.masker().mask(&e.to_string())
                                }),
                                "barge_in_err",
                            )
                            .await;
                        }
                    }
                    Some("speak_summary") => {
                        let snap = state.voice.build_snapshot(&state.db, &state.vault).await;
                        send_voice_json(
                            &direct_tx,
                            json!({
                                "type": "voice.reply",
                                "action": "status_reply",
                                "text": snap.spoken_summary,
                                "threadId": null
                            }),
                            "speak_summary",
                        )
                        .await;
                        if local_audio {
                            queue_local_voice_reply(
                                state.clone(),
                                direct_tx.clone(),
                                tts_gen.clone(),
                                session.clone(),
                                snap.spoken_summary,
                            );
                        } else if upstream.is_none() {
                            send_voice_json(
                                &direct_tx,
                                json!({
                                    "type":"voice.tts_audio", "mode":"browser", "text":snap.spoken_summary,
                                    "mime":"audio/wav", "audioBase64":null
                                }),
                                "speak_summary_browser_tts",
                            )
                            .await;
                        }
                    }
                    Some("audio_transcript") => {
                        if v["interim"] == true || v["final"] == false {
                            continue;
                        }
                        let Some(mut req) = socket_request(&state, &session, &v) else {
                            send_voice_json(
                                &direct_tx,
                                json!({"type":"voice.error","message":"The voice destination changed. Return to its original chat."}),
                                "transcript_target_changed",
                            )
                            .await;
                            continue;
                        };
                        req.transcript = v["text"].as_str().unwrap_or_default().into();
                        let state_c = state.clone();
                        let tx_c = direct_tx.clone();
                        tokio::spawn(async move {
                            match state_c
                                .voice
                                .dispatch_intent(
                                    &state_c.db,
                                    &state_c.settings,
                                    &state_c.vault,
                                    req,
                                )
                                .await
                            {
                                Ok(rep) => {
                                    if let Some(ref tri) = rep.triage_item {
                                        state_c.broadcast(json!({
                                            "type": "triage.updated",
                                            "projectId": tri.project_id
                                        }));
                                    }
                                    if let Some(ref tid) = rep.thread_id {
                                        state_c.broadcast(json!({
                                            "type": "thread.updated",
                                            "threadId": tid
                                        }));
                                    }
                                    let mut payload =
                                        serde_json::to_value(&rep).unwrap_or_else(|_| json!({}));
                                    if let Some(obj) = payload.as_object_mut() {
                                        obj.insert("type".into(), json!("voice.dispatch"));
                                    }
                                    send_voice_json(&tx_c, payload, "transcript_dispatch").await;
                                }
                                Err(e) => {
                                    send_voice_json(
                                        &tx_c,
                                        json!({
                                            "type": "voice.error",
                                            "message": state_c.vault.masker().mask(&e.to_string())
                                        }),
                                        "transcript_dispatch_err",
                                    )
                                    .await;
                                }
                            }
                        });
                    }
                    _ => {}
                }
            }
            WsMessage::Close(_) => break,
            _ => {}
        }
    }
    tts_gen.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    if let Some(up) = upstream {
        up.close().await;
    }
    if let Some(handle) = tool_task {
        handle.abort();
    }
    up_forward_task.abort();
    send_task.abort();
}


#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TranscribeReq {
    wav_base64: String,
    #[serde(default)]
    local_only: bool,
    #[serde(default)]
    allow_cloud: bool,
    #[serde(default)]
    built_in: bool,
}

#[derive(Deserialize)]
pub(crate) struct VoiceSource {
    engine: Option<String>,
}

pub(crate) async fn post_voice_transcribe(
    State(state): State<Arc<AppState>>,
    Query(source): Query<VoiceSource>,
    Json(req): Json<TranscribeReq>,
) -> ApiResult {
    let bytes = B64
        .decode(req.wav_base64.trim())
        .map_err(|_| ApiError::bad_request("invalid_audio", "Invalid audio recording."))?;
    if bytes.len() <= 44 || bytes.get(..4) != Some(b"RIFF") || bytes.get(8..12) != Some(b"WAVE") {
        return Err(ApiError::bad_request(
            "invalid_audio",
            "Record a valid WAV clip before transcribing.",
        ));
    }
    let mut cfg = state.voice.load_config(&state.db);
    let explicit = source.engine.is_some() || req.built_in;
    match source.engine.as_deref() {
        Some("whisper" | "built_in") => cfg.local_voice_source = "built_in".into(),
        Some("http" | "local") if !req.built_in => cfg.local_voice_source = "http".into(),
        None if req.built_in => cfg.local_voice_source = "built_in".into(),
        None => {}
        _ => {
            return Err(ApiError::bad_request(
                "speech_source",
                "Choose one speech engine.",
            ));
        }
    }
    let text = if explicit
        || req.local_only
        || !req.allow_cloud
        || cfg.local_only_dictation
        || cfg.provider == "local_whisper_piper"
    {
        cfg.transcribe_local(&state.db.data_dir, bytes, &state.vault.masker())
            .await
    } else {
        transcribe_wav(&state.db, &state.vault, bytes).await
    }
    .map_err(|msg| {
        ApiError::service_unavailable("stt_unavailable", state.vault.masker().mask(&msg))
    })?;
    Ok(Json(json!({ "text": text })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct SynthesizeReq {
    text: String,
    #[serde(default)]
    provider: Option<String>,
    #[serde(default)]
    speaker: Option<String>,
    #[serde(default)]
    engine: Option<String>,
    #[serde(default)]
    built_in: bool,
}

pub(crate) async fn post_voice_synthesize(
    State(state): State<Arc<AppState>>,
    Json(req): Json<SynthesizeReq>,
) -> ApiResult {
    match req.engine.as_deref() {
        Some("built_in") | None => {}
        Some("http") if !req.built_in => {}
        _ => {
            return Err(ApiError::bad_request(
                "speech_source",
                "Choose one local speaker.",
            ));
        }
    }
    let text = state.vault.masker().mask(req.text.trim());
    if text.is_empty() || text.chars().count() > 1200 {
        return Err(ApiError::bad_request(
            "speech_text",
            "Use between one and 1,200 characters for voice playback.",
        ));
    }
    let provider = req
        .provider
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let speaker = req
        .speaker
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let err_code = match provider {
        None | Some("local_whisper_piper") => "local_speaker",
        _ => "voice_preview",
    };
    let (engine, resolved_speaker, pcm) = state
        .voice
        .preview_voice(
            &state.db,
            &state.vault,
            provider,
            speaker,
            &text,
            req.engine.as_deref(),
            req.built_in,
        )
        .await
        .map_err(|msg| ApiError::service_unavailable(err_code, state.vault.masker().mask(&msg)))?;
    Ok(Json(json!({
        "engine": engine,
        "speaker": resolved_speaker,
        "wavBase64": B64.encode(pcm16_to_wav(&pcm, 24_000))
    })))
}
