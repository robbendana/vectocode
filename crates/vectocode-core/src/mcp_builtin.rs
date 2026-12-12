//! Built-in MCP (Model Context Protocol) JSON-RPC 2.0 server exposing VectoCode's
//! live browser engine, OS computer-use controls, encrypted Password Vault autofill
//! (zero plaintext password exposure), and Connectors Hub to AI models.

use crate::browser::{
    BrowserActionReq, BrowserError, BrowserVerdict, LiveBrowserManager, StartBrowserReq,
    evaluate_browser_action,
};
use crate::computer::{self, ComputerActionReq};
use crate::connectors;
use crate::db::Db;
use crate::passwords;
use crate::settings::SettingsStore;
use crate::vault::SecretVault;
use serde_json::{Value, json};
use std::path::Path;

pub struct McpBuiltinCtx<'a> {
    pub db: &'a Db,
    pub vault: &'a SecretVault,
    pub settings: &'a SettingsStore,
    pub data_dir: &'a Path,
    pub browser: &'a LiveBrowserManager,
}

/// Returns the MCP `tools/list` payload describing all 18 built-in VectoCode tools.
pub fn list_tools() -> Value {
    json!({
        "tools": [
            {
                "name": "browser_start",
                "description": "Start VectoCode's built-in Chromium browser and optionally open a URL.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "url": { "type": "string", "description": "Initial http(s) URL to open." },
                        "width": { "type": "integer", "description": "Viewport width (320-2560)." },
                        "height": { "type": "integer", "description": "Viewport height (240-1600)." },
                        "visible": { "type": "boolean", "description": "Whether to show a popped-out desktop Chromium window." }
                    }
                }
            },
            {
                "name": "browser_navigate",
                "description": "Navigate the built-in browser to an http(s) URL.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "url": { "type": "string", "description": "Destination http(s) URL." }
                    },
                    "required": ["url"]
                }
            },
            {
                "name": "browser_snapshot",
                "description": "Read page URL, title, text excerpt, and interactive element refs (@e1, @e2...) without reading password values.",
                "inputSchema": { "type": "object", "properties": {} }
            },
            {
                "name": "browser_screenshot",
                "description": "Capture a PNG screenshot of the current built-in browser page.",
                "inputSchema": { "type": "object", "properties": {} }
            },
            {
                "name": "browser_click",
                "description": "Click an interactive element ref (@e1) or coordinates (x, y) in the built-in browser.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "ref": { "type": "string", "description": "Element ref from browser_snapshot, e.g. @e1." },
                        "x": { "type": "number" },
                        "y": { "type": "number" },
                        "button": { "type": "string", "enum": ["left", "right", "middle"] },
                        "clickCount": { "type": "integer" },
                        "approved": { "type": "boolean", "description": "User confirmation for risky actions." }
                    }
                }
            },
            {
                "name": "browser_type",
                "description": "Type text into a snapshot element ref or currently focused field in the built-in browser.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "text": { "type": "string" },
                        "ref": { "type": "string", "description": "Optional element ref from browser_snapshot." },
                        "approved": { "type": "boolean" }
                    },
                    "required": ["text"]
                }
            },
            {
                "name": "browser_press",
                "description": "Press a keyboard key (e.g. Enter, Tab, Escape) in the built-in browser.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "key": { "type": "string" },
                        "code": { "type": "string" },
                        "modifiers": { "type": "integer" },
                        "approved": { "type": "boolean" }
                    },
                    "required": ["key"]
                }
            },
            {
                "name": "browser_scroll",
                "description": "Scroll the current built-in browser page.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "x": { "type": "number" },
                        "y": { "type": "number" },
                        "deltaX": { "type": "number" },
                        "deltaY": { "type": "number" }
                    }
                }
            },
            {
                "name": "browser_vault_login",
                "description": "Autofill a domain-matched saved login from VectoCode Password Vault directly into the active browser form without ever exposing the password.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "entryId": { "type": "string", "description": "Saved login ID from vault_list_logins." },
                        "submit": { "type": "boolean", "description": "Submit the form after filling (default true)." }
                    },
                    "required": ["entryId"]
                }
            },
            {
                "name": "browser_stop",
                "description": "Stop the running built-in Chromium browser session.",
                "inputSchema": { "type": "object", "properties": {} }
            },
            {
                "name": "computer_screenshot",
                "description": "Capture a PNG screenshot of the host desktop screen.",
                "inputSchema": { "type": "object", "properties": {} }
            },
            {
                "name": "computer_windows",
                "description": "List visible OS desktop windows with title, process name, and PID.",
                "inputSchema": { "type": "object", "properties": {} }
            },
            {
                "name": "computer_click",
                "description": "Click (or double-click) desktop screen coordinates. Gated by Shield confirmation.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "x": { "type": "integer" },
                        "y": { "type": "integer" },
                        "doubleClick": { "type": "boolean" },
                        "approved": { "type": "boolean" },
                        "shieldMode": { "type": "string" }
                    },
                    "required": ["x", "y"]
                }
            },
            {
                "name": "computer_type",
                "description": "Type text into the active desktop window. Gated by Shield confirmation.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "text": { "type": "string" },
                        "approved": { "type": "boolean" },
                        "shieldMode": { "type": "string" }
                    },
                    "required": ["text"]
                }
            },
            {
                "name": "computer_press",
                "description": "Press a key or shortcut (e.g. Enter, Tab, Ctrl+C) on the desktop. Gated by Shield confirmation.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "key": { "type": "string" },
                        "approved": { "type": "boolean" },
                        "shieldMode": { "type": "string" }
                    },
                    "required": ["key"]
                }
            },
            {
                "name": "vault_list_logins",
                "description": "List saved login metadata (id, name, site, host, username) optionally filtered by URL. Never exposes passwords.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "url": { "type": "string", "description": "Optional URL to match domain-specific logins." }
                    }
                }
            },
            {
                "name": "connectors_list",
                "description": "List configured VectoCode Connectors Hub integrations and their status without exposing secrets.",
                "inputSchema": { "type": "object", "properties": {} }
            },
            {
                "name": "connector_action",
                "description": "Execute a connected integration action (e.g. notion/search, slack/list_channels, slack/post_message, linear/list_issues, web_search/search, webhooks/trigger).",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "connectorId": { "type": "string" },
                        "action": { "type": "string" },
                        "params": { "type": "object" }
                    },
                    "required": ["connectorId", "action"]
                }
            }
        ]
    })
}

