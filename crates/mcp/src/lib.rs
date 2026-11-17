//! Model Context Protocol server for GraphCraft.
//!
//! Wire format is JSON-RPC 2.0. Three transports share one dispatcher:
//! stdio (the MCP default), newline delimited TCP (for a running app) and a
//! small HTTP endpoint that accepts batched JSON-RPC posts.
//!
//! The server is deliberately thin: every tool is implemented in
//! `graphcraft_core::tools`, which is also what the desktop UI calls.

pub mod transport;

use base64::Engine;
use graphcraft_core::tools::{self, ToolOutcome};
use graphcraft_core::workspace::Workspace;
use serde_json::{Value as J, json};
use std::sync::{Arc, Mutex};

pub const PROTOCOL_VERSION: &str = "2025-06-18";
pub const SERVER_NAME: &str = "graphcraft";

pub type SharedWorkspace = Arc<Mutex<Workspace>>;
/// Called after every successful mutation so the desktop UI can repaint.
pub type Notifier = Arc<dyn Fn() + Send + Sync>;

#[derive(Clone)]
pub struct Server {
    pub ws: SharedWorkspace,
    pub notify: Option<Notifier>,
    pub initialized: Arc<Mutex<bool>>,
}

impl Server {
    pub fn new(ws: Workspace) -> Self {
        Self {
            ws: Arc::new(Mutex::new(ws)),
            notify: None,
            initialized: Arc::new(Mutex::new(false)),
        }
    }

    pub fn with_notifier(ws: SharedWorkspace, notify: Notifier) -> Self {
        Self {
            ws,
            notify: Some(notify),
            initialized: Arc::new(Mutex::new(false)),
        }
    }

    /// Handle one JSON-RPC message. Returns `None` for notifications.
    pub fn handle(&self, msg: &J) -> Option<J> {
        if let Some(batch) = msg.as_array() {
            let out: Vec<J> = batch.iter().filter_map(|m| self.handle(m)).collect();
            return Some(J::Array(out));
        }
        let id = msg.get("id").cloned();
        let method = msg.get("method").and_then(|m| m.as_str()).unwrap_or("");
        let params = msg.get("params").cloned().unwrap_or_else(|| json!({}));
        if id.is_none() {
            // Notification.
            if method == "notifications/initialized" {
                if let Ok(mut init) = self.initialized.lock() {
                    *init = true;
                }
            }
            return None;
        }
        let id = id.unwrap();
        let result = match method {
            "initialize" => Ok(json!({
                "protocolVersion": params.get("protocolVersion").and_then(|v| v.as_str()).unwrap_or(PROTOCOL_VERSION),
                "capabilities": {
                    "tools": { "listChanged": false },
                    "resources": { "subscribe": false, "listChanged": false }
                },
                "serverInfo": {
                    "name": SERVER_NAME,
                    "title": "GraphCraft",
                    "version": env!("CARGO_PKG_VERSION")
                },
                "instructions": "GraphCraft is agent native data visualisation. Start with graphcraft_get_workspace, then graphcraft_describe_dataset. Create visuals with graphcraft_create_visual using field wells, check your work with graphcraft_render (PNG), and finish with graphcraft_audit. Every change is undoable and attributed."
            })),
            "ping" => Ok(json!({})),
            "tools/list" => Ok(json!({ "tools": tools::to_json_defs() })),
            "tools/call" => self.call_tool(&params),
            "resources/list" => Ok(json!({ "resources": resources() })),
            "resources/templates/list" => Ok(json!({ "resourceTemplates": [
                {
                    "uriTemplate": "graphcraft://scene/{visual_id}",
                    "name": "Visual scene",
                    "description": "SVG scene of one visual",
                    "mimeType": "image/svg+xml"
                }
            ]})),
            "resources/read" => self.read_resource(&params),
            other => Err((-32601, format!("method not found: {other}"))),
        };
        Some(match result {
            Ok(v) => json!({ "jsonrpc": "2.0", "id": id, "result": v }),
            Err((code, message)) => {
                json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
            }
        })
    }

    fn call_tool(&self, params: &J) -> Result<J, (i32, String)> {
        let name = params
            .get("name")
            .and_then(|v| v.as_str())
            .ok_or((-32602, "tools/call needs a tool name".to_string()))?;
        let args = params
            .get("arguments")
            .cloned()
            .unwrap_or_else(|| json!({}));
        let mut ws = self
            .ws
            .lock()
            .map_err(|_| (-32603, "workspace lock poisoned".to_string()))?;
        let revision_before = ws.revision;
        let actor = if name == "graphcraft_get_workspace"
            || name == "graphcraft_describe_dataset"
            || name == "graphcraft_list_visuals"
            || name == "graphcraft_get_visual"
            || name == "graphcraft_query"
            || name == "graphcraft_audit"
            || name == "graphcraft_history"
            || name == "graphcraft_suggest_visual"
            || name == "graphcraft_evaluate_dax"
            || name == "graphcraft_list_steps"
        {
            "system"
        } else {
            "agent"
        };
        match tools::call(&mut ws, name, &args, actor) {
            Ok(outcome) => {
                let changed = ws.revision != revision_before;
                drop(ws);
                if changed {
                    if let Some(n) = &self.notify {
                        n();
                    }
                }
                Ok(content(&outcome))
            }
            Err(e) => Ok(json!({
                "content": [{ "type": "text", "text": format!("Error: {e}") }],
                "isError": true
            })),
        }
    }

