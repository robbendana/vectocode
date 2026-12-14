//! Streaming wire-protocol parsers for Claude Code, Antigravity (`agy`), Codex,
//! and local OpenAI-compatible SSE endpoints.
use super::StreamEvent;
use serde_json::Value;

/// Parses one Claude Code `stream-json` NDJSON line into zero or more `StreamEvent`s.
pub fn parse_claude_ndjson_line(v: &Value, emitted_delta: &mut bool, out: &mut Vec<StreamEvent>) {
    match v["type"].as_str().unwrap_or("") {
        "system" if v["subtype"].as_str() == Some("init") => {
            if let Some(sid) = v["session_id"].as_str().filter(|s| !s.is_empty()) {
                out.push(StreamEvent::Session(sid.to_string()));
            }
        }
        "stream_event" => {
            let ev = &v["event"];
            if ev["type"].as_str() == Some("content_block_delta") {
                match ev["delta"]["type"].as_str() {
                    Some("text_delta") => {
                        if let Some(txt) = ev["delta"]["text"].as_str()
                            && !txt.is_empty()
                        {
                            *emitted_delta = true;
                            out.push(StreamEvent::Delta(txt.to_string()));
                        }
                    }
                    Some("thinking_delta") => {
                        if let Some(txt) = ev["delta"]["thinking"].as_str()
                            && !txt.is_empty()
                        {
                            out.push(StreamEvent::Thinking(txt.to_string()));
                        }
                    }
                    _ => {}
                }
            }
        }
        "assistant" => {
            if let Some(sid) = v["session_id"].as_str().filter(|s| !s.is_empty()) {
                out.push(StreamEvent::Session(sid.to_string()));
            }
            // Ignore synthetic CLI auth/status error blocks so they never emit fake assistant text;
            // they surface cleanly via `result.is_error` as `StreamEvent::Error`.
            let is_synthetic = v["message"]["model"].as_str() == Some("<synthetic>");
            for c in v["message"]["content"].as_array().into_iter().flatten() {
                match c["type"].as_str().unwrap_or("") {
                    "text" if !*emitted_delta && !is_synthetic => {
                        if let Some(t) = c["text"].as_str().filter(|s| !s.trim().is_empty()) {
                            *emitted_delta = true;
                            out.push(StreamEvent::Delta(t.to_string()));
                        }
                    }
                    "thinking" => {
                        if let Some(t) = c["thinking"].as_str().filter(|s| !s.trim().is_empty()) {
                            out.push(StreamEvent::Thinking(t.chars().take(240).collect()));
                        }
                    }
                    "tool_use" => {
                        let name = c["name"].as_str().unwrap_or("tool").to_string();
                        let detail = compact_tool_detail(&c["input"]);
                        out.push(StreamEvent::Tool {
                            name,
                            detail,
                            status: "running".to_string(),
                        });
                    }
                    _ => {}
                }
            }
        }
        "result" => {
            let u = &v["usage"];
            let inp = u["input_tokens"].as_u64().unwrap_or(0)
                + u["cache_read_input_tokens"].as_u64().unwrap_or(0);
            let out_t = u["output_tokens"].as_u64().unwrap_or(0);
            if inp + out_t > 0 {
                out.push(StreamEvent::Usage {
                    input_tokens: inp,
                    output_tokens: out_t,
                });
            }
            if v["is_error"].as_bool() == Some(true) {
                let raw_msg = v["result"].as_str().unwrap_or("Claude Code failed");
                let msg = if raw_msg.contains("Failed to authenticate") || raw_msg.contains("OAuth")
                {
                    format!("{raw_msg} Sign in again by running 'claude login' in Terminal.")
                } else {
                    raw_msg.to_string()
                };
                out.push(StreamEvent::Error(msg));
            } else if !*emitted_delta
                && let Some(txt) = v["result"].as_str().filter(|s| !s.trim().is_empty())
            {
                *emitted_delta = true;
                out.push(StreamEvent::Delta(txt.to_string()));
            }
        }
        "rate_limit_event" => {
            if let Some(rl) = crate::quota::parse_claude_rate_limits(&v["rate_limit_info"]) {
                out.push(StreamEvent::RateLimit(rl));
            }
        }
        _ => {}
    }
}

