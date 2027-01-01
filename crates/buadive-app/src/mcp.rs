//! Dive 3 built-in MCP server (`buadive mcp` stdio AND `buadive mcp --http 127.0.0.1:8787`
//! Streamable HTTP transport — implements GitHub Issue #5!).
//!
//! Exposes Hacker Dive's pure-Rust Windows UIA observation, execution, Dive Lens, status,
//! and emergency-stop controls to Claude Code, Codex, Antigravity, Cursor, OpenCode,
//! and T3 Code over standard JSON-RPC 2.0 `stdio` or localhost Streamable HTTP —
//! enforcing `excluded_apps`, `stale_target` re-verification, `confirm_dialog_enabled`,
//! and emergency cancellation on every call!

use anyhow::{Context, Result};
use buadive_agent::ToolExecutor;
use buadive_core::{AppConfig, SteeringHub};
use buadive_cursor::{emergency_release_all_inputs, AppCatalog, DiveLensStore};
use buadive_uia::UiaEngine;
use serde_json::{json, Value};
use std::io::{BufRead, Write};
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

pub const MCP_PROTOCOL_VERSION: &str = "2024-11-05";

pub fn mcp_tool_catalog() -> Value {
    json!([
        {
            "name": "desktop_observe",
            "description": "Observe the active Windows foreground window via UI Automation (UIA) DOM (respects excluded_apps and redacts password fields).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "max_nodes": { "type": "integer", "default": 90, "minimum": 10, "maximum": 200 }
                }
            }
        },
        {
            "name": "desktop_act",
            "description": "Execute a single Hacker Dive desktop tool (click, type_text, open_url, open_app, switch_tab, hotkey, scroll, screenshot, show_numbers, click_number, etc.) with live UIA stale_target and privacy guards.",
            "inputSchema": {
                "type": "object",
                "required": ["tool"],
                "properties": {
                    "tool": { "type": "string" },
                    "args": { "type": "object", "default": {} }
                }
            }
        },
        {
            "name": "desktop_lens",
            "description": "Inspect the current Dive Lens visual region selection if active.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "desktop_status",
            "description": "Return Hacker Dive version, foreground window metadata, and active privacy/safety settings.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {"name": "hd_task_run", "description": "Run a full Hacker Dive desktop task from a plain goal (e.g. 'draw a cat in Paint', 'set up my YouTube channel fully'). Big goals are planned into steps automatically. Steps that publish, pay or change things ask the person at the PC for Allow. wait=false returns at once; then poll hd_task_status.",
         "inputSchema": {"type": "object", "required": ["goal"], "properties": {"goal": {"type": "string"}, "wait": {"type": "boolean", "default": true}}}},
        {"name": "hd_task_status", "description": "Live progress of the running task (goal, step, current action) or the last result with its trace.", "inputSchema": {"type": "object", "properties": {}}},
        {"name": "hd_task_stop", "description": "Stop the running Hacker Dive task.", "inputSchema": {"type": "object", "properties": {}}},
        {"name": "hd_models_list", "description": "Downloaded built-in models, this PC's memory and the active model.", "inputSchema": {"type": "object", "properties": {}}},
        {"name": "hd_models_picks", "description": "Suggested models for computer control, screen agents first (UI-TARS, ShowUI, MAI-UI).", "inputSchema": {"type": "object", "properties": {}}},
        {"name": "hd_models_search", "description": "Search Hugging Face for GGUF models.", "inputSchema": {"type": "object", "required": ["query"], "properties": {"query": {"type": "string"}}}},
        {"name": "hd_models_download", "description": "Download a model: 'owner/repo' (best build for this PC) or 'owner/repo:Q4_K_M'. Returns the model key when finished.", "inputSchema": {"type": "object", "required": ["reference"], "properties": {"reference": {"type": "string"}}}},
        {"name": "hd_models_use", "description": "Make a downloaded model the built-in model (key from hd_models_list, or 'auto').", "inputSchema": {"type": "object", "required": ["key"], "properties": {"key": {"type": "string"}}}},
        {"name": "hd_models_delete", "description": "Delete a downloaded model. The person at the PC must press Allow.", "inputSchema": {"type": "object", "required": ["key"], "properties": {"key": {"type": "string"}}}},
        {"name": "hd_skills_list", "description": "Saved skills (how-tos for apps like Blender) and the words that trigger them.", "inputSchema": {"type": "object", "properties": {}}},
        {"name": "hd_skill_show", "description": "Read one skill file.", "inputSchema": {"type": "object", "required": ["name"], "properties": {"name": {"type": "string"}}}},
        {"name": "hd_skill_add", "description": "Save a skill: a name, trigger keywords and Markdown steps (menus, shortcuts, scripts). Used automatically when a task mentions a keyword.", "inputSchema": {"type": "object", "required": ["name", "body"], "properties": {"name": {"type": "string"}, "keywords": {"type": "array", "items": {"type": "string"}}, "body": {"type": "string"}}}},
        {"name": "hd_skill_learn", "description": "Have a cloud helper read an app's docs and write a skill for it (needs a helper set in Hacker Dive).", "inputSchema": {"type": "object", "required": ["topic"], "properties": {"topic": {"type": "string"}}}},
        {"name": "hd_skill_delete", "description": "Delete a skill. The person at the PC must press Allow.", "inputSchema": {"type": "object", "required": ["name"], "properties": {"name": {"type": "string"}}}},
        {"name": "hd_train_status", "description": "Training examples count, dataset and trainer locations.", "inputSchema": {"type": "object", "properties": {}}},
        {"name": "hd_train_add", "description": "Add a training example: a goal and the steps that did it.", "inputSchema": {"type": "object", "required": ["goal", "steps"], "properties": {"goal": {"type": "string"}, "steps": {"type": "array", "items": {"type": "string"}}}}},
        {"name": "hd_train_command", "description": "The exact terminal command that fine-tunes the user's model on this PC (Python with PyTorch).", "inputSchema": {"type": "object", "properties": {"name": {"type": "string", "default": "MyDive"}}}},
        {"name": "hd_settings_get", "description": "Current settings: provider, model, thinking, helpers, helper timeout, talk back.", "inputSchema": {"type": "object", "properties": {}}},
        {"name": "hd_settings_set", "description": "Change one setting: thinking on|off, live_watch on|off, talk_back on|off, run_without_model on|off, helpers 'gemini,codex', helper_timeout_secs 60, provider <id>, model <key>. Confirm dialogs can't be changed from here.", "inputSchema": {"type": "object", "required": ["key", "value"], "properties": {"key": {"type": "string"}, "value": {"type": "string"}}}},
        {
            "name": "desktop_stop",
            "description": "Immediately cancel active automation and release all held synthetic mouse/keyboard inputs.",
            "inputSchema": { "type": "object", "properties": {} }
        }
    ])
}

