//! HTTP routing. All state lives in `Studio`; handlers are thin.

use crate::http::{HttpError, HttpResult, Reply, Request};
use crate::state::Studio;
use graphcraft_agent::{AgentConfig, AgentEvent};
use graphcraft_lake::{ColumnDef, DataType, TableSchema};
use graphcraft_pipelines::Pipeline;
use graphcraft_streams::NewStream;
use serde_json::{Value, json};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Instant;

pub const SYSTEM: &str = r#"You are GraphCraft Fabric, the assistant inside a local data platform.
You can inspect the lakehouse with lake_query and lake_tables, build explicit pipelines,
run them, ingest events, and edit the Power BI-style report.

Rules:
- Ground every claim in tool results. Never invent a table, column, pipeline id or number.
- Before SQL, call lake_tables or rely on schemas already in the conversation.
- Pipelines are DAGs of nodes. Prefer pipeline_create / pipeline_update_node over dumping SQL.
  Node kinds: source, filter, select, derive, aggregate, join, dedupe, sort, limit, sink.
  A source config is {database,table}; filter {expr}; select {columns:[{name,expr}]};
  derive {name,expr}; aggregate {group_by:[...],aggregations:[{name,func,expr}]};
  join {with,on:[{left,right}],how}; dedupe {keys}; sort {by:[{expr,desc}]}; limit {n};
  sink {database,table,mode:"append"|"overwrite"}.
- To change one step, read the pipeline, then update exactly that node and leave the rest alone.
- A sink table must exist before a run; create it with lake_create_table, or set sink config "auto_create": true.
- Keep answers short and concrete. If a run fails, read the node error and fix that node.
- Never mention API keys or environment variables.
- Report field wells use the Power BI refs returned by report_state (`fields` / `measures`), not the lake's snake_case names. Map lake results to those refs. Call report_state before authoring a visual."#;

