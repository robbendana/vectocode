//! Voice turn dispatching, intent classification, and spoken briefings.
use super::*;

impl VoiceEngine {
    pub async fn dispatch_intent(
        &self,
        db: &Db,
        settings: &SettingsStore,
        vault: &SecretVault,
        req: VoiceDispatchRequest,
    ) -> VoiceResult<VoiceDispatchResponse> {
        let masker = vault.masker();
        let raw_trimmed = req.transcript.trim();
        if raw_trimmed.is_empty() {
            return Err(VoiceError::Invalid(
                "Voice transcript cannot be empty.".into(),
            ));
        }
        let transcript = masker.mask(raw_trimmed);
        let norm = normalize_voice_text(&transcript);

        let now = now_ms();
        let (sid, active, user_turn_id) = {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if st.note_request.is_some() {
                return Err(VoiceError::Invalid(
                    "Finish or cancel the review note before sending a voice command.".into(),
                ));
            }
            if let Some(target) = &req.target {
                let project = crate::db::normalize_project_id(req.project_id.as_deref());
                let thread = req.thread_id.as_deref().unwrap_or("");
                let bound = st.active
                    && st.session_id.as_deref() == Some(&target.session_id)
                    && db.with(|c| {
                        Ok(c.query_row(
                            "SELECT EXISTS(SELECT 1 FROM voice_sessions s
                         WHERE s.id = ?1 AND COALESCE(NULLIF(s.project_id,''),'default') = ?2
                         AND COALESCE(s.thread_id,'') = ?3 AND s.ended_at IS NULL
                         AND (?3 = '' OR EXISTS (SELECT 1 FROM threads t WHERE t.id = ?3
                              AND t.project_id = ?2 AND t.archived = 0
                              AND COALESCE(NULLIF(t.worktree_path,''),'main') = ?4
                              AND t.model = ?5 AND t.effort = ?6 AND t.shield_mode = ?7
                              AND (?8 IS NULL OR t.mode = ?8))))",
                            params![
                                target.session_id,
                                project,
                                thread,
                                target.worktree,
                                target.model,
                                target.effort,
                                target.shield_mode,
                                req.gear
                            ],
                            |r| r.get::<_, bool>(0),
                        )?)
                    })?;
                if !bound {
                    return Err(VoiceError::Invalid("The call or its target changed. Return to the original chat and try again.".into()));
                }
            }
            self.begin_dispatch(&mut st, &transcript, now)
        };

        let pid = req
            .project_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let project_root: Option<PathBuf> = pid.as_deref().and_then(|p| {
            db.with(|c| {
                Ok(
                    c.query_row("SELECT path FROM projects WHERE id = ?1", params![p], |r| {
                        r.get::<_, String>(0)
                    })
                    .ok()
                    .map(PathBuf::from),
                )
            })
            .ok()
            .flatten()
        });