    fn read_resource(&self, params: &J) -> Result<J, (i32, String)> {
        let uri = params
            .get("uri")
            .and_then(|v| v.as_str())
            .ok_or((-32602, "resources/read needs a uri".to_string()))?;
        let ws = self
            .ws
            .lock()
            .map_err(|_| (-32603, "workspace lock poisoned".to_string()))?;
        if let Some(id) = uri.strip_prefix("graphcraft://scene/") {
            let v = ws
                .dashboard
                .get(id)
                .ok_or((-32602, format!("no visual {id}")))?;
            let scene = ws.visual_scene(id, v.w, v.h).map_err(|e| (-32602, e))?;
            return Ok(json!({
                "contents": [{
                    "uri": uri,
                    "mimeType": "image/svg+xml",
                    "text": scene.to_svg()
                }]
            }));
        }
        let (text, mime) = match uri {
            "graphcraft://workspace" => {
                let out = tools::call(
                    &mut ws.clone(),
                    "graphcraft_get_workspace",
                    &json!({}),
                    "system",
                )
                .map_err(|e| (-32603, e))?;
                (out.text, "text/plain")
            }
            "graphcraft://schema" => (
                serde_json::to_string_pretty(&tools::schema_manifest()).unwrap_or_default(),
                "application/json",
            ),
            "graphcraft://dataset" => {
                let out = tools::call(
                    &mut ws.clone(),
                    "graphcraft_describe_dataset",
                    &json!({}),
                    "system",
                )
                .map_err(|e| (-32603, e))?;
                (out.text, "text/plain")
            }
            other => return Err((-32602, format!("unknown resource {other}"))),
        };
        Ok(json!({
            "contents": [{ "uri": uri, "mimeType": mime, "text": text }]
        }))
    }
}

fn content(out: &ToolOutcome) -> J {
    let mut content = vec![json!({ "type": "text", "text": out.text })];
    if let Some(png) = &out.png {
        content.push(json!({
            "type": "image",
            "data": base64::engine::general_purpose::STANDARD.encode(png),
            "mimeType": "image/png"
        }));
    }
    if let Some(svg) = &out.svg {
        content.push(json!({
            "type": "text",
            "text": svg,
            "_meta": { "mimeType": "image/svg+xml" }
        }));
    }
    let mut v = json!({ "content": content });
    if let Some(structured) = &out.structured {
        v["structuredContent"] = structured.clone();
    }
    if !out.files.is_empty() {
        v["_meta"] = json!({ "files": out.files });
    }
    v
}

pub fn resources() -> Vec<J> {
    vec![
        json!({
            "uri": "graphcraft://workspace",
            "name": "Workspace",
            "description": "Revision, theme, selection, dataset summary and visuals with field wells.",
            "mimeType": "text/plain"
        }),
        json!({
            "uri": "graphcraft://schema",
            "name": "Schema manifest",
            "description": "Self description: concepts, tool schemas, resources and a suggested workflow.",
            "mimeType": "application/json"
        }),
        json!({
            "uri": "graphcraft://dataset",
            "name": "Dataset",
            "description": "Tables, columns, types, samples, relationships and measures.",
            "mimeType": "text/plain"
        }),
    ]
}

/// One-shot helper used by tests and by the stdio transport.
pub fn handle_json_line(server: &Server, line: &str) -> Option<String> {
    let msg: J = match serde_json::from_str(line) {
        Ok(v) => v,
        Err(e) => {
            return Some(
                json!({
                    "jsonrpc": "2.0",
                    "id": J::Null,
                    "error": { "code": -32700, "message": format!("parse error: {e}") }
                })
                .to_string(),
            );
        }
    };
    server.handle(&msg).map(|v| v.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initialize_and_list_tools() {
        let s = Server::new(Workspace::demo());
        let init = s
            .handle(&json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}))
            .unwrap();
        assert_eq!(init["result"]["serverInfo"]["name"], "graphcraft");
        let list = s
            .handle(&json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}))
            .unwrap();
        assert!(list["result"]["tools"].as_array().unwrap().len() > 20);
    }

    #[test]
    fn tool_call_creates_and_renders() {
        let s = Server::new(Workspace::demo());
        let created = s
            .handle(&json!({
                "jsonrpc":"2.0","id":3,"method":"tools/call",
                "params":{"name":"graphcraft_create_visual","arguments":{
                    "kind":"bar","title":"Test bar",
                    "fields":{"category":["Product.Product Category"],"values":["Sales.Total Sales"]}
                }}
            }))
            .unwrap();
        assert!(
            created["result"]["structuredContent"]["visual_id"]
                .as_str()
                .is_some()
        );
        let rendered = s
            .handle(&json!({
                "jsonrpc":"2.0","id":4,"method":"tools/call",
                "params":{"name":"graphcraft_render","arguments":{"format":"png"}}
            }))
            .unwrap();
        let content = rendered["result"]["content"].as_array().unwrap();
        assert!(content.iter().any(|c| c["type"] == "image"));
    }

    #[test]
    fn unknown_tool_is_an_error_result() {
        let s = Server::new(Workspace::demo());
        let r = s
            .handle(&json!({"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"nope","arguments":{}}}))
            .unwrap();
        assert_eq!(r["result"]["isError"], true);
    }

    #[test]
    fn resources_read() {
        let s = Server::new(Workspace::demo());
        let r = s
            .handle(&json!({"jsonrpc":"2.0","id":6,"method":"resources/read","params":{"uri":"graphcraft://schema"}}))
            .unwrap();
        assert!(
            r["result"]["contents"][0]["text"]
                .as_str()
                .unwrap()
                .contains("graphcraft")
        );
    }

    #[test]
    fn notifications_have_no_response() {
        let s = Server::new(Workspace::demo());
        assert!(
            s.handle(&json!({"jsonrpc":"2.0","method":"notifications/initialized"}))
                .is_none()
        );
    }
}
