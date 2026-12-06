//! The agent tool registry. Every tool here is also addressable from the web
//! UI over `POST /api/tools/{name}`, so a human and an agent exercise one
//! implementation.

use crate::state::Studio;
use graphcraft_agent::{ToolDef, ToolExecutor};
use graphcraft_lake::{ColumnDef, DataType, TableSchema};
use graphcraft_pipelines::{Node, NodeKind, Pipeline};
use graphcraft_streams::NewStream;
use serde_json::{Value, json};
use std::sync::Arc;

pub fn defs() -> Vec<ToolDef> {
    let schema = |props: Value, required: &[&str]| json!({ "type": "object", "properties": props, "required": required });
    let str_prop = || json!({ "type": "string" });
    vec![
        ToolDef {
            name: "lake_tables".into(),
            description: "List every database and Delta table with its schema, version and row count. Call this before writing SQL.".into(),
            parameters: schema(json!({}), &[]),
        },
        ToolDef {
            name: "lake_query".into(),
            description: "Run a read-only SQL query over the local Delta warehouse. Supports SELECT, WHERE, GROUP BY, HAVING, ORDER BY, LIMIT and aggregates. Use fully qualified db.table.".into(),
            parameters: schema(json!({ "sql": str_prop() }), &["sql"]),
        },
        ToolDef {
            name: "lake_create_table".into(),
            description: "Create a Delta table. Types: string, long, double, boolean, date, timestamp.".into(),
            parameters: schema(json!({
                "database": str_prop(),
                "table": str_prop(),
                "columns": { "type": "array", "items": { "type": "object", "properties": {
                    "name": str_prop(), "type": str_prop(), "nullable": { "type": "boolean" }
                }, "required": ["name", "type"] } }
            }), &["database", "table", "columns"]),
        },
        ToolDef {
            name: "lake_append".into(),
            description: "Append rows to an existing Delta table. Rows are arrays in table column order, or objects keyed by column.".into(),
            parameters: schema(json!({
                "database": str_prop(), "table": str_prop(),
                "rows": { "type": "array", "items": {} }
            }), &["database", "table", "rows"]),
        },
        ToolDef {
            name: "pipeline_list".into(),
            description: "List data pipelines with node count and last run status.".into(),
            parameters: schema(json!({}), &[]),
        },
        ToolDef {
            name: "pipeline_get".into(),
            description: "Read one pipeline and every node's id, kind, inputs, config and last-run stats. Use before editing a node.".into(),
            parameters: schema(json!({ "pipeline_id": str_prop() }), &["pipeline_id"]),
        },
        ToolDef {
            name: "pipeline_create".into(),
            description: "Create a pipeline from explicit nodes. Each node: {kind,name,inputs,config,x,y}. Kind is source|filter|select|derive|aggregate|join|dedupe|sort|limit|sink. Prefer this over inventing SQL.".into(),
            parameters: schema(json!({
                "name": str_prop(), "description": str_prop(),
                "nodes": { "type": "array", "items": { "type": "object" } }
            }), &["name", "nodes"]),
        },
        ToolDef {
            name: "pipeline_update_node".into(),
            description: "Edit exactly one node of a pipeline, leaving every other node untouched. Returns the updated pipeline.".into(),
            parameters: schema(json!({
                "pipeline_id": str_prop(), "node_id": str_prop(),
                "name": { "type": "string" }, "config": { "type": "object" }
            }), &["pipeline_id", "node_id"]),
        },
        ToolDef {
            name: "pipeline_add_node".into(),
            description: "Add a node to an existing pipeline and connect it with inputs.".into(),
            parameters: schema(json!({
                "pipeline_id": str_prop(), "node": { "type": "object" }
            }), &["pipeline_id", "node"]),
        },
        ToolDef {
            name: "pipeline_remove_node".into(),
            description: "Remove one node and drop it from downstream inputs.".into(),
            parameters: schema(json!({ "pipeline_id": str_prop(), "node_id": str_prop() }), &["pipeline_id", "node_id"]),
        },
        ToolDef {
            name: "pipeline_run".into(),
            description: "Execute a pipeline. Returns per-node rows in/out, duration, errors and preview rows.".into(),
            parameters: schema(json!({ "pipeline_id": str_prop() }), &["pipeline_id"]),
        },
        ToolDef {
            name: "stream_list".into(),
            description: "List event streams with pending and committed event counts.".into(),
            parameters: schema(json!({}), &[]),
        },
        ToolDef {
            name: "stream_create".into(),
            description: "Create a durable event stream that micro-batches into a Delta table. Schema is an array of {name,type}.".into(),
            parameters: schema(json!({
                "name": str_prop(), "database": str_prop(), "table": str_prop(),
                "schema": { "type": "array", "items": { "type": "object" } },
                "flush_interval_ms": { "type": "number" }, "max_batch": { "type": "number" }
            }), &["name", "database", "table", "schema"]),
        },
        ToolDef {
            name: "stream_push".into(),
            description: "Push one or more JSON events into a stream. Events are acknowledged only after the WAL write.".into(),
            parameters: schema(json!({
                "name": str_prop(), "events": { "type": "array", "items": { "type": "object" } }
            }), &["name", "events"]),
        },
        ToolDef {
            name: "stream_status".into(),
            description: "Read stream counters, target table version and last error.".into(),
            parameters: schema(json!({ "name": str_prop() }), &["name"]),
        },
        ToolDef {
            name: "report_state".into(),
            description: "Read the Power BI-style report: pages, visuals, wells and recent actions.".into(),
            parameters: schema(json!({}), &[]),
        },
        ToolDef {
            name: "report_create_visual".into(),
            description: "Create a visual on the active report page. fields maps wells (category, series, values, tooltip) to Table.Column or measure names, e.g. {\"category\":[\"territory.region\"],\"values\":[\"Sum(sales.total_sales)\"]}.".into(),
            parameters: schema(json!({
                "kind": str_prop(), "title": { "type": "string" }, "fields": { "type": "object" },
                "objects": { "type": "object" }
            }), &["kind", "fields"]),
        },
        ToolDef {
            name: "report_set_format".into(),
            description: "Patch Power BI format objects on a visual, e.g. {\"title\":{\"text\":\"Revenue\"},\"labels\":{\"show\":true}}.".into(),
            parameters: schema(json!({ "visual_id": str_prop(), "objects": { "type": "object" } }), &["visual_id", "objects"]),
        },
        ToolDef {
            name: "report_render".into(),
            description: "Render the report page to SVG (and PNG) and return local URLs. Use this to check layout before replying.".into(),
            parameters: schema(json!({ "page": { "type": "number" } }), &[]),
        },
    ]
}