        let resolved = settings.resolve(pid.as_deref(), project_root.as_deref());
        let project = crate::db::normalize_project_id(pid.as_deref());
        let thread = req
            .thread_id
            .as_deref()
            .map(str::trim)
            .filter(|tid| !tid.is_empty());
        let scoped = match thread {
            Some(tid) => db.with(|c| Ok(c.query_row(
                "SELECT shield_mode, COALESCE(NULLIF(worktree_path, ''), 'main'), provider
                 FROM threads WHERE id = ?1 AND project_id = ?2 AND archived = 0
                 AND (?2 = 'default' OR EXISTS (SELECT 1 FROM projects WHERE id = ?2 AND archived = 0))",
                params![tid, project],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)),
            ).optional()?))?,
            None => None,
        };
        let shield_mode = scoped
            .as_ref()
            .map(|(shield, _, _)| shield.as_str())
            .or_else(|| {
                req.target
                    .as_ref()
                    .map(|t| t.shield_mode.as_str())
                    .filter(|s| matches!(*s, "Plan" | "Guarded" | "Balanced" | "Full Auto"))
            })
            .or_else(|| resolved.effective["shieldMode"].as_str())
            .unwrap_or("Balanced");

        let is_external_or_risky = [
            "push",
            "deploy",
            "publish",
            "merge to main",
            "merge into main",
            "share the ",
            "share this",
            "send this to",
            "send it to",
            "email ",
            "upload ",
            "force push",
            "rm -rf",
            "delete repo",
            "delete branch",
            "send live",
            "production",
        ]
        .iter()
        .any(|kw| norm.contains(kw));

        let is_status_query = !is_external_or_risky
            && [
                "status",
                "what's waiting",
                "whats waiting",
                "what is waiting",
                "waiting on",
                "needs ok",
                "quota",
                "limit",
                "limits",
                "usage",
                "budget",
                "summary",
                "progress",
                "pacing",
                "pace",
                "how many project",
                "readout",
                "report",
                "estado",
                "resumen",
                "progreso",
                "cuota",
                "limites",
                "pendientes",
                "que esta esperando",
            ]
            .iter()
            .any(|kw| norm.contains(kw));

        let decision = detect_triage_decision(&norm);
        let mut response = if wireframe::recognized(&transcript)
            && !is_external_or_risky
            && req.triage_item_id.is_none()
            && shield_mode != "Guarded"
        {
            wireframe::creation(
                db,
                &req,
                &user_turn_id,
                &transcript,
                project_root.as_deref(),
            )?
        } else if workspace::recognized(&transcript) {
            let result = if active && req.target.is_some() {
                self.workspace_turn(db, settings, vault, &sid, &user_turn_id, &transcript)
            } else {
                Err(VoiceError::Invalid(
                    "Start Live Voice and use a bound call to direct the workspace.".into(),
                ))
            };
            match result {
                Ok((spoken, action)) => VoiceDispatchResponse {
                    action: "workspace".into(),
                    spoken_response: spoken,
                    client_action: Some(action),
                    ..Default::default()
                },
                Err(error) => VoiceDispatchResponse {
                    action: "workspace_unavailable".into(),
                    spoken_response: masker.mask(&error.to_string()),
                    ..Default::default()
                },
            }
        } else if decision.is_some() || req.triage_item_id.is_some() {
            let target = req
                .triage_item_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let tid = req
                .thread_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let item = match (decision, target, pid.as_deref(), tid) {
                (Some(action), Some(id), Some(project), Some(thread)) => {
                    apply_pending_triage_action(
                        db,
                        id,
                        action,
                        "",
                        project,
                        thread,
                        req.review_token.as_deref(),
                    )
                    .ok()
                }
                _ => None,
            };
            if let Some(item) = item {
                let approved = item.status == "approved";
                let verb = if approved { "Approved" } else { "Rejected" };
                VoiceDispatchResponse {
                    action: if approved {
                        "triage_approved"
                    } else {
                        "triage_rejected"
                    }
                    .into(),
                    spoken_response: masker.mask(&format!("{verb} {}.", item.title)),
                    thread_id: Some(item.thread_id.clone()),
                    triage_item: Some(item),
                    client_action: None,
                    steered: false,
                    ..Default::default()
                }
            } else {
                VoiceDispatchResponse {
                    action: "triage_selection_required".into(),
                    spoken_response: "I could not confirm a pending request in this chat. Select the exact request in Needs attention.".into(),
                    thread_id: req.thread_id.clone(),
                    triage_item: None,
                    client_action: None,
                    steered: false,
                    ..Default::default()
                }
            }
        } else if thread.is_some() && scoped.is_none() {
            return Err(VoiceError::Invalid(
                "Reopen the voice conversation in its current project.".into(),
            ));
        } else if detect_stop_run_intent(&norm) {
            let run = active_voice_run(db, thread, &project)?;
            if let (Some(tid), Some(run)) = (thread, run) {
                cancel_thread_run(db, &self.run_registry, &self.run_events, tid, &run)
                    .map_err(|error| VoiceError::Invalid(error.to_string()))?;
                VoiceDispatchResponse {
                    action: "run_canceled".into(),
                    spoken_response: "Stopped the active run.".into(),
                    thread_id: Some(tid.to_string()),
                    triage_item: None,
                    client_action: Some(json!({ "type": "stop_run", "threadId": tid })),
                    steered: false,
                    ..Default::default()
                }
            } else {
                VoiceDispatchResponse {
                    action: "no_active_run".into(),
                    spoken_response: "There is no active run in this chat.".into(),
                    thread_id: req.thread_id.clone(),
                    triage_item: None,
                    client_action: None,
                    steered: false,
                    ..Default::default()
                }
            }
        } else if let Some(gear) = detect_gear_switch(&norm) {
            if let Some(tid) = req
                .thread_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                let wrote=db.with(|c| Ok(c.execute(
                    "UPDATE threads SET mode=?1,updated_at=?2 WHERE id=?3 AND project_id=?4 AND archived=0
                     AND NOT EXISTS(SELECT 1 FROM runs r WHERE r.thread_id=?3 AND r.status='running')",
                    params![gear,now_ms(),tid,project],
                )?))?;
                if wrote != 1 {
                    return Err(VoiceError::Invalid(
                        "Return to the idle conversation before switching modes.".into(),
                    ));
                }
            }
            VoiceDispatchResponse {
                action: "gear_changed".to_string(),
                spoken_response: match gear {
                    "Quick" => "Switched to VectoSpark.",
                    "VectoHive" => "Switched to VectoFleet. Review assignments before starting.",
                    "VectoFlow" => "Switched to VectoLead, Follow my plan.",
                    _ => "Switched to VectoLead, Adapt as needed.",
                }
                .into(),
                thread_id: req.thread_id.clone(),
                triage_item: None,
                client_action: Some(json!({ "type": "set_gear", "gear": gear })),
                steered: false,
                ..Default::default()
            }
        } else if let Some((client_action, spoken)) =
            detect_client_control_intent(&transcript, &norm)
        {
            VoiceDispatchResponse {
                action: "client_action".to_string(),
                spoken_response: spoken,
                thread_id: req.thread_id.clone(),
                triage_item: None,
                client_action: Some(client_action),
                steered: false,
                ..Default::default()
            }
        } else if let Some((proj_id, proj_name)) = detect_project_switch(db, &norm) {
            {
                let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
                st.active_project_id = Some(proj_id.clone());
            }
            VoiceDispatchResponse {
                action: "project_switched".to_string(),
                spoken_response: masker.mask(&format!("Switched to project {proj_name}.")),
                thread_id: req.thread_id.clone(),
                triage_item: None,
                client_action: Some(json!({ "type": "select_project", "projectId": proj_id })),
                steered: false,
                ..Default::default()
            }
        } else if is_status_query {
            let snap = self.build_snapshot(db, vault).await;
            VoiceDispatchResponse {
                action: "status_reply".to_string(),
                spoken_response: snap.spoken_summary,
                thread_id: req.thread_id.clone(),
                triage_item: None,
                client_action: None,
                steered: false,
                ..Default::default()
            }
        } else if (is_external_or_risky && req.require_confirm_on_external)
            || shield_mode == "Guarded"
        {
            let target_pid = pid.clone().unwrap_or_else(|| "default".to_string());
            let target_tid = req.thread_id.clone().unwrap_or_default();
            let item = create_triage_item(
                db,
                &target_pid,
                &target_tid,
                "voice-coordinator",
                scoped
                    .as_ref()
                    .map(|(_, _, provider)| provider.as_str())
                    .unwrap_or(""),
                scoped
                    .as_ref()
                    .map(|(_, wt, _)| wt.as_str())
                    .unwrap_or("main"),
                "Voice request needs approval",
                &transcript,
                "Needs OK",
            )?;
            let spoken = masker.mask(&format!(
                "Paused for your OK under {shield_mode} safety rules: I created a Needs OK card before running that action."
            ));
            self.emit(json!({ "type": "voice.triage_alert", "triageItem": item }));
            VoiceDispatchResponse {
                action: "needs_ok_gated".to_string(),
                spoken_response: spoken,
                thread_id: req.thread_id.clone(),
                triage_item: Some(item),
                client_action: None,
                steered: false,
                ..Default::default()
            }
        } else {
            // Check whether the active thread currently has a live running job -> mid-run steer
            let target_pid = pid.clone().unwrap_or_else(|| "default".to_string());
            if let Some(active_tid) = thread
                && active_voice_run(db, thread, &target_pid)?.is_some()
            {
                crate::commands::queue_steer_message(db, active_tid, &transcript)
                    .map_err(VoiceError::Invalid)?;
                VoiceDispatchResponse {
                    action: "run_steered".to_string(),
                    spoken_response: "I queued that update for the next step in this conversation."
                        .to_string(),
                    thread_id: Some(active_tid.to_string()),
                    triage_item: None,
                    client_action: None,
                    steered: true,
                    ..Default::default()
                }
            } else {
                // Idle thread -> route cleanly to target thread (or create one) + emit run_thread
                // without synchronously pre-executing so the UI/runner executes once with full streaming.
                let saved_thread_gear = req
                    .thread_id
                    .as_deref()
                    .and_then(|tid| load_thread_gear(db, tid));
                let gear = req
                    .gear
                    .as_deref()
                    .filter(|g| matches!(*g, "Quick" | "VectoFlow" | "Orchestrator" | "VectoHive"))
                    .or(saved_thread_gear.as_deref())
                    .unwrap_or("Quick");
                let target = req.target.as_ref();
                let model = target
                    .map(|t| t.model.as_str())
                    .filter(|s| !s.is_empty())
                    .or_else(|| resolved.effective["model"].as_str())
                    .unwrap_or("claude-sonnet-4-6");
                let effort = target
                    .map(|t| t.effort.as_str())
                    .filter(|s| !s.is_empty())
                    .or_else(|| resolved.effective["effort"].as_str())
                    .unwrap_or("medium");
                if thread.is_none()
                    && let Some(target) = target
                {
                    crate::git::execution_dir(
                        &db.data_dir,
                        Some(&target_pid),
                        project_root.as_deref(),
                        Some(&target.worktree),
                    )
                    .map_err(|e| VoiceError::Invalid(e.to_string()))?;
                }
                let tid = resolve_or_create_voice_thread(
                    db,
                    req.thread_id.as_deref(),
                    &target_pid,
                    gear,
                    model,
                    effort,
                    shield_mode,
                    target,
                )?;

                let label = match gear {
                    "Quick" => "VectoSpark",
                    "VectoHive" => "VectoFleet",
                    _ => "VectoLead",
                };
                let spoken = masker.mask(&format!("Prepared a {label} request for this chat."));
                VoiceDispatchResponse {
                    action: "thread_dispatched".to_string(),
                    spoken_response: spoken,
                    thread_id: Some(tid.clone()),
                    triage_item: None,
                    client_action: Some(json!({
                        "type": "run_thread",
                        "threadId": tid,
                        "prompt": transcript
                    })),
                    steered: false,
                    ..Default::default()
                }
            }
        };

        let finish_ms = now_ms();
        response.transcript = transcript;
        response.user_turn_id = user_turn_id;
        response.user_created_at = ts_to_iso(now);
        response.reply_turn_id = uuid::Uuid::new_v4().to_string();
        response.reply_created_at = ts_to_iso(finish_ms);
        self.finish_dispatch(db, &sid, active, pid.as_deref(), response, finish_ms)
    }

    pub(super) fn begin_dispatch(
        &self,
        st: &mut VoiceRuntimeState,
        transcript: &str,
        now: i64,
    ) -> (String, bool, String) {
        let user_turn_id = uuid::Uuid::new_v4().to_string();
        let sid = st.session_id.clone().unwrap_or_default();
        st.last_transcript = transcript.to_string();
        st.updated_at = ts_to_iso(now);
        self.emit(json!({
            "type": "voice.transcript", "text": transcript, "sessionId": sid,
            "turnId": user_turn_id, "createdAt": st.updated_at
        }));
        if st.active {
            st.pending_reply = Some(user_turn_id.clone());
            st.session_state = "thinking".into();
            self.emit(json!({
                "type": "voice.state", "sessionState": "thinking", "active": true,
                "sessionId": sid, "bargeInCount": st.barge_in_count
            }));
        }
        (sid, st.active, user_turn_id)
    }

    pub(super) fn finish_dispatch(
        &self,
        db: &Db,
        sid: &str,
        active: bool,
        pid: Option<&str>,
        response: VoiceDispatchResponse,
        finish_ms: i64,
    ) -> VoiceResult<VoiceDispatchResponse> {
        // Serialize the final check and publication with interruption, review,
        // session changes and the beginning of another turn. No await here.
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if st.active != active || st.session_id.as_deref().unwrap_or_default() != sid {
            return Err(VoiceError::Invalid(
                "The call changed before the reply arrived. Check the original task.".into(),
            ));
        }
        let current = !active
            || (st.note_request.is_none()
                && st.pending_reply.as_deref() == Some(response.user_turn_id.as_str()));
        if current {
            st.pending_reply = None;
            st.last_reply = response.spoken_response.clone();
            if st.active {
                st.session_state = "listening".into();
            }
            st.updated_at = ts_to_iso(finish_ms);
        }

        let _ = db.with(|c| {
            c.execute(
                "INSERT INTO voice_events (session_id, project_id, kind, payload_json, created_at)
                 VALUES (?1, ?2, 'dispatch', ?3, ?4)",
                params![
                    sid,
                    pid.unwrap_or(""),
                    json!({
                        "action": response.action,
                        "userTurnId":response.user_turn_id,
                        "replyTurnId":response.reply_turn_id,
                        "userCreatedAt":response.user_created_at,
                        "transcript": response.transcript,
                        "spokenResponse": response.spoken_response,
                        "steered": response.steered
                    })
                    .to_string(),
                    finish_ms
                ],
            )?;
            Ok(())
        });

        let mut reply_ev = json!({
            "type": "voice.reply",
            "turnId":response.reply_turn_id,
            "createdAt":response.reply_created_at,
            "sessionId":sid,
            "action": response.action,
            "text": response.spoken_response,
            "threadId": response.thread_id,
            "steered": response.steered
        });
        if current
            && !matches!(response.action.as_str(), "workspace" | "review_create")
            && let Some(ref ca) = response.client_action
        {
            reply_ev["clientAction"] = ca.clone();
        }
        self.emit(reply_ev);
        // Keep both sides in the transcript. An interrupted reply may no
        // longer speak, restart a listening indicator or replace a newer turn.
        if !current {
            return Ok(response);
        }
        let cfg = self.load_config(db);
        if !is_realtime_provider(&cfg.provider) {
            self.emit(json!({
                "type": "voice.tts_audio",
                "sessionId": sid,
                "workspace": response.action.starts_with("workspace"),
                "mode": "browser",
                "text": response.spoken_response,
                "mime": "audio/wav",
                "audioBase64": null
            }));
        }
        if active {
            self.emit(json!({
                "type": "voice.state",
                "sessionState": "listening",
                "active": true,
                "sessionId": sid,
                "bargeInCount": st.barge_in_count
            }));
        }

        Ok(response)
    }

    pub fn record_realtime_turn(
        &self,
        db: &Db,
        vault: &SecretVault,
        speaker: &str,
        text: &str,
        session: &str,
    ) -> Option<(String, String)> {
        let id = uuid::Uuid::new_v4().to_string();
        let masker = vault.masker();
        let cleaned = masker.mask(text.trim());
        let trimmed = cleaned.trim();
        if trimmed.is_empty() {
            return None;
        }
        let now = now_ms();
        let (sid, pid) = {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let sid = st.session_id.clone()?;
            if sid != session || !st.active || st.note_request.is_some() {
                return None;
            }
            if speaker == "user" {
                st.last_transcript = trimmed.to_string();
            } else {
                st.last_reply = trimmed.to_string();
            }
            st.updated_at = ts_to_iso(now);
            (sid, st.active_project_id.clone().unwrap_or_default())
        };
        let payload = if speaker == "user" {
            json!({ "action": "realtime_turn", "transcript": trimmed,"userTurnId":id })
        } else {
            json!({ "action": "realtime_reply", "spokenResponse": trimmed,"replyTurnId":id })
        };
        let _ = db.with(|c| {
            c.execute(
                "INSERT INTO voice_events (session_id, project_id, kind, payload_json, created_at)
                 VALUES (?1, ?2, 'dispatch', ?3, ?4)",
                params![sid, pid, payload.to_string(), now],
            )?;
            Ok(())
        });
        Some((id, ts_to_iso(now)))
    }
}