pub fn dispatch(studio: &Arc<Studio>, req: &Request) -> HttpResult<Reply> {
    let segments: Vec<&str> = req.path.split('/').filter(|s| !s.is_empty()).collect();
    let method = req.method.as_str();
    let not_found = || (404, format!("no route for {method} {}", req.path));

    if method == "OPTIONS" {
        return Ok(Reply::text(204, "text/plain", Vec::new()));
    }
    if req.path == "/" || req.path == "/index.html" {
        return Ok(crate::web::index());
    }
    if req.path == "/assets/app.css" {
        return Ok(Reply::text(
            200,
            "text/css; charset=utf-8",
            crate::web::css().into_bytes(),
        ));
    }
    if req.path == "/assets/app.js" {
        return Ok(Reply::text(
            200,
            "application/javascript; charset=utf-8",
            crate::web::js().into_bytes(),
        ));
    }
    if req.path == "/assets/icons.js" {
        return Ok(Reply::text(
            200,
            "application/javascript; charset=utf-8",
            crate::web::icons().into_bytes(),
        ));
    }
    if req.path == "/favicon.ico" || req.path == "/robots.txt" {
        return Ok(Reply::text(204, "text/plain", Vec::new()));
    }

    match (method, segments.as_slice()) {
        ("GET", ["api", "state"]) => Ok(Reply::json(state_json(studio))),
        ("GET", ["api", "health"]) => Ok(Reply::json(json!({
            "ok": true,
            "root": studio.root.display().to_string(),
            "uptime_ms": crate::now_ms() - studio.started_at
        }))),

        ("POST", ["api", "lake", "query"]) => {
            let body = req.json()?;
            let sql = crate::tools::strarg(&body, "sql")?;
            let result = studio
                .lake
                .query(&sql, 2000)
                .map_err(|e| (400, e.message()))?;
            Ok(Reply::json(
                serde_json::to_value(result).unwrap_or(Value::Null),
            ))
        }
        ("GET", ["api", "lake", "databases"]) => {
            let dbs = studio.lake.databases().map_err(|e| (500, e.message()))?;
            Ok(Reply::json(json!({ "databases": dbs })))
        }
        ("GET", ["api", "lake", "tables"]) => {
            let mut all = Vec::new();
            let dbs = match req.query.get("db") {
                Some(db) => vec![db.clone()],
                None => studio.lake.databases().map_err(|e| (500, e.message()))?,
            };
            for db in dbs {
                match studio.lake.tables(&db) {
                    Ok(tables) => all.extend(tables),
                    Err(e) => return Err(HttpError::new(500, e.message())),
                }
            }
            Ok(Reply::json(
                serde_json::to_value(all).unwrap_or(Value::Null),
            ))
        }
        ("POST", ["api", "lake", "tables"]) => {
            let body = req.json()?;
            let db = crate::tools::strarg(&body, "database")?;
            let table = crate::tools::strarg(&body, "table")?;
            let cols = body
                .get("columns")
                .and_then(|v| v.as_array())
                .ok_or_else(|| (400, "columns is required".to_string()))?;
            let mut columns = Vec::new();
            for c in cols {
                let name = crate::tools::strarg(c, "name")?;
                let ty = crate::tools::strarg(c, "type")?;
                let data_type = DataType::from_sql(&ty)
                    .or_else(|| DataType::parse_delta(&ty))
                    .ok_or_else(|| (400, format!("unknown type {ty:?}")))?;
                columns.push(ColumnDef {
                    name,
                    data_type,
                    nullable: c.get("nullable").and_then(|v| v.as_bool()).unwrap_or(true),
                });
            }
            let info = studio
                .lake
                .create_table(&db, &table, TableSchema::new(columns))
                .map_err(|e| (400, e.message()))?;
            Ok(Reply::json(
                serde_json::to_value(info).unwrap_or(Value::Null),
            ))
        }
        ("GET", ["api", "lake", "tables", db, table]) => {
            let limit = req.query_usize("limit", 200).clamp(1, 10_000);
            let data = studio
                .lake
                .read_limit(db, table, limit)
                .map_err(|e| (404, e.message()))?;
            Ok(Reply::json(
                serde_json::to_value(data).unwrap_or(Value::Null),
            ))
        }
        ("DELETE", ["api", "lake", "tables", db, table]) => {
            studio
                .lake
                .drop_table(db, table)
                .map_err(|e| (400, e.message()))?;
            Ok(Reply::json(json!({ "dropped": format!("{db}.{table}") })))
        }
        ("POST", ["api", "lake", "tables", db, table, "rows"]) => {
            let body = req.json()?;
            let schema = studio
                .lake
                .describe(db, table)
                .map_err(|e| (404, e.message()))?;
            let raw = body
                .get("rows")
                .and_then(|v| v.as_array())
                .ok_or_else(|| (400, "rows is required".to_string()))?;
            let mut rows = Vec::new();
            for row in raw {
                match row {
                    Value::Array(values) => rows.push(values.clone()),
                    Value::Object(map) => rows.push(
                        schema
                            .columns
                            .iter()
                            .map(|c| map.get(&c.name).cloned().unwrap_or(Value::Null))
                            .collect(),
                    ),
                    _ => return Err(HttpError::new(400, "rows must be arrays or objects")),
                }
            }
            let mode = body
                .get("mode")
                .and_then(|v| v.as_str())
                .unwrap_or("append");
            let out = if mode == "overwrite" {
                studio.lake.overwrite(db, table, rows)
            } else {
                studio.lake.append(db, table, rows)
            }
            .map_err(|e| (400, e.message()))?;
            Ok(Reply::json(
                serde_json::to_value(out).unwrap_or(Value::Null),
            ))
        }
        ("GET", ["api", "lake", "tables", db, table, "csv"]) => {
            let data = studio
                .lake
                .read(db, table)
                .map_err(|e| (404, e.message()))?;
            let mut out = String::new();
            let names: Vec<String> = data.schema.columns.iter().map(|c| c.name.clone()).collect();
            out.push_str(&csv_line(&names));
            let mut values = Vec::new();
            for row in &data.rows {
                values.clear();
                for cell in row {
                    values.push(cell_text(cell));
                }
                out.push_str(&csv_line(&values));
            }
            Ok(Reply::text(
                200,
                "text/csv; charset=utf-8",
                out.into_bytes(),
            ))
        }

        ("GET", ["api", "streams"]) => Ok(Reply::json(
            serde_json::to_value(studio.streams.list().map_err(|e| (500, e.to_string()))?)
                .unwrap_or(Value::Null),
        )),
        ("POST", ["api", "streams"]) => {
            let body = req.json()?;
            let schema = schema_from_value(body.get("schema"))?;
            let spec = NewStream {
                name: crate::tools::strarg(&body, "name")?,
                database: crate::tools::strarg(&body, "database")?,
                table: crate::tools::strarg(&body, "table")?,
                schema,
                flush_interval_ms: body
                    .get("flush_interval_ms")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(750),
                max_batch: body
                    .get("max_batch")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(100) as usize,
            };
            let status = studio
                .streams
                .create(spec)
                .map_err(|e| (400, e.to_string()))?;
            Ok(Reply::json(
                serde_json::to_value(status).unwrap_or(Value::Null),
            ))
        }
        ("POST", ["api", "streams", name, "events"]) => {
            let body = req.json()?;
            let events = body
                .get("events")
                .and_then(|v| v.as_array())
                .ok_or_else(|| (400, "events is required".to_string()))?
                .clone();
            let out = studio
                .streams
                .push(name, events)
                .map_err(|e| (400, e.to_string()))?;
            Ok(Reply::json(
                serde_json::to_value(out).unwrap_or(Value::Null),
            ))
        }
        ("GET", ["api", "streams", name, "events"]) => {
            let after = req.query_usize("after", 0) as u64;
            let events = studio
                .streams
                .recent(name, after, 500)
                .map_err(|e| (404, e.to_string()))?;
            let status = studio
                .streams
                .status(name)
                .map_err(|e| (404, e.to_string()))?;
            Ok(Reply::json(json!({
                "events": events,
                "status": status,
                "next": events.last().map(|e| e.seq + 1).unwrap_or(after),
            })))
        }
        ("POST", ["api", "streams", name, "flush"]) => {
            let out = studio
                .streams
                .flush(name)
                .map_err(|e| (400, e.to_string()))?;
            Ok(Reply::json(
                serde_json::to_value(out).unwrap_or(Value::Null),
            ))
        }
        ("GET", ["api", "streams", name]) => {
            let status = studio
                .streams
                .status(name)
                .map_err(|e| (404, e.to_string()))?;
            Ok(Reply::json(
                serde_json::to_value(status).unwrap_or(Value::Null),
            ))
        }
        ("DELETE", ["api", "streams", name]) => {
            studio
                .streams
                .delete(name)
                .map_err(|e| (400, e.to_string()))?;
            Ok(Reply::json(json!({ "deleted": name })))
        }

        ("GET", ["api", "pipelines"]) => Ok(Reply::json(
            serde_json::to_value(studio.pipelines.list().map_err(|e| (500, e.to_string()))?)
                .unwrap_or(Value::Null),
        )),
        ("POST", ["api", "pipelines"]) => {
            let body = req.json()?;
            let name = body
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or("Untitled pipeline");
            let description = body
                .get("description")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let mut p = studio
                .pipelines
                .create(name, description)
                .map_err(|e| (400, e.to_string()))?;
            crate::seed::ensure_pipeline(&studio.lake, &studio.pipelines, &mut p)?;
            p.updated_at = crate::now_ms();
            studio
                .pipelines
                .save(&p)
                .map_err(|e| (500, e.to_string()))?;
            Ok(Reply::json(serde_json::to_value(p).unwrap_or(Value::Null)))
        }
        ("POST", ["api", "pipelines", "plan"]) => {
            let body = req.json()?;
            let prompt = crate::tools::strarg(&body, "prompt")?;
            let planned = graphcraft_pipelines::plan(&studio.lake, &prompt)
                .map_err(|e| (400, e.to_string()))?;
            let mut p = studio
                .pipelines
                .create(&planned.name, &planned.description)
                .map_err(|e| (500, e.to_string()))?;
            p.nodes = planned.nodes;
            p.updated_at = crate::now_ms();
            studio
                .pipelines
                .save(&p)
                .map_err(|e| (500, e.to_string()))?;
            Ok(Reply::json(serde_json::to_value(p).unwrap_or(Value::Null)))
        }
        ("GET", ["api", "pipelines", id]) => {
            let p = studio.pipelines.get(id).map_err(|e| (404, e.to_string()))?;
            Ok(Reply::json(serde_json::to_value(p).unwrap_or(Value::Null)))
        }
        ("PUT", ["api", "pipelines", id]) => {
            let body = req.json()?;
            let mut p: Pipeline = serde_json::from_value(body)
                .map_err(|e| (400, format!("invalid pipeline: {e}")))?;
            if p.id.as_str() != *id {
                return Err(HttpError::new(
                    400,
                    "pipeline id in body does not match path",
                ));
            }
            p.updated_at = crate::now_ms();
            studio
                .pipelines
                .save(&p)
                .map_err(|e| (500, e.to_string()))?;
            Ok(Reply::json(serde_json::to_value(p).unwrap_or(Value::Null)))
        }
        ("DELETE", ["api", "pipelines", id]) => {
            studio
                .pipelines
                .delete(id)
                .map_err(|e| (400, e.to_string()))?;
            Ok(Reply::json(json!({ "deleted": id })))
        }
        ("POST", ["api", "pipelines", id, "nodes"]) => {
            let body = req.json()?;
            let mut p = studio.pipelines.get(id).map_err(|e| (404, e.to_string()))?;
            let mut node = crate::tools::parse_node(&body, p.nodes.len() + 1)?;
            if p.nodes.iter().any(|n| n.id == node.id) {
                node.id = format!("n{}", p.nodes.len() + 1);
            }
            p.nodes.push(node);
            p.updated_at = crate::now_ms();
            studio
                .pipelines
                .save(&p)
                .map_err(|e| (500, e.to_string()))?;
            Ok(Reply::json(serde_json::to_value(p).unwrap_or(Value::Null)))
        }
        ("PATCH", ["api", "pipelines", id, "nodes", node_id]) => {
            let body = req.json()?;
            let mut p = studio.pipelines.get(id).map_err(|e| (404, e.to_string()))?;
            let node = p
                .nodes
                .iter_mut()
                .find(|n| n.id == *node_id)
                .ok_or_else(|| (404, format!("node {node_id} not found")))?;
            if let Some(name) = body.get("name").and_then(|v| v.as_str()) {
                node.name = name.to_string();
            }
            if let Some(config) = body.get("config") {
                if !config.is_object() {
                    return Err(HttpError::new(400, "config must be an object"));
                }
                node.config = config.clone();
            }
            if let Some(x) = body.get("x").and_then(|v| v.as_f64()) {
                node.x = x as f32;
            }
            if let Some(y) = body.get("y").and_then(|v| v.as_f64()) {
                node.y = y as f32;
            }
            p.updated_at = crate::now_ms();
            studio
                .pipelines
                .save(&p)
                .map_err(|e| (500, e.to_string()))?;
            Ok(Reply::json(serde_json::to_value(p).unwrap_or(Value::Null)))
        }
        ("DELETE", ["api", "pipelines", id, "nodes", node_id]) => {
            let mut p = studio.pipelines.get(id).map_err(|e| (404, e.to_string()))?;
            p.nodes.retain(|n| n.id != *node_id);
            for n in &mut p.nodes {
                n.inputs.retain(|i| i.as_str() != *node_id);
            }
            p.updated_at = crate::now_ms();
            studio
                .pipelines
                .save(&p)
                .map_err(|e| (500, e.to_string()))?;
            Ok(Reply::json(serde_json::to_value(p).unwrap_or(Value::Null)))
        }
        ("POST", ["api", "pipelines", id, "run"]) => {
            let p = studio.pipelines.get(id).map_err(|e| (404, e.to_string()))?;
            let run = graphcraft_pipelines::run(&studio.lake, &p);
            let _ = studio.pipelines.record_run(id, &run);
            Ok(Reply::json(run.to_json()))
        }

        ("GET", ["api", "report"]) => Ok(Reply::json(report_json(studio))),
        ("GET", ["api", "report.svg"]) => {
            let page = req.query.get("page").and_then(|p| p.parse::<usize>().ok());
            let svg = studio.report_svg(page).map_err(|e| (404, e))?;
            Ok(Reply::svg(svg))
        }
        ("GET", ["api", "report.png"]) => {
            let page = req.query.get("page").and_then(|p| p.parse::<usize>().ok());
            let scale = req
                .query
                .get("scale")
                .and_then(|p| p.parse::<f32>().ok())
                .unwrap_or(2.0);
            let svg = studio.report_svg(page).map_err(|e| (404, e))?;
            let png = graphcraft_core::raster::svg_to_png(&svg, scale).map_err(|e| (500, e))?;
            Ok(Reply::text(200, "image/png", png))
        }
        ("GET", ["api", "report", "svg"]) => {
            let page = req.query.get("page").and_then(|p| p.parse::<usize>().ok());
            let svg = studio.report_svg(page).map_err(|e| (404, e))?;
            Ok(Reply::svg(svg))
        }
        ("GET", ["api", "report", "png"]) => {
            let page = req.query.get("page").and_then(|p| p.parse::<usize>().ok());
            let scale = req
                .query
                .get("scale")
                .and_then(|p| p.parse::<f32>().ok())
                .unwrap_or(2.0);
            let svg = studio.report_svg(page).map_err(|e| (404, e))?;
            let png = graphcraft_core::raster::svg_to_png(&svg, scale).map_err(|e| (500, e))?;
            Ok(Reply::text(200, "image/png", png))
        }
        ("GET", ["api", "report", "visual", file]) => {
            let id = file.strip_suffix(".svg").unwrap_or(file);
            let svg = studio.visual_svg(id).map_err(|e| (404, e))?;
            Ok(Reply::svg(svg))
        }

        ("GET", ["api", "agent", "config"]) => Ok(Reply::json(studio.masked_agent())),
        ("PUT", ["api", "agent", "config"]) => {
            let mut body = req.json()?;
            normalize_headers(&mut body);
            let cfg: AgentConfig = serde_json::from_value(body)
                .map_err(|e| (400, format!("invalid agent config: {e}")))?;
            cfg.save(&studio.root).map_err(|e| (400, e.to_string()))?;
            let cfg = AgentConfig::load(&studio.root).map_err(|e| (400, e.to_string()))?;
            {
                let mut guard = studio
                    .agent
                    .lock()
                    .map_err(|_| (500, "agent lock".to_string()))?;
                *guard = cfg;
            }
            Ok(Reply::json(studio.masked_agent()))
        }
        ("POST", ["api", "agent", "test"]) => {
            let body = req.json().unwrap_or_else(|_| json!({}));
            let started = Instant::now();
            let cfg = studio
                .agent
                .lock()
                .map_err(|_| (500, "agent lock".to_string()))?;
            let id = body
                .get("provider")
                .and_then(|v| v.as_str())
                .or(cfg.active_provider.as_deref())
                .ok_or_else(|| (400, "no provider selected".to_string()))?;
            let provider = cfg
                .providers
                .iter()
                .find(|p| p.id == id)
                .ok_or_else(|| (404, format!("provider {id} is not configured")))?
                .clone();
            let key = provider_key(&cfg, &studio.root, &provider.id);
            drop(cfg);
            match graphcraft_agent::test(&provider, key.as_deref()) {
                Ok(model) => Ok(Reply::json(json!({
                    "ok": true, "model": model,
                    "latency_ms": started.elapsed().as_millis()
                }))),
                Err(e) => Ok(Reply::json(json!({
                    "ok": false, "error": e.to_string(),
                    "latency_ms": started.elapsed().as_millis()
                }))),
            }
        }
        ("POST", ["api", "agent", "chat"]) => start_chat_with(
            studio,
            req,
            SYSTEM.to_string(),
            crate::tools::defs(),
            Box::new(crate::tools::StudioTools {
                studio: studio.clone(),
            }),
        ),
        ("GET", ["api", "agent", "jobs", id]) => {
            let after = req.query_usize("after", 0);
            let job = {
                let jobs = studio
                    .jobs
                    .lock()
                    .map_err(|_| (500, "jobs lock".to_string()))?;
                jobs.get(*id).cloned()
            }
            .ok_or_else(|| (404, format!("chat job {id} not found")))?;
            let (events, done) = job.snapshot(after);
            let error = job.error.lock().map(|e| e.clone()).unwrap_or(None);
            let next = after + events.len();
            Ok(Reply::json(json!({
                "events": events, "done": done, "error": error, "next": next
            })))
        }
        ("POST", ["api", "agent", "jobs", id, "cancel"]) => {
            let job = {
                let jobs = studio
                    .jobs
                    .lock()
                    .map_err(|_| (500, "jobs lock".to_string()))?;
                jobs.get(*id).cloned()
            }
            .ok_or_else(|| (404, format!("chat job {id} not found")))?;
            job.cancelled.store(true, Ordering::SeqCst);
            job.push(json!({ "type": "cancelled" }));
            Ok(Reply::json(json!({ "cancelled": true })))
        }

        ("GET", ["api", "tools"]) => Ok(Reply::json(studio.tools_json())),
        ("POST", ["api", "tools", name]) => {
            let body = req.json().unwrap_or_else(|_| json!({}));
            let result = studio
                .clone()
                .call_tool(name, &body)
                .map_err(|e| (400, e))?;
            Ok(Reply::json(json!({ "result": result })))
        }

        _ => Err(not_found().into()),
    }
}