/// Parses one Antigravity CLI (`agy --output-format stream-json`) NDJSON line.
pub fn parse_agy_ndjson_line(v: &Value, emitted_delta: &mut bool, out: &mut Vec<StreamEvent>) {
    if let Some(cid) = v["conversation_id"].as_str().filter(|s| !s.is_empty()) {
        out.push(StreamEvent::Session(cid.to_string()));
    }
    match v["event"].as_str().unwrap_or("") {
        "step_update" => {
            let su = &v["step_update"];
            match su["step_type"].as_str().unwrap_or("") {
                "agent_response" => {
                    if let Some(delta) = su["text_delta"].as_str().filter(|s| !s.is_empty()) {
                        *emitted_delta = true;
                        out.push(StreamEvent::Delta(delta.to_string()));
                    }
                }
                "thought" | "thinking" | "planner_thought" | "reasoning" => {
                    let thought = su["text_delta"]
                        .as_str()
                        .or_else(|| su["thought"].as_str())
                        .or_else(|| su["text"].as_str())
                        .or_else(|| su["summary"].as_str())
                        .filter(|s| !s.trim().is_empty());
                    if let Some(t) = thought {
                        out.push(StreamEvent::Thinking(t.chars().take(240).collect()));
                    }
                }
                "tool" => {
                    let name = su["tool_name"]
                        .as_str()
                        .filter(|s| !s.is_empty())
                        .or_else(|| su["tool_info"]["name"].as_str())
                        .unwrap_or("");
                    if !name.is_empty() {
                        let status = match su["state"].as_str() {
                            Some("DONE") => "done",
                            Some("ERROR") | Some("FAILED") => "error",
                            _ => "running",
                        };
                        out.push(StreamEvent::Tool {
                            name: name.to_string(),
                            detail: compact_tool_detail(&su["tool_info"]["parameters"]),
                            status: status.to_string(),
                        });
                    }
                }
                _ => {}
            }
        }
        "result" => {
            let r = &v["result"];
            let status = r["status"].as_str().unwrap_or("");
            if status == "SUCCESS"
                && !*emitted_delta
                && let Some(resp) = r["response"].as_str().filter(|s| !s.trim().is_empty())
            {
                *emitted_delta = true;
                out.push(StreamEvent::Delta(resp.to_string()));
            }
            let u = &r["usage"];
            let inp = u["input_tokens"].as_u64().unwrap_or(0);
            let out_t = u["output_tokens"].as_u64().unwrap_or(0);
            if inp + out_t > 0 {
                out.push(StreamEvent::Usage {
                    input_tokens: inp,
                    output_tokens: out_t,
                });
            }
            if !status.is_empty() && status != "SUCCESS" {
                let err = r["error"]
                    .as_str()
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or("Antigravity CLI returned an error");
                out.push(StreamEvent::Error(err.to_string()));
            }
        }
        _ => {}
    }
}

/// Parses one Codex CLI (`codex exec --json`) NDJSON line.
pub fn parse_codex_ndjson_line(v: &Value, emitted_delta: &mut bool, out: &mut Vec<StreamEvent>) {
    let item = &v["item"];
    let kind = item["type"].as_str().unwrap_or("");
    match v["type"].as_str().unwrap_or("") {
        "thread.started" => {
            if let Some(tid) = v["thread_id"].as_str().filter(|s| !s.is_empty()) {
                out.push(StreamEvent::Session(tid.to_string()));
            }
        }
        "item.completed" if kind == "agent_message" => {
            if let Some(txt) = item["text"].as_str().filter(|s| !s.trim().is_empty()) {
                *emitted_delta = true;
                out.push(StreamEvent::Delta(txt.to_string()));
            }
        }
        "item.started" if kind == "command_execution" => {
            let detail = item["command"]
                .as_str()
                .unwrap_or("")
                .chars()
                .take(120)
                .collect();
            out.push(StreamEvent::Tool {
                name: "shell".to_string(),
                detail,
                status: "running".to_string(),
            });
        }
        "item.started" | "item.updated" | "item.completed" if kind == "reasoning" => {
            let text = item["text"]
                .as_str()
                .or_else(|| item["summary"].as_str())
                .filter(|s| !s.trim().is_empty());
            if let Some(t) = text {
                out.push(StreamEvent::Thinking(t.chars().take(240).collect()));
            } else if v["type"].as_str() == Some("item.started") {
                out.push(StreamEvent::Thinking("Thinking…".to_string()));
            }
        }
        "item.started" if !kind.is_empty() && kind != "reasoning" => {
            out.push(StreamEvent::Tool {
                name: kind.to_string(),
                detail: compact_tool_detail(item),
                status: "running".to_string(),
            });
        }
        "turn.completed" => {
            let inp = v["usage"]["input_tokens"].as_u64().unwrap_or(0);
            let out_t = v["usage"]["output_tokens"].as_u64().unwrap_or(0);
            if inp + out_t > 0 {
                out.push(StreamEvent::Usage {
                    input_tokens: inp,
                    output_tokens: out_t,
                });
            }
        }
        "turn.failed" | "error" => {
            let msg = v["error"]["message"]
                .as_str()
                .or(v["message"].as_str())
                .unwrap_or("Codex failed");
            out.push(StreamEvent::Error(msg.to_string()));
        }
        _ => {}
    }
}