pub(super) fn normalize_voice_text(s: &str) -> String {
    s.to_lowercase()
        .chars()
        .map(|c| match c {
            'á' | 'à' | 'ä' | 'â' => 'a',
            'é' | 'è' | 'ë' | 'ê' => 'e',
            'í' | 'ì' | 'ï' | 'î' => 'i',
            'ó' | 'ò' | 'ö' | 'ô' => 'o',
            'ú' | 'ù' | 'ü' | 'û' => 'u',
            'ñ' => 'n',
            other => other,
        })
        .collect()
}

fn clean_spoken_pace_note(note: &str) -> String {
    let cleaned = note
        .replace("5h window", "five-hour window")
        .replace('~', "about ")
        .replace(" (before reset)", " before reset")
        .replace(['*', '`', '#'], "");
    // Turn "45m" into "45 minutes" for smooth speech
    let mut out_words = Vec::new();
    for w in cleaned.split_whitespace() {
        let stripped = w.trim_end_matches(['.', ',']);
        if let Some(num) = stripped.strip_suffix('m')
            && !num.is_empty()
            && num.chars().all(|c| c.is_ascii_digit())
        {
            let suffix = if w.ends_with('.') {
                "."
            } else if w.ends_with(',') {
                ","
            } else {
                ""
            };
            out_words.push(format!("{num} minutes{suffix}"));
        } else {
            out_words.push(w.to_string());
        }
    }
    out_words.join(" ")
}