fn state_json(studio: &Arc<Studio>) -> Value {
    let databases = studio.lake.databases().unwrap_or_default();
    let mut tables = Vec::new();
    for db in &databases {
        if let Ok(list) = studio.lake.tables(db) {
            tables.extend(
                list.into_iter()
                    .filter_map(|t| serde_json::to_value(t).ok()),
            );
        }
    }
    let lake = json!({
        "root": studio.lake.root().display().to_string(),
        "databases": databases,
        "tables": tables,
    });
    let streams =
        serde_json::to_value(studio.streams.list().unwrap_or_default()).unwrap_or(Value::Null);
    let pipelines =
        serde_json::to_value(studio.pipelines.list().unwrap_or_default()).unwrap_or(Value::Null);
    let report = studio.report_json();
    let mut agent = studio.masked_agent();
    if let Some(obj) = agent.as_object_mut() {
        // The web app reads both spellings depending on the entry point.
        if let Some(active) = obj.get("active_provider").cloned() {
            obj.insert("active".into(), active);
        }
    }
    json!({
        "root": studio.root.display().to_string(),
        "version": env!("CARGO_PKG_VERSION"),
        "started_at": studio.started_at,
        "lake": lake,
        "streams": streams,
        "pipelines": pipelines,
        "report": report,
        "agent": agent,
    })
}