/// Parses one OpenAI-compatible SSE `data: {...}` line for local Ollama / LM Studio / llama.cpp streaming.
pub fn parse_openai_sse_line(line: &str) -> Option<String> {
    parse_local_event(line).ok()?.0
}

// EOF after a partial reply is ambiguous. Require a terminal marker from the
// local server and keep its diagnostics out of the conversation.
pub(super) fn parse_local_event(
    line: &str,
) -> Result<(Option<String>, Option<String>, bool), &'static str> {
    let Some(payload) = line.trim().strip_prefix("data:").map(str::trim) else {
        return Ok((None, None, false));
    };
    if payload == "[DONE]" {
        return Ok((None, None, true));
    }
    if payload.is_empty() {
        return Ok((None, None, false));
    }
    let v: Value = serde_json::from_str(payload)
        .map_err(|_| "The local model sent an unreadable response.")?;
    if !v["error"].is_null() {
        return Err("The local model reported an error.");
    }
    let first = &v["choices"][0];
    let complete = match first["finish_reason"].as_str() {
        Some("stop") => true,
        Some("") | None => false,
        Some(_) => return Err("The local model stopped before finishing its reply."),
    };
    let delta = first["delta"]["content"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let thinking = first["delta"]["reasoning_content"]
        .as_str()
        .or_else(|| first["delta"]["reasoning"].as_str())
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    Ok((delta, thinking, complete))
}