fn load_cached_pace_note(db: &Db, provider: &str) -> Option<String> {
    db.with(|c| {
        let raw: Option<String> = c
            .query_row(
                "SELECT raw_json FROM quota_readings WHERE provider = ?1 AND status = 'ok'",
                params![provider],
                |r| r.get(0),
            )
            .optional()?;
        Ok(raw
            .and_then(|s| serde_json::from_str::<PlanQuota>(&s).ok())
            .and_then(|p| p.pace_note))
    })
    .ok()
    .flatten()
}

pub fn format_spoken_quota_briefing(db: &Db, quotas: &QuotaSnapshot) -> String {
    let mut parts = Vec::new();
    for p in &quotas.plans {
        if p.status != "ok" {
            continue;
        }
        let mut usage_bits = Vec::new();
        if let Some(h5) = p.five_hour_used_pct {
            usage_bits.push(format!("{h5:.0}% of its five-hour limit"));
        }
        if let Some(wk) = p.weekly_used_pct {
            usage_bits.push(format!("{wk:.0}% of its weekly limit"));
        }
        if usage_bits.is_empty() {
            continue;
        }
        let mut sentence = format!("{} is at {}", p.label, usage_bits.join(" and "));
        let pace = p
            .pace_note
            .clone()
            .or_else(|| load_cached_pace_note(db, &p.provider));
        if let Some(note) = pace.filter(|s| !s.trim().is_empty()) {
            sentence.push_str(&format!(". {}", clean_spoken_pace_note(&note)));
        }
        parts.push(sentence);
    }
    if parts.is_empty() {
        "Live quota meters are standing by.".to_string()
    } else {
        format!("{}.", parts.join(". "))
    }
}