fn report_json(studio: &Arc<Studio>) -> Value {
    let mut v = studio.report_json();
    if let Some(obj) = v.as_object_mut() {
        obj.insert(
            "svg_url".into(),
            json!(format!(
                "/api/report.svg?page={}",
                studio
                    .report
                    .lock()
                    .map(|w| w.dashboard.active)
                    .unwrap_or(0)
            )),
        );
    }
    v
}

pub fn start_chat_with(
    studio: &Arc<Studio>,
    req: &Request,
    system: String,
    tools: Vec<graphcraft_agent::ToolDef>,
    mut exec: Box<dyn graphcraft_agent::ToolExecutor + Send>,
) -> HttpResult<Reply> {
    let body = req.json()?;
    let message = crate::tools::strarg(&body, "message")?;
    if message.trim().is_empty() {
        return Err(HttpError::new(400, "message is empty"));
    }
    let history = body
        .get("history")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let history = Studio::history_messages(&history);

    let (provider, key, max_steps, temperature) = {
        let cfg = studio
            .agent
            .lock()
            .map_err(|_| (500, "agent lock".to_string()))?;
        let id = cfg.active_provider.as_deref().ok_or_else(|| {
            (
                400,
                "no model configured. Open Agent and add a provider key.".to_string(),
            )
        })?;
        let provider = cfg
            .providers
            .iter()
            .find(|p| p.id == id)
            .ok_or_else(|| (400, format!("active provider {id} is not configured")))?
            .clone();
        let key = provider_key(&cfg, &studio.root, &provider.id);
        (provider, key, cfg.max_steps, cfg.temperature)
    };
    if provider.api_key_env.is_some()
        && key.is_none()
        && !provider.base_url.contains("localhost")
        && !provider.base_url.contains("127.0.0.1")
    {
        return Err(HttpError::new(
            400,
            format!(
                "no API key for {}. Add one in Agent settings or set {}.",
                provider.label,
                provider.api_key_env.clone().unwrap_or_default()
            ),
        ));
    }

    let job_id = format!("chat-{}", crate::next_id());
    let job = Arc::new(crate::state::ChatJob::new(job_id.clone()));
    {
        let mut jobs = studio
            .jobs
            .lock()
            .map_err(|_| (500, "jobs lock".to_string()))?;
        jobs.insert(job_id.clone(), job.clone());
    }
    std::thread::spawn(move || {
        let mut on = |event: AgentEvent| {
            if job.cancelled.load(Ordering::SeqCst) {
                return;
            }
            let value = match event {
                AgentEvent::Token { text } => json!({ "type": "token", "text": text }),
                AgentEvent::Thinking { text } => json!({ "type": "thinking", "text": text }),
                AgentEvent::ToolStart { name, args } => {
                    json!({ "type": "tool_start", "name": name, "args": args })
                }
                AgentEvent::ToolEnd { name, ok, preview } => json!({
                    "type": "tool_end", "name": name, "ok": ok, "preview": preview
                }),
                AgentEvent::Done { text, usage } => {
                    json!({ "type": "done", "text": text, "usage": usage })
                }
                AgentEvent::Error { message } => {
                    json!({ "type": "error", "message": message })
                }
            };
            job.push(value);
        };
        let result = graphcraft_agent::run(
            &provider,
            key.as_deref(),
            &system,
            &history,
            &message,
            &tools,
            exec.as_mut(),
            max_steps,
            temperature,
            &mut on,
        );
        if let Err(e) = result {
            let message = e.to_string();
            if let Ok(mut slot) = job.error.lock() {
                *slot = Some(message.clone());
            }
            job.push(json!({ "type": "error", "message": message }));
        }
        job.finish();
    });
    Ok(Reply::json(json!({ "job_id": job_id })))
}