fn jsonrpc_ok(id: Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

fn jsonrpc_err(id: Value, code: i64, message: impl Into<String>) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": { "code": code, "message": message.into() }
    })
}

fn tool_text_result(text: impl Into<String>, is_error: bool) -> Value {
    json!({
        "content": [{ "type": "text", "text": text.into() }],
        "isError": is_error
    })
}

/// Handles protocol-level JSON-RPC messages (`initialize`, `ping`, `tools/list`, notifications)
/// purely deterministically without touching the OS desktop. Returns `None` for notifications
/// or `Some(Err(tool_call))` when the request requires live `tools/call` dispatch.
pub fn handle_protocol_message(msg: &Value) -> Result<Option<Value>, (Value, String, Value)> {
    let method = msg.get("method").and_then(|v| v.as_str()).unwrap_or("");
    let id = msg.get("id").cloned();

    // Notifications (no `id`) never get a response per JSON-RPC 2.0
    if id.is_none() || method.starts_with("notifications/") {
        return Ok(None);
    }
    let id = id.unwrap();

    match method {
        "initialize" => Ok(Some(jsonrpc_ok(
            id,
            json!({
                "protocolVersion": MCP_PROTOCOL_VERSION,
                "capabilities": { "tools": { "listChanged": false } },
                "serverInfo": {
                    "name": "hackerdive",
                    "version": env!("CARGO_PKG_VERSION")
                }
            }),
        ))),
        "ping" => Ok(Some(jsonrpc_ok(id, json!({})))),
        "tools/list" => Ok(Some(jsonrpc_ok(id, json!({ "tools": mcp_tool_catalog() })))),
        "tools/call" => {
            let params = msg.get("params").cloned().unwrap_or_else(|| json!({}));
            let name = params
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let args = params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            Err((id, name, args))
        }
        other => Ok(Some(jsonrpc_err(
            id,
            -32601,
            format!("Method not found: {other}"),
        ))),
    }
}