pub(super) fn detect_stop_run_intent(norm: &str) -> bool {
    [
        "stop the current run",
        "stop current run",
        "stop the run",
        "cancel the current run",
        "cancel current run",
        "cancel the run",
        "abort the run",
        "halt the run",
        "stop running",
        "cancel run",
        "stop run",
        "deten la ejecucion",
        "detener la ejecucion",
        "cancela la ejecucion",
        "cancelar la ejecucion",
        "para la ejecucion",
        "deten el proceso",
        "cancela la tarea",
    ]
    .contains(&norm.trim().trim_end_matches(['.', '!']))
}

pub(super) fn active_voice_run(db: &Db, thread: Option<&str>, project: &str) -> VoiceResult<Option<String>> {
    let Some(tid) = thread else { return Ok(None) };
    let runs = db.with(|c| {
        let mut stmt = c.prepare(
            "SELECT r.id, r.worktree_label, COALESCE(NULLIF(t.worktree_path, ''), 'main')
             FROM runs r JOIN threads t ON t.id = r.thread_id AND t.project_id = r.project_id
             WHERE r.thread_id = ?1 AND r.project_id = ?2 AND r.status = 'running' AND t.archived = 0 LIMIT 2"
        )?;
        Ok(stmt.query_map(params![tid, project], |r| Ok((
            r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?, r.get::<_, String>(2)?
        )))?.collect::<Result<Vec<_>, _>>()?)
    })?;
    match runs.as_slice() {
        [] => Ok(None),
        [(id, wt, current)] if wt.as_ref().is_none_or(|wt| wt == current) => Ok(Some(id.clone())),
        _ => Err(VoiceError::Invalid(
            "Select the exact active run in its original checkout.".into(),
        )),
    }
}