pub fn names() -> Vec<String> {
    defs().into_iter().map(|d| d.name).collect()
}

pub struct StudioTools {
    pub studio: Arc<Studio>,
}

impl ToolExecutor for StudioTools {
    fn execute(&mut self, name: &str, args: &Value) -> Result<Value, String> {
        self.studio.clone().call_tool(name, args)
    }
}

impl Studio {
    pub fn call_tool(self: Arc<Self>, name: &str, args: &Value) -> Result<Value, String> {
        match name {
            "lake_tables" => self.tool_lake_tables(),
            "lake_query" => self.tool_lake_query(args),
            "lake_create_table" => self.tool_create_table(args),
            "lake_append" => self.tool_append(args),
            "pipeline_list" => self.tool_pipeline_list(),
            "pipeline_get" => self.tool_pipeline_get(args),
            "pipeline_create" => self.tool_pipeline_create(args),
            "pipeline_update_node" => self.tool_pipeline_update_node(args),
            "pipeline_add_node" => self.tool_pipeline_add_node(args),
            "pipeline_remove_node" => self.tool_pipeline_remove_node(args),
            "pipeline_run" => self.tool_pipeline_run(args),
            "stream_list" => self.tool_stream_list(),
            "stream_create" => self.tool_stream_create(args),
            "stream_push" => self.tool_stream_push(args),
            "stream_status" => self.tool_stream_status(args),
            "report_state" => Ok(self.report_json()),
            "report_create_visual" => self.tool_report_create(args),
            "report_set_format" => self.tool_report_format(args),
            "report_render" => self.tool_report_render(args),
            other => Err(format!(
                "unknown tool {other:?}; available: {}",
                names().join(", ")
            )),
        }
    }