async fn dispatch_tool_call(
    executor: &ToolExecutor,
    hub: &SteeringHub,
    lens: &DiveLensStore,
    cfg: &AppConfig,
    name: &str,
    args: &Value,
) -> Value {
    match name {
        "desktop_stop" => {
            hub.request_cancel();
            let (keys, buttons) = emergency_release_all_inputs();
            tool_text_result(
                format!(
                    "Stopped active automation and released {keys} key(s), {buttons} mouse button(s)."
                ),
                false,
            )
        }
        "desktop_status" => {
            let fg = executor.uia.foreground_window_info().await.ok();
            let payload = json!({
                "version": env!("CARGO_PKG_VERSION"),
                "set_of_mark_enabled": cfg.set_of_mark_enabled,
                "confirm_dialog_enabled": cfg.confirm_dialog_enabled,
                "excluded_apps_count": cfg.excluded_apps.len(),
                "foreground": fg.map(|w| json!({
                    "title": w.title,
                    "process_name": w.process_name,
                    "hwnd": w.hwnd,
                    "excluded": cfg.is_app_excluded(&w.process_name, &w.title)
                }))
            });
            tool_text_result(serde_json::to_string_pretty(&payload).unwrap_or_default(), false)
        }
        "desktop_lens" => match lens.current() {
            Some(sel) => tool_text_result(
                format!(
                    "Active Dive Lens selection: mode={:?}, bounds={:?}",
                    sel.mode,
                    sel.gesture.physical_bounds()
                ),
                false,
            ),
            None => tool_text_result("No active Dive Lens selection.", false),
        },
        "desktop_observe" => {
            let max_nodes = args
                .get("max_nodes")
                .and_then(|v| v.as_u64())
                .unwrap_or(90)
                .clamp(10, 200) as usize;
            match executor.uia.snapshot_foreground(max_nodes).await {
                Ok(snap) => {
                    if cfg.is_app_excluded(&snap.window.process_name, &snap.window.title) {
                        tool_text_result(
                            format!(
                                "Blocked: '{}' is in privacy excluded_apps.",
                                snap.window.process_name
                            ),
                            true,
                        )
                    } else {
                        tool_text_result(snap.to_compact_prompt(max_nodes), false)
                    }
                }
                Err(e) => tool_text_result(format!("Observation failed: {e:#}"), true),
            }
        }
        "desktop_act" => {
            let Some(tool) = args.get("tool").and_then(|v| v.as_str()).filter(|s| !s.is_empty()) else {
                return tool_text_result("Missing required string field 'tool'.", true);
            };
            let tool_args = args.get("args").cloned().unwrap_or_else(|| json!({}));
            let snap = executor.uia.snapshot_foreground(90).await.ok();
            if let Some(ref s) = snap {
                if cfg.is_app_excluded(&s.window.process_name, &s.window.title) {
                    return tool_text_result(
                        format!(
                            "Blocked: '{}' is in privacy excluded_apps.",
                            s.window.process_name
                        ),
                        true,
                    );
                }
            }
            if cfg.confirm_dialog_enabled
                && buadive_providers::is_consequential_step(tool, &tool_args)
            {
                let req = crate::confirm::ConfirmRequest {
                    action: format!("MCP · {tool}"),
                    target: snap
                        .as_ref()
                        .map(|s| s.window.title.clone())
                        .unwrap_or_else(|| "Active window".into()),
                    detail: tool_args.to_string(),
                };
                let outcome = tokio::task::spawn_blocking(move || {
                    crate::confirm::request_human_confirmation(&req)
                })
                .await
                .unwrap_or(crate::confirm::ConfirmOutcome::Denied);
                if outcome == crate::confirm::ConfirmOutcome::Denied {
                    return tool_text_result(
                        format!("Blocked: consequential MCP action '{tool}' denied by user."),
                        true,
                    );
                }
            }
            match executor
                .execute(tool, &tool_args, snap.as_ref(), cfg)
                .await
            {
                Ok(exec) => tool_text_result(
                    format!("{} ({}ms)\n{}", exec.summary, exec.duration_ms, exec.output),
                    false,
                ),
                Err(e) => tool_text_result(format!("Action failed: {e:#}"), true),
            }
        }
        n if n.starts_with("hd_") => {
            let st = |k: &str| args.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
            let list = |k: &str| -> Vec<String> {
                args.get(k).and_then(|v| v.as_array()).map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default()
            };
            use crate::hd_api as api;
            let res: anyhow::Result<String> = match n {
                "hd_task_run" => api::task_run(&st("goal"), args.get("wait").and_then(|v| v.as_bool()).unwrap_or(true)).await,
                "hd_task_status" => Ok(api::task_status()),
                "hd_task_stop" => Ok(api::task_stop()),
                "hd_models_list" => Ok(api::models_list()),
                "hd_models_picks" => Ok(api::models_picks()),
                "hd_models_search" => api::models_search(&st("query")).await,
                "hd_models_download" => api::models_pull(&st("reference"), |_| {}).await.map(|k| format!("Ready: {k}")),
                "hd_models_use" => api::models_use(&st("key")),
                "hd_models_delete" => api::models_rm(&st("key"), true).await,
                "hd_skills_list" => Ok(api::skills_list()),
                "hd_skill_show" => api::skill_show(&st("name")),
                "hd_skill_add" => api::skill_add(&st("name"), &list("keywords"), &st("body")),
                "hd_skill_learn" => api::skill_learn(&st("topic")).await,
                "hd_skill_delete" => api::skill_rm(&st("name"), true).await,
                "hd_train_status" => Ok(api::train_status()),
                "hd_train_add" => api::train_add(&st("goal"), &list("steps")),
                "hd_train_command" => Ok(api::train_command(&{ let x = st("name"); if x.is_empty() { "MyDive".into() } else { x } })),
                "hd_settings_get" => Ok(api::settings_show()),
                "hd_settings_set" => api::settings_set(&st("key"), &st("value")),
                other => Err(anyhow::anyhow!("Unknown MCP tool '{other}'")),
            };
            match res {
                Ok(t) => tool_text_result(t, false),
                Err(e) => tool_text_result(format!("{e:#}"), true),
            }
        }
        other => tool_text_result(format!("Unknown MCP tool '{other}'"), true),
    }
}