pub(super) fn detect_gear_switch(norm: &str) -> Option<&'static str> {
    // Only an explicit mode change may alter a saved choice. A quotation,
    // a negative instruction and a task that merely mentions a mode are text.
    let norm = norm.trim().trim_end_matches(['.', '!']).trim();
    let norm = norm.strip_prefix("please ").unwrap_or(norm);
    let action = ["switch to ", "use ", "activate ", "cambiar a ", "usar "]
        .iter()
        .find_map(|p| norm.strip_prefix(p));
    if action.is_none() && !norm.starts_with("modo ") && !norm.ends_with(" mode") {
        return None;
    }
    let requested = action.unwrap_or(norm);
    let requested = requested.strip_prefix("modo ").unwrap_or(requested);
    let requested = requested.strip_suffix(" mode").unwrap_or(requested);
    let requested = requested.strip_prefix("vecto").unwrap_or(requested).trim();
    match requested {
        "quick" | "spark" | "rapido" => Some("Quick"),
        "lead" | "lider" | "líder" | "director" | "conduct" | "conductor" | "orchestrator"
        | "orquestador" => Some("Orchestrator"),
        "flow" | "path" | "flujo" => Some("VectoFlow"),
        "hive" | "fleet" | "swarm" | "colmena" => Some("VectoHive"),
        _ => None,
    }
}