fn rpc_ok(id: Value, result: Value) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": result
    })
}

fn rpc_err(id: Value, code: i64, message: &str) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {
            "code": code,
            "message": message
        }
    })
}

fn tool_ok_json(payload: Value) -> Value {
    let text = serde_json::to_string_pretty(&payload).unwrap_or_else(|_| "{}".into());
    json!({
        "content": [{ "type": "text", "text": text }],
        "structuredContent": payload,
        "isError": false
    })
}

fn tool_ok_image(payload: Value, png_base64: &str) -> Value {
    let text = serde_json::to_string_pretty(&payload).unwrap_or_else(|_| "{}".into());
    json!({
        "content": [
            { "type": "text", "text": text },
            { "type": "image", "data": png_base64, "mimeType": "image/png" }
        ],
        "structuredContent": payload,
        "isError": false
    })
}

fn tool_err(message: impl Into<String>) -> Value {
    let msg = message.into();
    json!({
        "content": [{ "type": "text", "text": msg }],
        "isError": true
    })
}

fn map_browser_err(err: BrowserError) -> Value {
    tool_err(err.to_string())
}

/// Handles one MCP JSON-RPC 2.0 request (`initialize`, `notifications/initialized`, `tools/list`, `tools/call`).
pub async fn handle_rpc(req: Value, ctx: McpBuiltinCtx<'_>) -> Value {
    let id = req.get("id").cloned().unwrap_or(Value::Null);
    if !req.is_object() {
        return rpc_err(id, -32600, "Invalid Request: expected JSON object.");
    }
    let method = req.get("method").and_then(Value::as_str).unwrap_or("");
    if method.is_empty() {
        return rpc_err(id, -32600, "Invalid Request: missing method.");
    }

    match method {
        "initialize" => rpc_ok(
            id,
            json!({
                "protocolVersion": "2024-11-05",
                "capabilities": {
                    "tools": { "listChanged": false }
                },
                "serverInfo": {
                    "name": "vectocode-tools",
                    "version": crate::version()
                }
            }),
        ),
        "notifications/initialized" | "initialized" | "ping" => rpc_ok(id, json!({})),
        "tools/list" => rpc_ok(id, list_tools()),
        "tools/call" => {
            let params = req.get("params").unwrap_or(&Value::Null);
            let Some(name) = params.get("name").and_then(Value::as_str).map(str::trim) else {
                return rpc_err(id, -32602, "Invalid params: missing tool 'name'.");
            };
            if name.is_empty() {
                return rpc_err(id, -32602, "Invalid params: empty tool 'name'.");
            }
            let args = params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            match dispatch_tool(name, &args, &ctx).await {
                Ok(res) => rpc_ok(id, res),
                Err((code, msg)) => rpc_err(id, code, &msg),
            }
        }
        other => rpc_err(id, -32601, &format!("Method not found: {other}")),
    }
}