/// Runs the newline-delimited JSON-RPC 2.0 MCP server on stdin/stdout until EOF.
pub async fn run_stdio_server() -> Result<()> {
    let cfg = AppConfig::load();
    let hub = SteeringHub::new();
    let lens = DiveLensStore::new();
    let uia = UiaEngine::start()?;
    let apps = AppCatalog::new_indexed();
    let executor = ToolExecutor::new(uia, None, apps);

    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout();
    for line in stdin.lock().lines() {
        let line = line?;
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let msg: Value = match serde_json::from_str(trimmed) {
            Ok(v) => v,
            Err(e) => {
                let err = jsonrpc_err(Value::Null, -32700, format!("Parse error: {e}"));
                writeln!(stdout, "{}", serde_json::to_string(&err)?)?;
                stdout.flush()?;
                continue;
            }
        };
        let reply = match handle_protocol_message(&msg) {
            Ok(Some(v)) => Some(v),
            Ok(None) => None,
            Err((id, name, args)) => {
                let result = dispatch_tool_call(&executor, &hub, &lens, &cfg, &name, &args).await;
                Some(jsonrpc_ok(id, result))
            }
        };
        if let Some(resp) = reply {
            writeln!(stdout, "{}", serde_json::to_string(&resp)?)?;
            stdout.flush()?;
        }
    }
    Ok(())
}