fn extract_browser_url(transcript: &str) -> String {
    for raw_tok in transcript.split_whitespace() {
        let tok = raw_tok.trim_matches(|c: char| {
            matches!(c, ',' | ';' | '!' | '?' | '"' | '\'' | '(' | ')' | '.')
        });
        if tok.is_empty() {
            continue;
        }
        let low = tok.to_ascii_lowercase();
        if low.starts_with("http://") || low.starts_with("https://") {
            return tok.to_string();
        }
        if low.starts_with("localhost") || low.starts_with("127.0.0.1") {
            return format!("http://{tok}");
        }
        if tok.contains('.') && !tok.contains(' ') {
            let host_part = tok.split('/').next().unwrap_or("");
            let parts: Vec<&str> = host_part.split('.').collect();
            if parts.len() >= 2
                && parts.iter().all(|p| {
                    !p.is_empty()
                        && p.chars()
                            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == ':')
                })
                && parts
                    .last()
                    .is_some_and(|tld| tld.split(':').next().unwrap_or("").len() >= 2)
            {
                return format!("https://{tok}");
            }
        }
    }
    String::new()
}

fn detect_client_control_intent(transcript: &str, norm: &str) -> Option<(Value, String)> {
    // 1. Inspect screen / Computer Use
    if [
        "inspect my screen",
        "look at my screen",
        "take a screenshot",
        "capture my screen",
        "check my screen",
        "see my screen",
        "mira mi pantalla",
        "inspecciona mi pantalla",
        "toma una captura",
        "captura de pantalla",
    ]
    .iter()
    .any(|kw| norm.contains(kw))
    {
        return Some((
            json!({ "type": "inspect_screen" }),
            "Choose Inspect PC screen in Browser to capture your screen.".to_string(),
        ));
    }

    // 2. Restore / collapse split view (check before "full view" so "exit full view" restores!)
    if [
        "restore split view",
        "exit full view",
        "collapse right panel",
        "collapse panel",
        "split view",
        "restaurar vista",
        "salir de vista completa",
    ]
    .iter()
    .any(|kw| norm.contains(kw))
    {
        return Some((
            json!({ "type": "expand_panel", "expanded": false }),
            "Restored split view.".to_string(),
        ));
    }

    // 3. Expand right panel / full view
    if [
        "expand right panel",
        "expand the right panel",
        "expand panel",
        "full view",
        "maximize right panel",
        "expandir panel",
        "vista completa",
    ]
    .iter()
    .any(|kw| norm.contains(kw))
    {
        return Some((
            json!({ "type": "expand_panel", "expanded": true }),
            "Expanded the right panel to full view.".to_string(),
        ));
    }

    // 4. Open browser (with optional URL/domain)
    if [
        "in browser",
        "in the browser",
        "en el navegador",
        "open browser",
        "open the browser",
        "abrir navegador",
        "abrir el navegador",
        "browse to ",
    ]
    .iter()
    .any(|kw| norm.contains(kw))
    {
        let url = extract_browser_url(transcript);
        let spoken = if url.is_empty() {
            "Opened the built-in browser.".to_string()
        } else {
            "Review the address and choose Go to open it.".to_string()
        };
        return Some((json!({ "type": "open_browser", "url": url }), spoken));
    }

    // 5. Open Settings / GitHub / Connectors / Password Vault
    if [
        "open password vault",
        "open vault",
        "abrir boveda",
        "abrir contrasenas",
    ]
    .iter()
    .any(|kw| norm.contains(kw))
    {
        return Some((
            json!({ "type": "open_settings", "section": "vault" }),
            "Opened Password Vault.".to_string(),
        ));
    }
    if ["open connectors", "open integrations", "abrir conectores"]
        .iter()
        .any(|kw| norm.contains(kw))
    {
        return Some((
            json!({ "type": "open_settings", "section": "connectors" }),
            "Opened Connectors.".to_string(),
        ));
    }
    if ["open github", "abrir github"]
        .iter()
        .any(|kw| norm.contains(kw))
    {
        return Some((
            json!({ "type": "open_settings", "section": "github" }),
            "Opened GitHub settings.".to_string(),
        ));
    }
    if [
        "open settings",
        "open preferences",
        "open shield settings",
        "open voice settings",
        "open browser settings",
        "abrir configuracion",
        "abrir ajustes",
    ]
    .iter()
    .any(|kw| norm.contains(kw))
    {
        let section = if norm.contains("shield") {
            "shield"
        } else if norm.contains("voice") {
            "voice"
        } else if norm.contains("browser") {
            "browser"
        } else {
            "general"
        };
        return Some((
            json!({ "type": "open_settings", "section": section }),
            format!("Opened {section} settings."),
        ));
    }

    None
}

