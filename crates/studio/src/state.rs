//! Shared Studio state: lake, streams, pipelines, report workspace, agent config
//! and in-flight chat jobs.

use graphcraft_agent::{AgentConfig, ChatMessage};
use graphcraft_core::workspace::Workspace;
use graphcraft_lake::Lake;
use graphcraft_pipelines::PipelineStore;
use graphcraft_streams::StreamRuntime;
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// One chat turn. Events are append-only strings of JSON so the HTTP layer can
/// serve `?after=N` without holding a lock for long.
pub struct ChatJob {
    pub id: String,
    pub events: Mutex<Vec<Value>>,
    pub done: AtomicBool,
    pub cancelled: AtomicBool,
    pub error: Mutex<Option<String>>,
    pub created_at: i64,
}

impl ChatJob {
    pub fn new(id: String) -> ChatJob {
        ChatJob {
            id,
            events: Mutex::new(Vec::new()),
            done: AtomicBool::new(false),
            cancelled: AtomicBool::new(false),
            error: Mutex::new(None),
            created_at: crate::now_ms(),
        }
    }

    pub fn push(&self, v: Value) {
        if let Ok(mut events) = self.events.lock() {
            events.push(v);
        }
    }

    pub fn snapshot(&self, after: usize) -> (Vec<Value>, bool) {
        let events = self.events.lock().map(|e| e.clone()).unwrap_or_default();
        let slice = events.get(after..).unwrap_or(&[]).to_vec();
        (slice, self.done.load(Ordering::SeqCst))
    }

    pub fn finish(&self) {
        self.done.store(true, Ordering::SeqCst);
    }
}

pub struct Studio {
    pub root: PathBuf,
    pub lake: Lake,
    pub streams: StreamRuntime,
    pub pipelines: PipelineStore,
    pub report: Mutex<Workspace>,
    pub report_path: PathBuf,
    pub agent: Mutex<AgentConfig>,
    pub jobs: Mutex<HashMap<String, Arc<ChatJob>>>,
    pub started_at: i64,
}

impl Studio {
    pub fn open(root: impl AsRef<Path>) -> Result<Arc<Studio>, String> {
        let root = root.as_ref().to_path_buf();
        std::fs::create_dir_all(&root).map_err(|e| format!("create {}: {e}", root.display()))?;
        let lake = Lake::open(&root).map_err(|e| e.message())?;
        crate::seed::seed_lake(&lake)?;
        let streams = StreamRuntime::open_at(
            Lake::open(&root).map_err(|e| e.message())?,
            root.join("streams"),
        )
        .map_err(|e| e.to_string())?;
        crate::seed::seed_streams(&streams)?;
        let pipelines = PipelineStore::open(&root).map_err(|e| e.to_string())?;
        crate::seed::seed_pipelines(&lake, &pipelines)?;

        let report_path = root.join("reports").join("contoso.json");
        let mut workspace = match Workspace::load(&report_path) {
            Ok(ws) => ws,
            Err(_) => {
                let mut ws = Workspace::demo();
                crate::seed::save_report(&mut ws, &report_path)?;
                ws
            }
        };
        // Make sure a stale project file still opens if the model changes.
        let _ = workspace.save(&report_path);

        let mut agent =
            AgentConfig::load(&root).unwrap_or_else(|_| crate::seed::default_agent_config());
        if agent.active_provider.is_none() {
            let ready = agent.providers.iter().find(|p| {
                p.api_key.as_deref().is_some_and(|k| !k.trim().is_empty())
                    || p.api_key_env
                        .as_deref()
                        .is_some_and(|name| std::env::var(name).is_ok())
            });
            agent.active_provider = ready
                .map(|p| p.id.clone())
                .or_else(|| Some("deepseek".into()));
        }

        Ok(Arc::new(Studio {
            root,
            lake,
            streams,
            pipelines,
            report: Mutex::new(workspace),
            report_path,
            agent: Mutex::new(agent),
            jobs: Mutex::new(HashMap::new()),
            started_at: crate::now_ms(),
        }))
    }