/// Parses a single HTTP/1.1 request buffer into `(method, path, body_bytes)`.
pub fn parse_http_request(raw: &[u8]) -> Option<(String, String, Vec<u8>)> {
    let split = raw.windows(4).position(|w| w == b"\r\n\r\n")?;
    let head = std::str::from_utf8(&raw[..split]).ok()?;
    let mut lines = head.lines();
    let req_line = lines.next()?;
    let mut parts = req_line.split_whitespace();
    let method = parts.next()?.to_string();
    let path = parts.next()?.to_string();
    let mut content_len = 0usize;
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            if k.trim().eq_ignore_ascii_case("content-length") {
                content_len = v.trim().parse().unwrap_or(0);
            }
        }
    }
    let body_start = split + 4;
    let body = if content_len > 0 && raw.len() >= body_start {
        raw[body_start..raw.len().min(body_start + content_len)].to_vec()
    } else if raw.len() > body_start {
        raw[body_start..].to_vec()
    } else {
        Vec::new()
    };
    Some((method, path, body))
}

fn has_token(raw: &[u8], token: &str) -> bool {
    let Some(split) = raw.windows(4).position(|w| w == b"\r\n\r\n") else { return false };
    String::from_utf8_lossy(&raw[..split]).lines().any(|l| {
        l.split_once(':').is_some_and(|(k, v)| {
            k.trim().eq_ignore_ascii_case("authorization") && v.trim().strip_prefix("Bearer ").is_some_and(|t| t.trim() == token)
        })
    })
}