fn detect_triage_decision(norm: &str) -> Option<&'static str> {
    // Only direct instructions qualify. A negation, question or quoted
    // instruction must never be interpreted as consent.
    match norm.trim().trim_end_matches(['.', '!']) {
        "approve"
        | "yes approve"
        | "approve it"
        | "approve that"
        | "approve this request"
        | "approve that request"
        | "approve the request"
        | "approve pending"
        | "approve the pending"
        | "approve needs ok"
        | "aprueba"
        | "aprobar"
        | "si aprueba"
        | "dale ok"
        | "aprueba el pendiente"
        | "aprobar pendiente" => Some("approve"),
        "reject"
        | "no reject"
        | "reject it"
        | "reject that"
        | "reject this request"
        | "reject that request"
        | "reject the request"
        | "reject pending"
        | "reject the pending"
        | "reject needs ok"
        | "rechaza"
        | "rechazar"
        | "rechaza el pendiente"
        | "rechazar pendiente" => Some("reject"),
        _ => None,
    }
}

fn detect_project_switch(db: &Db, norm: &str) -> Option<(String, String)> {
    let prefixes = [
        "switch to project ",
        "switch project to ",
        "open project ",
        "cambiar al proyecto ",
        "cambiar proyecto a ",
        "abrir proyecto ",
    ];
    let target = prefixes
        .iter()
        .find_map(|p| norm.find(p).map(|idx| norm[idx + p.len()..].trim()))?
        .trim_matches(|c: char| !c.is_alphanumeric() && c != '-' && c != '_' && c != ' ');
    if target.is_empty() {
        return None;
    }
    let rows: Vec<(String, String)> = db
        .with(|c| {
            let mut stmt = c.prepare("SELECT id, name FROM projects WHERE archived = 0")?;
            let list = stmt
                .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(list)
        })
        .unwrap_or_default();
    rows.into_iter().find(|(_, name)| {
        let nl = normalize_voice_text(name);
        nl == target || nl.contains(target) || target.contains(&nl)
    })
}

fn load_thread_gear(db: &Db, thread_id: &str) -> Option<String> {
    db.with(|c| {
        c.query_row(
            "SELECT mode FROM threads WHERE id = ?1",
            params![thread_id],
            |r| r.get::<_, String>(0),
        )
        .optional()
        .map_err(Into::into)
    })
    .ok()
    .flatten()
    .filter(|g| {
        matches!(
            g.as_str(),
            "Quick" | "VectoFlow" | "Orchestrator" | "VectoHive"
        )
    })
}

#[allow(clippy::too_many_arguments)]
pub(super) fn resolve_or_create_voice_thread(
    db: &Db,
    requested_tid: Option<&str>,
    project_id: &str,
    gear: &str,
    model: &str,
    effort: &str,
    shield: &str,
    target: Option<&VoiceTurnTarget>,
) -> VoiceResult<String> {
    if let Some(tid) = requested_tid.map(str::trim).filter(|s| !s.is_empty()) {
        let exists: bool = db.with(|c| {
            Ok(c.query_row(
                "SELECT 1 FROM threads WHERE id = ?1 AND project_id = ?2 AND archived = 0",
                params![tid, project_id],
                |_| Ok(true),
            )
            .optional()?
            .unwrap_or(false))
        })?;
        if exists {
            return Ok(tid.to_string());
        }
        return Err(VoiceError::Invalid(
            "The original voice conversation is unavailable.".into(),
        ));
    }
    // A call with no conversation starts a fresh chat, never an implicit
    // selection of the most recently used conversation.
    let new_id = format!("thr_{}", &uuid::Uuid::new_v4().simple().to_string()[..8]);
    let now = now_ms();
    let provider = infer_provider_for_model(model, None);
    let worktree = target.map(|t| t.worktree.as_str()).unwrap_or("main");
    db.with(|c| {
        let tx = c.unchecked_transaction()?;
        if let Some(target) = target {
            let bound = tx.execute(
                "UPDATE voice_sessions SET thread_id = ?1 WHERE id = ?2 AND COALESCE(thread_id,'') = ''
                   AND COALESCE(NULLIF(project_id,''),'default') = ?3 AND ended_at IS NULL",
                params![new_id, target.session_id, project_id],
            )?;
            if bound != 1 {
                return Err(crate::db::DbError::Other("The voice conversation changed. Reopen it and retry.".into()));
            }
        }
        tx.execute(
            "INSERT INTO threads (id, project_id, title, mode, model, effort, shield_mode, worktree_path, branch, status, triage_status, provider, created_at, updated_at)
             VALUES (?1, ?2, 'Voice Coordinator', ?3, ?4, ?5, ?6, ?9, ?9, 'idle', 'Active', ?8, ?7, ?7)",
            params![new_id, project_id, gear, model, effort, shield, now, provider, worktree],
        )?;
        tx.commit()?;
        Ok(())
    })?;
    Ok(new_id)
}