    pub fn tool_lake_tables(&self) -> Result<Value, String> {
        let mut dbs = Vec::new();
        for db in self.lake.databases().map_err(|e| e.message())? {
            let tables = self
                .lake
                .tables(&db)
                .map_err(|e| e.message())?
                .into_iter()
                .map(|t| {
                    json!({
                        "name": t.name, "version": t.version, "row_count": t.row_count,
                        "size_bytes": t.size_bytes, "updated_at": t.updated_at,
                        "columns": t.schema.columns.iter().map(|c| json!({
                            "name": c.name, "type": c.data_type.label(), "nullable": c.nullable
                        })).collect::<Vec<_>>()
                    })
                })
                .collect::<Vec<_>>();
            dbs.push(json!({ "database": db, "tables": tables }));
        }
        Ok(json!({ "databases": dbs, "root": self.root.display().to_string() }))
    }

    fn tool_lake_query(&self, args: &Value) -> Result<Value, String> {
        let sql = args
            .get("sql")
            .and_then(|v| v.as_str())
            .ok_or("lake_query requires `sql`")?;
        let mut result = self.lake.query(sql, 200).map_err(|e| e.message())?;
        let over = result.row_count > result.rows.len();
        result.truncated = result.truncated || over;
        serde_json::to_value(result).map_err(|e| e.to_string())
    }

    fn tool_create_table(&self, args: &Value) -> Result<Value, String> {
        let db = strarg(args, "database")?;
        let table = strarg(args, "table")?;
        let cols = args
            .get("columns")
            .and_then(|v| v.as_array())
            .ok_or("lake_create_table requires `columns`")?;
        let mut columns = Vec::new();
        for c in cols {
            let name = strarg(c, "name")?;
            let ty = strarg(c, "type")?;
            let data_type = DataType::from_sql(&ty)
                .or_else(|| DataType::parse_delta(&ty))
                .ok_or_else(|| format!("unknown column type {ty:?}"))?;
            columns.push(ColumnDef {
                name,
                data_type,
                nullable: c.get("nullable").and_then(|v| v.as_bool()).unwrap_or(true),
            });
        }
        let info = self
            .lake
            .create_table(&db, &table, TableSchema::new(columns))
            .map_err(|e| e.message())?;
        serde_json::to_value(info).map_err(|e| e.to_string())
    }

    fn tool_append(&self, args: &Value) -> Result<Value, String> {
        let db = strarg(args, "database")?;
        let table = strarg(args, "table")?;
        let rows = args
            .get("rows")
            .and_then(|v| v.as_array())
            .ok_or("lake_append requires `rows`")?;
        let schema = self.lake.describe(&db, &table).map_err(|e| e.message())?;
        let mut normalized = Vec::new();
        for row in rows {
            match row {
                Value::Array(values) => normalized.push(values.clone()),
                Value::Object(map) => {
                    let values = schema
                        .columns
                        .iter()
                        .map(|c| map.get(&c.name).cloned().unwrap_or(Value::Null))
                        .collect();
                    normalized.push(values);
                }
                _ => return Err("each row must be an array or object".into()),
            }
        }
        let out = self
            .lake
            .append(&db, &table, normalized)
            .map_err(|e| e.message())?;
        serde_json::to_value(out).map_err(|e| e.to_string())
    }

    fn tool_pipeline_list(&self) -> Result<Value, String> {
        serde_json::to_value(self.pipelines.list().map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())
    }

    fn tool_pipeline_get(&self, args: &Value) -> Result<Value, String> {
        let id = strarg(args, "pipeline_id")?;
        serde_json::to_value(self.pipelines.get(&id).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())
    }

    fn tool_pipeline_create(&self, args: &Value) -> Result<Value, String> {
        let name = strarg(args, "name")?;
        let description = args
            .get("description")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let mut p = self
            .pipelines
            .create(&name, &description)
            .map_err(|e| e.to_string())?;
        if let Some(nodes) = args.get("nodes").and_then(|v| v.as_array()) {
            for n in nodes {
                p.nodes.push(parse_node(n, p.nodes.len() + 1)?);
            }
        }
        crate::seed::ensure_pipeline(&self.lake, &self.pipelines, &mut p)?;
        p.updated_at = crate::now_ms();
        self.pipelines.save(&p).map_err(|e| e.to_string())?;
        serde_json::to_value(p).map_err(|e| e.to_string())
    }