    /// Report pages and visuals, for the Reports view and `report_state`.
    pub fn report_json(&self) -> Value {
        let ws = match self.report.lock() {
            Ok(w) => w,
            Err(p) => p.into_inner(),
        };
        let pages: Vec<Value> = ws
            .dashboard
            .items
            .iter()
            .enumerate()
            .map(|(index, page)| {
                let visuals: Vec<Value> = page
                    .visuals
                    .iter()
                    .map(|v| {
                        serde_json::json!({
                            "id": v.id,
                            "title": v.title,
                            "kind": v.kind.slug(),
                            "w": v.w,
                            "h": v.h,
                        })
                    })
                    .collect();
                serde_json::json!({
                    "index": index,
                    "name": page.name,
                    "active": index == ws.dashboard.active,
                    "visuals": visuals,
                })
            })
            .collect();
        serde_json::json!({
            "name": ws.name,
            "revision": ws.revision,
            "pages": pages,
            "canvas": { "width": ws.dashboard.canvas_width, "height": ws.dashboard.canvas_height },
            "fields": ws.ds().fields().map(|(t, c)| format!("{}.{}", t.name, c.name)).collect::<Vec<_>>(),
            "measures": ws.ds().measures.iter().map(|m| m.name.clone()).collect::<Vec<_>>(),
            "actions": ws.actions.iter().rev().take(20).map(|a| serde_json::json!({
                "seq": a.seq, "actor": a.actor, "actor_name": a.actor_name,
                "tool": a.tool, "summary": a.summary, "at": a.at,
            })).collect::<Vec<_>>(),
        })
    }

    pub fn report_svg(&self, page: Option<usize>) -> Result<String, String> {
        let ws = self
            .report
            .lock()
            .map_err(|_| "report lock poisoned".to_string())?;
        let index = page.unwrap_or(ws.dashboard.active);
        if !ws
            .dashboard
            .items
            .iter()
            .enumerate()
            .any(|(i, _)| i == index)
        {
            return Err(format!("report page {index} does not exist"));
        }
        if index == ws.dashboard.active {
            let dashboard = &ws.dashboard.items[index];
            return Ok(ws
                .scene(dashboard.canvas_width, dashboard.canvas_height)
                .to_svg());
        }
        // `Workspace::scene` renders the active page. For a background page,
        // render a clone with that page active so filters and slicers are the
        // page's own.
        let mut clone = ws.clone();
        clone.dashboard.active = index;
        let dashboard = &clone.dashboard.items[index];
        let theme = clone.theme();
        let views = clone.views();
        let scene = graphcraft_core::layout::build_dashboard(
            &dashboard.visuals,
            &views,
            &theme,
            dashboard.canvas_width,
            dashboard.canvas_height,
            &theme.background,
        );
        Ok(scene.to_svg())
    }

    pub fn visual_svg(&self, id: &str) -> Result<String, String> {
        let ws = self
            .report
            .lock()
            .map_err(|_| "report lock poisoned".to_string())?;
        let page_index = ws
            .dashboard
            .items
            .iter()
            .position(|p| p.visuals.iter().any(|v| v.id == id))
            .ok_or_else(|| format!("visual {id} does not exist"))?;
        let mut clone = ws.clone();
        clone.dashboard.active = page_index;
        let visual = clone
            .dashboard
            .get(id)
            .ok_or_else(|| format!("visual {id} does not exist"))?;
        Ok(clone.visual_scene(id, visual.w, visual.h)?.to_svg())
    }

    pub fn save_report(&self) -> Result<(), String> {
        let mut ws = self
            .report
            .lock()
            .map_err(|_| "report lock poisoned".to_string())?;
        let path = self.report_path.clone();
        ws.save(&path)
    }

    pub fn masked_agent(&self) -> Value {
        let cfg = match self.agent.lock() {
            Ok(c) => c,
            Err(p) => p.into_inner(),
        };
        let mut value = cfg.masked();
        if let Some(obj) = value.as_object_mut() {
            obj.insert(
                "presets".into(),
                serde_json::to_value(graphcraft_agent::presets()).unwrap_or(Value::Null),
            );
            obj.insert(
                "storage".into(),
                serde_json::json!(self.root.display().to_string()),
            );
            if let Some(temp) = obj.get("temperature").and_then(|v| v.as_f64()) {
                obj.insert(
                    "temperature".into(),
                    serde_json::json!((temp * 100.0).round() / 100.0),
                );
            }
        }
        value
    }

    pub fn tools_json(&self) -> Value {
        serde_json::to_value(crate::tools::defs()).unwrap_or(Value::Null)
    }

    pub fn history_messages(history: &[Value]) -> Vec<ChatMessage> {
        history
            .iter()
            .filter_map(|m| {
                let role = m.get("role")?.as_str()?.to_string();
                if role != "user" && role != "assistant" {
                    return None;
                }
                Some(ChatMessage {
                    role,
                    content: m
                        .get("content")
                        .and_then(|c| c.as_str())
                        .unwrap_or("")
                        .to_string(),
                    tool_calls: vec![],
                    tool_call_id: None,
                    name: None,
                })
            })
            .take(12)
            .collect()
    }
}