async fn dispatch_tool(
    name: &str,
    args: &Value,
    ctx: &McpBuiltinCtx<'_>,
) -> Result<Value, (i64, String)> {
    let resolved = ctx.settings.resolve(None, None);
    let default_shield = resolved.effective["shieldMode"]
        .as_str()
        .unwrap_or("Balanced");

    match name {
        "browser_start" => {
            let req = StartBrowserReq {
                url: args.get("url").and_then(Value::as_str).map(str::to_string),
                width: args.get("width").and_then(Value::as_u64).map(|n| n as u32),
                height: args.get("height").and_then(Value::as_u64).map(|n| n as u32),
                visible: args.get("visible").and_then(Value::as_bool),
            };
            match ctx.browser.start(req).await {
                Ok(st) => Ok(tool_ok_json(serde_json::to_value(st).unwrap_or_default())),
                Err(e) => Ok(map_browser_err(e)),
            }
        }
        "browser_navigate" => {
            let Some(url) = args
                .get("url")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                return Ok(tool_err("browser_navigate requires a non-empty 'url'."));
            };
            let req = BrowserActionReq {
                action: "navigate".into(),
                source: "agent".into(),
                url: Some(url.to_string()),
                ..Default::default()
            };
            match ctx.browser.perform_action(req).await {
                Ok(resp) => Ok(tool_ok_json(serde_json::to_value(resp).unwrap_or_default())),
                Err(e) => Ok(map_browser_err(e)),
            }
        }
        "browser_snapshot" => {
            let req = BrowserActionReq {
                action: "snapshot".into(),
                source: "agent".into(),
                ..Default::default()
            };
            match ctx.browser.perform_action(req).await {
                Ok(resp) => Ok(tool_ok_json(serde_json::to_value(resp).unwrap_or_default())),
                Err(e) => Ok(map_browser_err(e)),
            }
        }
        "browser_screenshot" => {
            let req = BrowserActionReq {
                action: "screenshot".into(),
                source: "agent".into(),
                ..Default::default()
            };
            match ctx.browser.perform_action(req).await {
                Ok(resp) => {
                    let b64 = resp.screenshot_base64.clone().unwrap_or_default();
                    let val = serde_json::to_value(&resp).unwrap_or_default();
                    if b64.is_empty() {
                        Ok(tool_ok_json(val))
                    } else {
                        Ok(tool_ok_image(val, &b64))
                    }
                }
                Err(e) => Ok(map_browser_err(e)),
            }
        }
        "browser_click" => {
            let ref_id = args
                .get("ref")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            let x = args.get("x").and_then(Value::as_f64);
            let y = args.get("y").and_then(Value::as_f64);
            if ref_id.is_none() && (x.is_none() || y.is_none()) {
                return Ok(tool_err(
                    "browser_click requires 'ref' or both 'x' and 'y'.",
                ));
            }
            let action = if ref_id.is_some() {
                "click_ref"
            } else {
                "click"
            };
            let req = BrowserActionReq {
                action: action.into(),
                source: "agent".into(),
                approved: args
                    .get("approved")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                ref_id,
                x,
                y,
                button: args
                    .get("button")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                click_count: args
                    .get("clickCount")
                    .or_else(|| args.get("click_count"))
                    .and_then(Value::as_u64)
                    .map(|n| n as u32),
                ..Default::default()
            };
            match ctx.browser.perform_action(req).await {
                Ok(resp) => Ok(tool_ok_json(serde_json::to_value(resp).unwrap_or_default())),
                Err(e) => Ok(map_browser_err(e)),
            }
        }
        "browser_type" => {
            let Some(text) = args.get("text").and_then(Value::as_str) else {
                return Ok(tool_err("browser_type requires 'text'."));
            };
            let ref_id = args
                .get("ref")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            let action = if ref_id.is_some() { "type_ref" } else { "type" };
            let req = BrowserActionReq {
                action: action.into(),
                source: "agent".into(),
                approved: args
                    .get("approved")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                ref_id,
                text: Some(text.to_string()),
                ..Default::default()
            };
            match ctx.browser.perform_action(req).await {
                Ok(resp) => Ok(tool_ok_json(serde_json::to_value(resp).unwrap_or_default())),
                Err(e) => Ok(map_browser_err(e)),
            }
        }
        "browser_press" => {
            let Some(key) = args
                .get("key")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                return Ok(tool_err("browser_press requires 'key'."));
            };
            let req = BrowserActionReq {
                action: "press".into(),
                source: "agent".into(),
                approved: args
                    .get("approved")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                key: Some(key.to_string()),
                code: args.get("code").and_then(Value::as_str).map(str::to_string),
                modifiers: args
                    .get("modifiers")
                    .and_then(Value::as_u64)
                    .map(|n| n as u32),
                ..Default::default()
            };
            match ctx.browser.perform_action(req).await {
                Ok(resp) => Ok(tool_ok_json(serde_json::to_value(resp).unwrap_or_default())),
                Err(e) => Ok(map_browser_err(e)),
            }
        }
        "browser_scroll" => {
            let req = BrowserActionReq {
                action: "scroll".into(),
                source: "agent".into(),
                x: args.get("x").and_then(Value::as_f64),
                y: args.get("y").and_then(Value::as_f64),
                delta_x: args
                    .get("deltaX")
                    .or_else(|| args.get("delta_x"))
                    .and_then(Value::as_f64),
                delta_y: args
                    .get("deltaY")
                    .or_else(|| args.get("delta_y"))
                    .and_then(Value::as_f64),
                ..Default::default()
            };
            match ctx.browser.perform_action(req).await {
                Ok(resp) => Ok(tool_ok_json(serde_json::to_value(resp).unwrap_or_default())),
                Err(e) => Ok(map_browser_err(e)),
            }
        }
        "browser_vault_login" => {
            let Some(entry_id) = args
                .get("entryId")
                .or_else(|| args.get("entry_id"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                return Ok(tool_err("browser_vault_login requires 'entryId'."));
            };
            let submit = args.get("submit").and_then(Value::as_bool).unwrap_or(true);
            let status = ctx.browser.status().await;
            if !status.running {
                return Ok(tool_err(
                    "The built-in browser is not running yet. Call browser_start first.",
                ));
            }
            if let BrowserVerdict::Deny(msg) =
                evaluate_browser_action("vault_fill", "", &status.url, "", false)
            {
                return Ok(tool_err(msg));
            }
            match ctx.browser.vault_fill(ctx.vault, entry_id, submit).await {
                Ok(res) => Ok(tool_ok_json(serde_json::to_value(res).unwrap_or_default())),
                Err(e) => Ok(map_browser_err(e)),
            }
        }
        "browser_stop" => {
            ctx.browser.stop().await;
            Ok(tool_ok_json(json!({ "ok": true, "running": false })))
        }
        "computer_screenshot" => {
            let req = ComputerActionReq {
                action: "screenshot".into(),
                ..Default::default()
            };
            match computer::perform_action(req, default_shield).await {
                Ok(resp) => {
                    let b64 = resp
                        .screenshot
                        .as_ref()
                        .map(|s| s.png_base64.clone())
                        .unwrap_or_default();
                    let val = serde_json::to_value(&resp).unwrap_or_default();
                    if b64.is_empty() {
                        Ok(tool_ok_json(val))
                    } else {
                        Ok(tool_ok_image(val, &b64))
                    }
                }
                Err(e) => Ok(tool_err(e)),
            }
        }
        "computer_windows" => {
            let req = ComputerActionReq {
                action: "windows".into(),
                ..Default::default()
            };
            match computer::perform_action(req, default_shield).await {
                Ok(resp) => Ok(tool_ok_json(serde_json::to_value(resp).unwrap_or_default())),
                Err(e) => Ok(tool_err(e)),
            }
        }
        "computer_click" => {
            let double_click = args
                .get("doubleClick")
                .or_else(|| args.get("double_click"))
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let req = ComputerActionReq {
                action: if double_click {
                    "double_click".into()
                } else {
                    "click".into()
                },
                approved: args
                    .get("approved")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                shield_mode: args
                    .get("shieldMode")
                    .or_else(|| args.get("shield_mode"))
                    .and_then(Value::as_str)
                    .map(str::to_string),
                x: args.get("x").and_then(Value::as_i64).map(|n| n as i32),
                y: args.get("y").and_then(Value::as_i64).map(|n| n as i32),
                ..Default::default()
            };
            match computer::perform_action(req, default_shield).await {
                Ok(resp) => Ok(tool_ok_json(serde_json::to_value(resp).unwrap_or_default())),
                Err(e) => Ok(tool_err(e)),
            }
        }
        "computer_type" => {
            let req = ComputerActionReq {
                action: "type".into(),
                approved: args
                    .get("approved")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                shield_mode: args
                    .get("shieldMode")
                    .or_else(|| args.get("shield_mode"))
                    .and_then(Value::as_str)
                    .map(str::to_string),
                text: args.get("text").and_then(Value::as_str).map(str::to_string),
                ..Default::default()
            };
            match computer::perform_action(req, default_shield).await {
                Ok(resp) => Ok(tool_ok_json(serde_json::to_value(resp).unwrap_or_default())),
                Err(e) => Ok(tool_err(e)),
            }
        }
        "computer_press" => {
            let req = ComputerActionReq {
                action: "press".into(),
                approved: args
                    .get("approved")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                shield_mode: args
                    .get("shieldMode")
                    .or_else(|| args.get("shield_mode"))
                    .and_then(Value::as_str)
                    .map(str::to_string),
                key: args.get("key").and_then(Value::as_str).map(str::to_string),
                ..Default::default()
            };
            match computer::perform_action(req, default_shield).await {
                Ok(resp) => Ok(tool_ok_json(serde_json::to_value(resp).unwrap_or_default())),
                Err(e) => Ok(tool_err(e)),
            }
        }
        "vault_list_logins" => {
            let url = args
                .get("url")
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or("");
            let res = if url.is_empty() {
                passwords::list(ctx.vault, ctx.data_dir)
            } else {
                passwords::match_for_url(ctx.vault, ctx.data_dir, url)
            };
            match res {
                // PasswordSummary strictly excludes plaintext password strings.
                Ok(logins) => Ok(tool_ok_json(json!({ "logins": logins }))),
                Err(e) => Ok(tool_err(e.to_string())),
            }
        }
        "connectors_list" => {
            let items =
                connectors::list_connectors(ctx.db, ctx.vault, ctx.data_dir, None, &resolved);
            Ok(tool_ok_json(json!({ "connectors": items })))
        }
        "connector_action" => {
            let Some(cid) = args
                .get("connectorId")
                .or_else(|| args.get("connector_id"))
                .or_else(|| args.get("id"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                return Ok(tool_err("connector_action requires 'connectorId'."));
            };
            let Some(action) = args
                .get("action")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                return Ok(tool_err("connector_action requires 'action'."));
            };
            let params = args.get("params").cloned().unwrap_or_else(|| json!({}));
            match connectors::run_connector_action(ctx.db, ctx.vault, cid, action, params).await {
                Ok(out) => Ok(tool_ok_json(out)),
                Err(e) => Ok(tool_err(e)),
            }
        }
        other => Err((-32602, format!("Unknown tool: {other}"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::passwords::{PasswordInput, add as add_password};

    #[test]
    fn tools_list_exposes_all_18_contracted_tools() {
        let tools_val = list_tools();
        let names: Vec<&str> = tools_val["tools"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|t| t["name"].as_str())
            .collect();
        assert_eq!(names.len(), 18);
        for expected in [
            "browser_start",
            "browser_navigate",
            "browser_snapshot",
            "browser_screenshot",
            "browser_click",
            "browser_type",
            "browser_press",
            "browser_scroll",
            "browser_vault_login",
            "browser_stop",
            "computer_screenshot",
            "computer_windows",
            "computer_click",
            "computer_type",
            "computer_press",
            "vault_list_logins",
            "connectors_list",
            "connector_action",
        ] {
            assert!(names.contains(&expected), "missing MCP tool {expected}");
        }
    }

    #[tokio::test]
    async fn rpc_initialize_policy_and_zero_password_leak_checks() {
        let dir = std::env::temp_dir().join(format!("vc-mcp-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = Db::open_in_memory(&dir).unwrap();
        let vault = SecretVault::new(dir.clone(), true);
        let settings = SettingsStore::new(dir.clone(), json!({}));
        let browser = LiveBrowserManager::new(dir.clone());

        let secret_pw = "SuperSecretVaultPassword_999!";
        let added = add_password(
            &vault,
            &dir,
            PasswordInput {
                name: Some("GitHub".into()),
                site: Some("https://github.com/login".into()),
                username: Some("octo".into()),
                password: Some(secret_pw.into()),
                ..Default::default()
            },
        )
        .unwrap();

        let make_ctx = || McpBuiltinCtx {
            db: &db,
            vault: &vault,
            settings: &settings,
            data_dir: &dir,
            browser: &browser,
        };

        // initialize
        let init = handle_rpc(
            json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize" }),
            make_ctx(),
        )
        .await;
        assert_eq!(init["id"], 1);
        assert_eq!(init["result"]["serverInfo"]["name"], "vectocode-tools");
        assert_eq!(init["result"]["protocolVersion"], "2024-11-05");

        // notifications/initialized
        let notif = handle_rpc(
            json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
            make_ctx(),
        )
        .await;
        assert!(notif["error"].is_null());

        // tools/list
        let list_resp = handle_rpc(
            json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }),
            make_ctx(),
        )
        .await;
        assert_eq!(list_resp["result"]["tools"].as_array().unwrap().len(), 18);

        // vault_list_logins NEVER leaks plaintext password
        let logins_resp = handle_rpc(
            json!({
                "jsonrpc": "2.0",
                "id": 3,
                "method": "tools/call",
                "params": { "name": "vault_list_logins", "arguments": { "url": "https://github.com" } }
            }),
            make_ctx(),
        )
        .await;
        assert_eq!(logins_resp["result"]["isError"], false);
        let dump = serde_json::to_string(&logins_resp).unwrap();
        assert!(dump.contains(&added.id));
        assert!(dump.contains("octo"));
        assert!(
            !dump.contains(secret_pw),
            "vault_list_logins leaked plaintext password!"
        );

        // browser_vault_login fails cleanly when browser is stopped (and never exposes password)
        let vfill_resp = handle_rpc(
            json!({
                "jsonrpc": "2.0",
                "id": 4,
                "method": "tools/call",
                "params": { "name": "browser_vault_login", "arguments": { "entryId": added.id } }
            }),
            make_ctx(),
        )
        .await;
        assert_eq!(vfill_resp["result"]["isError"], true);
        assert!(
            !serde_json::to_string(&vfill_resp)
                .unwrap()
                .contains(secret_pw)
        );

        // computer_click enforces Shield gating under default Balanced mode
        let click_resp = handle_rpc(
            json!({
                "jsonrpc": "2.0",
                "id": 5,
                "method": "tools/call",
                "params": { "name": "computer_click", "arguments": { "x": 10, "y": 20 } }
            }),
            make_ctx(),
        )
        .await;
        assert_eq!(click_resp["result"]["isError"], false);
        assert_eq!(click_resp["result"]["structuredContent"]["ok"], false);
        assert_eq!(
            click_resp["result"]["structuredContent"]["needsConfirmation"],
            true
        );

        // connectors_list works and lists all 8 connectors
        let conn_resp = handle_rpc(
            json!({
                "jsonrpc": "2.0",
                "id": 6,
                "method": "tools/call",
                "params": { "name": "connectors_list", "arguments": {} }
            }),
            make_ctx(),
        )
        .await;
        assert_eq!(
            conn_resp["result"]["structuredContent"]["connectors"]
                .as_array()
                .unwrap()
                .len(),
            8
        );

        // Unknown tool & unknown method return JSON-RPC errors
        let bad_tool = handle_rpc(
            json!({
                "jsonrpc": "2.0",
                "id": 7,
                "method": "tools/call",
                "params": { "name": "nope_tool", "arguments": {} }
            }),
            make_ctx(),
        )
        .await;
        assert_eq!(bad_tool["error"]["code"], -32602);

        let bad_method = handle_rpc(
            json!({ "jsonrpc": "2.0", "id": 8, "method": "unknown/rpc" }),
            make_ctx(),
        )
        .await;
        assert_eq!(bad_method["error"]["code"], -32601);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