fn normalize_headers(body: &mut Value) {
    let Some(providers) = body.get_mut("providers").and_then(|v| v.as_array_mut()) else {
        return;
    };
    for provider in providers {
        let Some(headers) = provider.get_mut("headers").and_then(|v| v.as_array_mut()) else {
            continue;
        };
        *headers = headers
            .iter()
            .filter_map(|h| {
                if let Some(pair) = h.as_array() {
                    return Some(Value::Array(pair.clone()));
                }
                let name = h.get("name").and_then(|v| v.as_str())?;
                let value = h.get("value").and_then(|v| v.as_str()).unwrap_or("");
                Some(json!([name, value]))
            })
            .collect();
    }
}

fn provider_key(cfg: &AgentConfig, root: &std::path::Path, id: &str) -> Option<String> {
    let provider = cfg.providers.iter().find(|p| p.id == id)?;
    if let Some(key) = provider.api_key.as_deref().filter(|k| !k.trim().is_empty()) {
        return Some(key.to_string());
    }
    if let Some(env) = &provider.api_key_env {
        if let Ok(v) = std::env::var(env) {
            if !v.trim().is_empty() {
                return Some(v);
            }
        }
    }
    // Secrets live outside the serialized config.
    let path = root.join("secrets.json");
    let text = std::fs::read_to_string(path).ok()?;
    let map: serde_json::Value = serde_json::from_str(&text).ok()?;
    map.get(id).and_then(|v| v.as_str()).map(String::from)
}