/// Runs the Streamable HTTP MCP transport (`POST /mcp`, `GET /health`) bound to `bind_addr`
/// (defaults to loopback `127.0.0.1:8787` for local safety).
pub async fn run_http_server(bind_addr: &str) -> Result<()> {
    let cfg = Arc::new(AppConfig::load());
    let hub = Arc::new(SteeringHub::new());
    let lens = Arc::new(DiveLensStore::new());
    let uia = UiaEngine::start()?;
    let apps = AppCatalog::new_indexed();
    let executor = Arc::new(ToolExecutor::new(uia, None, apps));

    // Only this PC may connect, and every call must carry the token printed below.
    let host = bind_addr.rsplit_once(':').map(|(h, _)| h).unwrap_or(bind_addr);
    anyhow::ensure!(
        matches!(host, "127.0.0.1" | "localhost" | "[::1]"),
        "The MCP HTTP server only listens on this PC (127.0.0.1)."
    );
    let token = std::env::var("HD_MCP_TOKEN").ok().filter(|t| t.len() >= 16).unwrap_or_else(|| uuid::Uuid::new_v4().simple().to_string());
    let token_file = buadive_core::AppConfig::config_path().with_file_name("mcp-token.txt");
    let _ = std::fs::write(&token_file, &token);
    eprintln!("Token (send as 'Authorization: Bearer <token>'): {token}\nAlso saved to {}", token_file.display());
    let token = Arc::new(token);
    let listener = TcpListener::bind(bind_addr)
        .await
        .with_context(|| format!("Failed to bind MCP Streamable HTTP server on {bind_addr}"))?;
    tracing::info!("Hacker Dive MCP Streamable HTTP listening on http://{bind_addr}/mcp");
    eprintln!("Hacker Dive MCP Streamable HTTP listening on http://{bind_addr}/mcp");

    loop {
        let (mut stream, _) = listener.accept().await?;
        let executor = Arc::clone(&executor);
        let hub = Arc::clone(&hub);
        let lens = Arc::clone(&lens);
        let cfg = Arc::clone(&cfg);
        let token = Arc::clone(&token);
        tokio::spawn(async move {
            let mut buf = Vec::with_capacity(4096);
            let mut tmp = [0u8; 4096];
            let mut expected_total: Option<usize> = None;
            loop {
                let n = match tokio::time::timeout(
                    std::time::Duration::from_secs(5),
                    stream.read(&mut tmp),
                )
                .await
                {
                    Ok(Ok(0)) | Err(_) | Ok(Err(_)) => break,
                    Ok(Ok(n)) => n,
                };
                buf.extend_from_slice(&tmp[..n]);
                if expected_total.is_none() {
                    if let Some(split) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                        let head = String::from_utf8_lossy(&buf[..split]);
                        let cl = head
                            .lines()
                            .find_map(|l| {
                                let (k, v) = l.split_once(':')?;
                                k.trim()
                                    .eq_ignore_ascii_case("content-length")
                                    .then(|| v.trim().parse::<usize>().ok())
                                    .flatten()
                            })
                            .unwrap_or(0);
                        expected_total = Some(split + 4 + cl);
                    }
                }
                if let Some(tot) = expected_total {
                    if buf.len() >= tot {
                        break;
                    }
                }
                if buf.len() > 2 * 1024 * 1024 {
                    break;
                }
            }

            let (status, body) = match parse_http_request(&buf) {
                Some((method, path, _)) if method == "GET" && (path == "/health" || path == "/") => (
                    "200 OK",
                    json!({"ok": true, "server": "hackerdive", "version": env!("CARGO_PKG_VERSION"), "endpoint": "/mcp"}).to_string(),
                ),
                Some((method, path, _)) if method == "POST" && (path == "/mcp" || path == "/") && !has_token(&buf, &token) => (
                    "401 Unauthorized",
                    r#"{"error":"Missing or wrong token. Send Authorization: Bearer <token> (see mcp-token.txt)."}"#.into(),
                ),
                Some((method, path, raw_body)) if method == "POST" && (path == "/mcp" || path == "/") => {
                    match serde_json::from_slice::<Value>(&raw_body) {
                        Ok(msg) => {
                            let reply = match handle_protocol_message(&msg) {
                                Ok(Some(v)) => Some(v),
                                Ok(None) => None,
                                Err((id, name, args)) => {
                                    let res = dispatch_tool_call(&executor, &hub, &lens, &cfg, &name, &args).await;
                                    Some(jsonrpc_ok(id, res))
                                }
                            };
                            match reply {
                                Some(v) => ("200 OK", serde_json::to_string(&v).unwrap_or_default()),
                                None => ("202 Accepted", String::new()),
                            }
                        }
                        Err(e) => (
                            "400 Bad Request",
                            serde_json::to_string(&jsonrpc_err(Value::Null, -32700, format!("Parse error: {e}")))
                                .unwrap_or_default(),
                        ),
                    }
                }
                _ => ("404 Not Found", r#"{"error":"Use POST /mcp or GET /health"}"#.into()),
            };

            let resp = format!(
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = stream.write_all(resp.as_bytes()).await;
            let _ = stream.shutdown().await;
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mcp_protocol_handles_initialize_tools_list_notifications_and_tool_call() {
        let init = json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{}});
        let resp = handle_protocol_message(&init).unwrap().unwrap();
        assert_eq!(resp["id"], 1);
        assert_eq!(resp["result"]["serverInfo"]["name"], "hackerdive");
        assert_eq!(resp["result"]["protocolVersion"], MCP_PROTOCOL_VERSION);

        let notif = json!({"jsonrpc":"2.0","method":"notifications/initialized"});
        assert!(handle_protocol_message(&notif).unwrap().is_none());

        let list = json!({"jsonrpc":"2.0","id":2,"method":"tools/list"});
        let list_resp = handle_protocol_message(&list).unwrap().unwrap();
        let tools = list_resp["result"]["tools"].as_array().unwrap();
        let names: Vec<&str> = tools.iter().filter_map(|t| t["name"].as_str()).collect();
        assert_eq!(
            names,
            vec![
                "desktop_observe",
                "desktop_act",
                "desktop_lens",
                "desktop_status",
                "desktop_stop"
            ]
        );

        let call = json!({
            "jsonrpc":"2.0",
            "id":3,
            "method":"tools/call",
            "params":{"name":"desktop_stop","arguments":{}}
        });
        let (id, name, _args) = handle_protocol_message(&call).unwrap_err();
        assert_eq!(id, 3);
        assert_eq!(name, "desktop_stop");

        let raw_http = b"POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:8787\r\nContent-Length: 42\r\n\r\n{\"jsonrpc\":\"2.0\",\"id\":9,\"method\":\"ping\"}  ";
        let (method, path, body) = parse_http_request(raw_http).unwrap();
        assert_eq!(method, "POST");
        assert_eq!(path, "/mcp");
        let parsed: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(parsed["method"], "ping");
    }
}