fn compact_tool_detail(v: &Value) -> String {
    for k in [
        "CommandLine",
        "command",
        "Path",
        "path",
        "file_path",
        "query",
        "Uri",
    ] {
        if let Some(s) = v[k].as_str().filter(|s| !s.trim().is_empty()) {
            return s.chars().take(120).collect();
        }
    }
    let raw = v.to_string();
    if raw == "null" || raw == "{}" {
        String::new()
    } else {
        raw.chars().take(120).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_claude_agy_codex_ndjson_and_openai_sse() {
        // Claude stream_event delta
        let mut emitted = false;
        let mut evs = Vec::new();
        parse_claude_ndjson_line(
            &json!({
                "type": "stream_event",
                "event": { "type": "content_block_delta", "delta": { "type": "text_delta", "text": "hello " } }
            }),
            &mut emitted,
            &mut evs,
        );
        assert!(emitted);
        assert!(matches!(&evs[0], StreamEvent::Delta(s) if s == "hello "));

        // Agy step_update delta + tool
        let mut agy_emitted = false;
        let mut agy_evs = Vec::new();
        parse_agy_ndjson_line(
            &json!({
                "event": "step_update",
                "conversation_id": "conv_1",
                "step_update": { "step_type": "agent_response", "text_delta": "VECTOCODE_LIVE_OK", "state": "DONE" }
            }),
            &mut agy_emitted,
            &mut agy_evs,
        );
        assert!(agy_emitted);
        assert!(
            agy_evs
                .iter()
                .any(|e| matches!(e, StreamEvent::Delta(s) if s == "VECTOCODE_LIVE_OK"))
        );

        // Agy tool state ERROR / FAILED maps to "error" instead of duplicate "running"
        for (raw_state, expected_status) in [
            ("RUNNING", "running"),
            ("DONE", "done"),
            ("ERROR", "error"),
            ("FAILED", "error"),
        ] {
            let mut tool_evs = Vec::new();
            parse_agy_ndjson_line(
                &json!({
                    "event": "step_update",
                    "step_update": {
                        "step_type": "tool",
                        "tool_name": "run_command",
                        "state": raw_state,
                        "tool_info": { "parameters": { "command": "ls" } }
                    }
                }),
                &mut agy_emitted,
                &mut tool_evs,
            );
            assert!(
                tool_evs.iter().any(|e| matches!(
                    e,
                    StreamEvent::Tool { name, status, .. }
                        if name == "run_command" && status == expected_status
                )),
                "state {raw_state} should map to {expected_status}: {tool_evs:?}"
            );
        }

        // Codex item.completed agent_message
        let mut cdx_emitted = false;
        let mut cdx_evs = Vec::new();
        parse_codex_ndjson_line(
            &json!({ "type": "item.completed", "item": { "type": "agent_message", "text": "codex ok" } }),
            &mut cdx_emitted,
            &mut cdx_evs,
        );
        assert!(cdx_emitted);
        assert!(matches!(&cdx_evs[0], StreamEvent::Delta(s) if s == "codex ok"));

        // OpenAI SSE line
        assert_eq!(
            parse_openai_sse_line(r#"data: {"choices":[{"delta":{"content":"hi"}}]}"#).as_deref(),
            Some("hi")
        );
        assert_eq!(parse_openai_sse_line("data: [DONE]"), None);

        // Claude rate_limit_event parsing
        let mut rl_emitted = false;
        let mut rl_evs = Vec::new();
        parse_claude_ndjson_line(
            &json!({
                "type": "rate_limit_event",
                "rate_limit_info": {
                    "status": "allowed_warning",
                    "rateLimitType": "five_hour",
                    "utilization": 0.55,
                    "resetsAt": 1794910200
                }
            }),
            &mut rl_emitted,
            &mut rl_evs,
        );
        assert!(rl_evs.iter().any(|e| matches!(
            e,
            StreamEvent::RateLimit(p) if p.five_hour_used_pct == Some(55.0)
        )));

        // Thinking events across Claude, Agy, Codex, and OpenAI SSE
        let mut th_emitted = false;
        let mut th_evs = Vec::new();
        parse_claude_ndjson_line(
            &json!({
                "type": "stream_event",
                "event": { "type": "content_block_delta", "delta": { "type": "thinking_delta", "thinking": "Checking layout..." } }
            }),
            &mut th_emitted,
            &mut th_evs,
        );
        parse_agy_ndjson_line(
            &json!({
                "event": "step_update",
                "step_update": { "step_type": "thought", "text_delta": "Inspecting Notion" }
            }),
            &mut th_emitted,
            &mut th_evs,
        );
        parse_codex_ndjson_line(
            &json!({
                "type": "item.updated",
                "item": { "type": "reasoning", "text": "Evaluating diff" }
            }),
            &mut th_emitted,
            &mut th_evs,
        );
        assert_eq!(th_evs.len(), 3);
        assert!(matches!(&th_evs[0], StreamEvent::Thinking(s) if s == "Checking layout..."));
        assert!(matches!(&th_evs[1], StreamEvent::Thinking(s) if s == "Inspecting Notion"));
        assert!(matches!(&th_evs[2], StreamEvent::Thinking(s) if s == "Evaluating diff"));
        let (_, local_thought, _) = parse_local_event(
            r#"data: {"choices":[{"delta":{"reasoning_content":"Step 1"}}]}"#,
        )
        .unwrap();
        assert_eq!(local_thought.as_deref(), Some("Step 1"));

        // Claude <synthetic> auth error must NEVER emit Delta and must surface actionable Error
        let mut syn_emitted = false;
        let mut syn_evs = Vec::new();
        parse_claude_ndjson_line(
            &json!({
                "type": "assistant",
                "message": {
                    "model": "<synthetic>",
                    "content": [{ "type": "text", "text": "API Error: 401 Failed to authenticate" }]
                }
            }),
            &mut syn_emitted,
            &mut syn_evs,
        );
        assert!(!syn_emitted);
        assert!(
            !syn_evs.iter().any(|e| matches!(e, StreamEvent::Delta(_))),
            "<synthetic> block must never emit Delta: {syn_evs:?}"
        );
        parse_claude_ndjson_line(
            &json!({
                "type": "result",
                "is_error": true,
                "result": "Failed to authenticate with OAuth token."
            }),
            &mut syn_emitted,
            &mut syn_evs,
        );
        assert!(syn_evs.iter().any(|e| matches!(
            e,
            StreamEvent::Error(msg) if msg.contains("Failed to authenticate") && msg.contains("claude login")
        )));
    }
}