    fn tool_pipeline_update_node(&self, args: &Value) -> Result<Value, String> {
        let id = strarg(args, "pipeline_id")?;
        let node_id = strarg(args, "node_id")?;
        let mut p = self.pipelines.get(&id).map_err(|e| e.to_string())?;
        let node = p
            .nodes
            .iter_mut()
            .find(|n| n.id == node_id)
            .ok_or_else(|| format!("pipeline {id} has no node {node_id}"))?;
        if let Some(name) = args.get("name").and_then(|v| v.as_str()) {
            node.name = name.to_string();
        }
        if let Some(cfg) = args.get("config") {
            if !cfg.is_object() {
                return Err("config must be an object".into());
            }
            node.config = cfg.clone();
        }
        p.updated_at = crate::now_ms();
        self.pipelines.save(&p).map_err(|e| e.to_string())?;
        serde_json::to_value(p).map_err(|e| e.to_string())
    }

    fn tool_pipeline_add_node(&self, args: &Value) -> Result<Value, String> {
        let id = strarg(args, "pipeline_id")?;
        let mut p = self.pipelines.get(&id).map_err(|e| e.to_string())?;
        let raw = args
            .get("node")
            .ok_or("pipeline_add_node requires `node`")?;
        let mut node = parse_node(raw, p.nodes.len() + 1)?;
        if p.nodes.iter().any(|n| n.id == node.id) {
            node.id = next_node_id(&p);
        }
        p.nodes.push(node);
        p.updated_at = crate::now_ms();
        self.pipelines.save(&p).map_err(|e| e.to_string())?;
        serde_json::to_value(p).map_err(|e| e.to_string())
    }

    fn tool_pipeline_remove_node(&self, args: &Value) -> Result<Value, String> {
        let id = strarg(args, "pipeline_id")?;
        let node_id = strarg(args, "node_id")?;
        let mut p = self.pipelines.get(&id).map_err(|e| e.to_string())?;
        let before = p.nodes.len();
        p.nodes.retain(|n| n.id != node_id);
        if p.nodes.len() == before {
            return Err(format!("pipeline {id} has no node {node_id}"));
        }
        for n in &mut p.nodes {
            n.inputs.retain(|i| i != &node_id);
        }
        p.updated_at = crate::now_ms();
        self.pipelines.save(&p).map_err(|e| e.to_string())?;
        serde_json::to_value(p).map_err(|e| e.to_string())
    }

    fn tool_pipeline_run(&self, args: &Value) -> Result<Value, String> {
        let id = strarg(args, "pipeline_id")?;
        let p = self.pipelines.get(&id).map_err(|e| e.to_string())?;
        let run = graphcraft_pipelines::run(&self.lake, &p);
        let _ = self.pipelines.record_run(&id, &run);
        Ok(run.to_json())
    }

    fn tool_stream_list(&self) -> Result<Value, String> {
        serde_json::to_value(self.streams.list().map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())
    }

    fn tool_stream_create(&self, args: &Value) -> Result<Value, String> {
        let name = strarg(args, "name")?;
        let database = strarg(args, "database")?;
        let table = strarg(args, "table")?;
        let raw_schema = args
            .get("schema")
            .ok_or("stream_create requires `schema`")?;
        let cols = raw_schema
            .as_array()
            .cloned()
            .or_else(|| {
                raw_schema
                    .get("columns")
                    .and_then(|v| v.as_array())
                    .cloned()
            })
            .ok_or("schema must be an array or {columns:[...]}")?;
        let mut columns = Vec::new();
        for c in &cols {
            let ty = c
                .get("type")
                .or_else(|| c.get("data_type"))
                .and_then(|v| v.as_str())
                .unwrap_or("string");
            let data_type = DataType::from_sql(ty)
                .or_else(|| DataType::parse_delta(ty))
                .ok_or_else(|| format!("unknown stream column type {ty:?}"))?;
            columns.push(ColumnDef {
                name: strarg(c, "name")?,
                data_type,
                nullable: true,
            });
        }
        let out = self
            .streams
            .create(NewStream {
                name,
                database,
                table,
                schema: TableSchema::new(columns),
                flush_interval_ms: args
                    .get("flush_interval_ms")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(750),
                max_batch: args
                    .get("max_batch")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(100) as usize,
            })
            .map_err(|e| e.to_string())?;
        serde_json::to_value(out).map_err(|e| e.to_string())
    }

