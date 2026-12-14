//! Local OpenAI-compatible SSE streaming adapter (Ollama, LM Studio, llama.cpp).
//! Enforces strict loopback SSRF checks and requires a terminal completion marker
//! (`[DONE]` or `finish_reason: "stop"`) before accepting a reply.
use super::catalog::is_safe_local_endpoint_url;
use super::ndjson::parse_local_event;
use super::{StreamEvent, StreamRunRequest, emit_stream_event, images};
use crate::vault::SecretMasker;
use futures_util::StreamExt;
use serde_json::json;
use std::time::Duration;
use tokio::sync::{mpsc, watch};

pub(super) async fn run_local_sse_stream(
    req: &StreamRunRequest,
    frames: Option<&images::ApprovedFrames>,
    masker: &SecretMasker,
    tx: &mpsc::Sender<StreamEvent>,
    cancel_rx: &mut watch::Receiver<bool>,
) {
    let base = &req.base;
    let endpoint = req
        .local_endpoint_url
        .clone()
        .unwrap_or_else(|| "http://127.0.0.1:11434".to_string());
    if !is_safe_local_endpoint_url(&endpoint) {
        emit_stream_event(
            tx,
            "local-sse",
            StreamEvent::Error("Local model endpoint must be localhost / 127.0.0.1 only.".into()),
        )
        .await;
        return;
    }
    let model_name = base
        .model
        .trim_start_matches("ollama:")
        .trim_start_matches("local:")
        .to_string();
    let url = format!(
        "{}/v1/chat/completions",
        endpoint.trim_end_matches('/').trim_end_matches("/v1")
    );
    let content = frames
        .map(|f| f.local_content(&base.prompt))
        .unwrap_or_else(|| json!(base.prompt));
    let Ok(client) = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(90))
        .build()
    else {
        emit_stream_event(
            tx,
            "local-sse",
            StreamEvent::Error("Could not open a local model connection.".into()),
        )
        .await;
        return;
    };
    let mut messages = Vec::with_capacity(2);
    if let Some(sp) = req
        .system_prompt
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        messages.push(json!({ "role": "system", "content": sp }));
    }
    messages.push(json!({ "role": "user", "content": content }));
    let send = client
        .post(&url)
        .json(&json!({ "model": model_name, "stream": true, "messages": messages }))
        .send();
    let result = tokio::select! {
        biased;
        _ = cancel_rx.changed() => return,
        result = send => result,
    };
    let resp = match result {
        Ok(r) if r.status().is_success() => r,
        Ok(r) => {
            emit_stream_event(
                tx,
                "local-sse",
                StreamEvent::Error(format!("Local model server returned HTTP {}", r.status())),
            )
            .await;
            return;
        }
        Err(e) => {
            emit_stream_event(
                tx,
                "local-sse",
                StreamEvent::Error(format!(
                    "Could not reach local model server at {endpoint}: {e}"
                )),
            )
            .await;
            return;
        }
    };

    let mut stream = resp.bytes_stream();
    // Keep bytes across reads because HTTP chunks can split a UTF-8 character.
    let mut buf = Vec::new();
    let mut full = String::new();
    let mut complete = false;
    while !complete {
        let bytes = tokio::select! {
            _ = cancel_rx.changed() => return,
            next = stream.next() => next,
        };
        let eof = bytes.is_none();
        match bytes {
            Some(Ok(chunk)) => buf.extend_from_slice(&chunk),
            Some(Err(e)) => {
                emit_stream_event(tx, "local-sse", StreamEvent::Error(masker.mask(&e.to_string())))
                    .await;
                return;
            }
            None => buf.push(b'\n'),
        }
        let mut offset = 0;
        while let Some(n) = buf[offset..].iter().position(|&b| b == b'\n') {
            let line = std::str::from_utf8(&buf[offset..offset + n])
                .map_err(|_| "The local model sent invalid text.");
            offset += n + 1;
            match line.and_then(parse_local_event) {
                Ok((delta, thinking, done)) => {
                    if let Some(thought) = thinking {
                        emit_stream_event(
                            tx,
                            "local-sse",
                            StreamEvent::Thinking(masker.mask(&thought)),
                        )
                        .await;
                    }
                    if let Some(text) = delta {
                        let safe = masker.mask(&text);
                        full.push_str(&safe);
                        emit_stream_event(tx, "local-sse", StreamEvent::Delta(safe)).await;
                    }
                    if done {
                        complete = true;
                        break;
                    }
                }
                Err(message) => {
                    emit_stream_event(tx, "local-sse", StreamEvent::Error(message.into())).await;
                    return;
                }
            }
        }
        buf.drain(..offset);
        if eof {
            break;
        }
    }
    if !complete || full.trim().is_empty() {
        emit_stream_event(
            tx,
            "local-sse",
            StreamEvent::Error("The local model returned an empty or incomplete reply.".into()),
        )
        .await;
        return;
    }
    let tokens = ((base.prompt.len() + full.len()) / 4).max(24) as i64;
    emit_stream_event(
        tx,
        "local-sse",
        StreamEvent::Done {
            final_text: full,
            tokens_estimate: tokens,
        },
    )
    .await;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapters::{AdapterRunRequest, override_test_adapter_mode, run_prompt_stream};

    #[tokio::test]
    async fn local_stream_requires_text_and_a_successful_end_marker() {
        let _mode = override_test_adapter_mode(false);
        let delta = "data: {\"choices\":[{\"delta\":{\"content\":\"café\"}}]}\n";
        for (body, succeeds) in [
            (format!("{delta}data: [DONE]"), true),
            (
                format!("{delta}data: {{\"choices\":[{{\"finish_reason\":\"stop\"}}]}}\n"),
                true,
            ),
            ("data: [DONE]\n".into(), false),
            (delta.to_string(), false),
            (
                format!("{delta}data: {{\"choices\":[{{\"finish_reason\":\"length\"}}]}}\n"),
                false,
            ),
            (format!("{delta}data: invalid\ndata: [DONE]\n"), false),
            (
                format!("{delta}data: {{\"error\":\"private\"}}\ndata: [DONE]\n"),
                false,
            ),
        ] {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let endpoint = format!("http://{}", listener.local_addr().unwrap());
            let app = axum::Router::new().route(
                "/v1/chat/completions",
                axum::routing::post(move || async move { body }),
            );
            let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
            let (tx, mut rx) = mpsc::channel(8);
            let (_cancel, cancel_rx) = watch::channel(false);
            let req = StreamRunRequest {
                base: AdapterRunRequest {
                    provider: "local".into(),
                    model: "local:fixture".into(),
                    effort: "medium".into(),
                    gear: "Quick".into(),
                    shield_mode: "Balanced".into(),
                    prompt: "Reply".into(),
                    cwd: std::env::temp_dir(),
                    connections: Ok(Default::default()),
                    env_vars: vec![],
                },
                session_id: None,
                state_dir: std::env::temp_dir(),
                local_endpoint_url: Some(endpoint),
                system_prompt: None,
                thread_id: None,
            };
            run_prompt_stream(req, SecretMasker::new(), tx, cancel_rx).await;
            server.abort();
            let mut last = None;
            while let Some(event) = rx.recv().await {
                last = Some(event);
            }
            match last {
                Some(StreamEvent::Done { final_text, .. }) if succeeds => {
                    assert_eq!(final_text, "café")
                }
                Some(StreamEvent::Error(error)) if !succeeds => assert!(!error.contains("private")),
                event => panic!("Unexpected local stream result {event:?}"),
            }
        }
    }
}