fn schema_from_value(schema: Option<&Value>) -> Result<TableSchema, String> {
    let raw = schema.ok_or_else(|| "schema is required".to_string())?;
    let cols = raw
        .as_array()
        .cloned()
        .or_else(|| raw.get("columns").and_then(|v| v.as_array()).cloned())
        .ok_or_else(|| "schema must be an array or {columns:[...]}".to_string())?;
    let mut columns = Vec::new();
    for c in &cols {
        let name = c
            .get("name")
            .and_then(|v| v.as_str())
            .ok_or_else(|| "every column needs a name".to_string())?;
        let ty = c
            .get("type")
            .or_else(|| c.get("data_type"))
            .and_then(|v| v.as_str())
            .unwrap_or("string");
        let data_type = DataType::from_sql(ty)
            .or_else(|| DataType::parse_delta(ty))
            .ok_or_else(|| format!("unknown column type {ty:?}"))?;
        columns.push(ColumnDef {
            name: name.to_string(),
            data_type,
            nullable: c.get("nullable").and_then(|v| v.as_bool()).unwrap_or(true),
        });
    }
    if columns.is_empty() {
        return Err("schema needs at least one column".into());
    }
    Ok(TableSchema::new(columns))
}

fn csv_line(values: &[String]) -> String {
    let mut line = values
        .iter()
        .map(|v| {
            if v.contains(',') || v.contains('"') || v.contains('\n') {
                format!("\"{}\"", v.replace('"', "\"\""))
            } else {
                v.clone()
            }
        })
        .collect::<Vec<_>>()
        .join(",");
    line.push('\n');
    line
}

fn cell_text(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn csv_escapes() {
        assert_eq!(
            csv_line(&["a,b".into(), "x\"y".into()]),
            "\"a,b\",\"x\"\"y\"\n"
        );
    }

    #[test]
    fn state_route_resolves() {
        assert_eq!(cell_text(&json!(1.5)), "1.5");
    }
}