    fn tool_stream_push(&self, args: &Value) -> Result<Value, String> {
        let name = strarg(args, "name")?;
        let events = args
            .get("events")
            .and_then(|v| v.as_array())
            .ok_or("stream_push requires `events`")?
            .clone();
        let out = self
            .streams
            .push(&name, events)
            .map_err(|e| e.to_string())?;
        serde_json::to_value(out).map_err(|e| e.to_string())
    }

    fn tool_stream_status(&self, args: &Value) -> Result<Value, String> {
        let name = strarg(args, "name")?;
        serde_json::to_value(self.streams.status(&name).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())
    }

    fn tool_report_create(&self, args: &Value) -> Result<Value, String> {
        let visual = {
            let mut ws = self
                .report
                .lock()
                .map_err(|_| "report lock poisoned".to_string())?;
            let out =
                graphcraft_core::tools::call(&mut ws, "graphcraft_create_visual", args, "agent")
                    .map_err(|e| e)?;
            out.structured
                .unwrap_or_else(|| json!({ "ok": true, "text": out.text }))
        };
        self.save_report()?;
        Ok(visual)
    }

    fn tool_report_format(&self, args: &Value) -> Result<Value, String> {
        let visual = {
            let mut ws = self
                .report
                .lock()
                .map_err(|_| "report lock poisoned".to_string())?;
            let out = graphcraft_core::tools::call(&mut ws, "graphcraft_set_format", args, "agent")
                .map_err(|e| e)?;
            out.structured
                .unwrap_or_else(|| json!({ "ok": true, "text": out.text }))
        };
        self.save_report()?;
        Ok(visual)
    }

    fn tool_report_render(&self, args: &Value) -> Result<Value, String> {
        let page = args.get("page").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
        // Validate the page before handing back URLs.
        self.report_svg(Some(page))?;
        Ok(json!({
            "page": page,
            "svg_url": format!("/api/report.svg?page={page}"),
            "png_url": format!("/api/report.png?page={page}"),
        }))
    }
}

pub fn strarg(v: &Value, key: &str) -> Result<String, String> {
    v.get(key)
        .and_then(|x| x.as_str())
        .map(|s| s.to_string())
        .ok_or_else(|| format!("missing string argument `{key}`"))
}

fn next_node_id(p: &Pipeline) -> String {
    let max = p
        .nodes
        .iter()
        .filter_map(|n| n.id.trim_start_matches('n').parse::<u32>().ok())
        .max()
        .unwrap_or(0);
    format!("n{}", max + 1)
}

pub fn parse_node(v: &Value, index: usize) -> Result<Node, String> {
    let kind_slug = strarg(v, "kind")?;
    let kind =
        NodeKind::parse(&kind_slug).ok_or_else(|| format!("unknown node kind {kind_slug:?}"))?;
    let id = v
        .get("id")
        .and_then(|x| x.as_str())
        .filter(|s| !s.trim().is_empty())
        .map(|s| s.to_string())
        .unwrap_or_else(|| format!("n{index}"));
    let inputs = v
        .get("inputs")
        .and_then(|x| x.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default();
    Ok(Node {
        id,
        name: v
            .get("name")
            .and_then(|x| x.as_str())
            .map(|s| s.to_string())
            .unwrap_or_else(|| kind.slug().to_string()),
        kind,
        inputs,
        config: v.get("config").cloned().unwrap_or_else(|| json!({})),
        x: v.get("x")
            .and_then(|x| x.as_f64())
            .unwrap_or(60.0 + index as f64 * 240.0) as f32,
        y: v.get("y").and_then(|x| x.as_f64()).unwrap_or(120.0) as f32,
    })
}
