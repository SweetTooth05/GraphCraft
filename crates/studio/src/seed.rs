//! First-run seeding: turn the Power BI demo model into a Delta warehouse,
//! add a working pipeline, an event stream and the Contoso report.

use chrono::{DateTime, Utc};
use graphcraft_agent::AgentConfig;
use graphcraft_core::value::{DataType as CoreType, Value as CoreValue};
use graphcraft_core::workspace::Workspace;
use graphcraft_lake::{ColumnDef, DataType, Lake, TableSchema};
use graphcraft_pipelines::{Node, NodeKind, Pipeline, PipelineStore};
use graphcraft_streams::{NewStream, StreamRuntime};
use serde_json::json;
use std::path::Path;

pub fn snake(name: &str) -> String {
    let mut out = String::new();
    let mut prev_lower = false;
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() {
            if ch.is_ascii_uppercase() && prev_lower {
                out.push('_');
            }
            out.push(ch.to_ascii_lowercase());
            prev_lower = ch.is_ascii_lowercase() || ch.is_ascii_digit();
        } else if !out.ends_with('_') {
            out.push('_');
            prev_lower = false;
        }
    }
    out.trim_matches('_').to_string()
}

fn lake_type(t: &CoreType) -> DataType {
    match t {
        CoreType::Text => DataType::String,
        CoreType::Integer => DataType::Int64,
        CoreType::Decimal => DataType::Float64,
        CoreType::Boolean => DataType::Boolean,
        CoreType::Date => DataType::Date,
        CoreType::DateTime => DataType::Timestamp,
    }
}

fn json_cell(v: &CoreValue) -> serde_json::Value {
    match v {
        CoreValue::Null => serde_json::Value::Null,
        CoreValue::Text(s) => json!(s),
        CoreValue::Number(n) => json!(n),
        CoreValue::Bool(b) => json!(b),
        CoreValue::Date(ms) => json!(date_string(*ms)),
    }
}

fn date_string(ms: i64) -> String {
    DateTime::<Utc>::from_timestamp_millis(ms)
        .map(|d| d.format("%Y-%m-%d").to_string())
        .unwrap_or_else(|| "1970-01-01".into())
}

pub fn seed_lake(lake: &Lake) -> Result<(), String> {
    if lake.table_exists("sales", "sales") {
        return Ok(());
    }
    lake.create_database("sales").map_err(|e| e.message())?;
    let demo = Workspace::demo();
    let ds = demo.ds();
    for table in &ds.tables {
        let name = snake(&table.name);
        let columns: Vec<ColumnDef> = table
            .columns
            .iter()
            .map(|c| ColumnDef {
                name: snake(&c.name),
                data_type: lake_type(&c.data_type),
                nullable: true,
            })
            .collect();
        let schema = TableSchema::new(columns);
        if lake.table_exists("sales", &name) {
            continue;
        }
        lake.create_table("sales", &name, schema)
            .map_err(|e| e.message())?;
        let rows: Vec<Vec<serde_json::Value>> = table
            .rows
            .iter()
            .map(|r| r.iter().map(json_cell).collect())
            .collect();
        if !rows.is_empty() {
            lake.append("sales", &name, rows).map_err(|e| e.message())?;
        }
    }
    Ok(())
}

pub fn seed_pipelines(lake: &Lake, store: &PipelineStore) -> Result<(), String> {
    // The sink exists before the pipeline is usable.
    if !lake.table_exists("sales", "daily_revenue") {
        lake.create_table(
            "sales",
            "daily_revenue",
            TableSchema::new(vec![
                ColumnDef {
                    name: "day".into(),
                    data_type: DataType::Date,
                    nullable: false,
                },
                ColumnDef {
                    name: "region".into(),
                    data_type: DataType::String,
                    nullable: true,
                },
                ColumnDef {
                    name: "revenue".into(),
                    data_type: DataType::Float64,
                    nullable: true,
                },
                ColumnDef {
                    name: "units".into(),
                    data_type: DataType::Int64,
                    nullable: true,
                },
            ]),
        )
        .map_err(|e| e.message())?;
    }

    let existing = store.list().map_err(|e| e.to_string())?;
    if existing.iter().any(|p| p.name == "Daily revenue") {
        return Ok(());
    }
    let mut pipeline = store
        .create(
            "Daily revenue",
            "Revenue and units by day and region, from the seeded sales table.",
        )
        .map_err(|e| e.to_string())?;
    pipeline.nodes = vec![
        Node {
            id: "n1".into(),
            name: "Sales source".into(),
            kind: NodeKind::Source,
            inputs: vec![],
            config: json!({ "database": "sales", "table": "sales", "limit": 100000 }),
            x: 40.0,
            y: 60.0,
        },
        Node {
            id: "n2".into(),
            name: "Territory source".into(),
            kind: NodeKind::Source,
            inputs: vec![],
            config: json!({ "database": "sales", "table": "territory" }),
            x: 40.0,
            y: 300.0,
        },
        Node {
            id: "n3".into(),
            name: "Join territory".into(),
            kind: NodeKind::Join,
            inputs: vec!["n1".into()],
            config: json!({
                "with": "n2",
                "on": [{ "left": "territory_key", "right": "territory_key" }],
                "how": "inner"
            }),
            x: 250.0,
            y: 60.0,
        },
        Node {
            id: "n4".into(),
            name: "Day".into(),
            kind: NodeKind::Derive,
            inputs: vec!["n3".into()],
            config: json!({ "name": "day", "expr": "order_date" }),
            x: 460.0,
            y: 60.0,
        },
        Node {
            id: "n5".into(),
            name: "Aggregate".into(),
            kind: NodeKind::Aggregate,
            inputs: vec!["n4".into()],
            config: json!({
                "group_by": ["day", "region"],
                "aggregations": [
                    { "name": "revenue", "func": "sum", "expr": "total_sales" },
                    { "name": "units", "func": "sum", "expr": "order_quantity" }
                ]
            }),
            x: 250.0,
            y: 300.0,
        },
        Node {
            id: "n6".into(),
            name: "Write daily_revenue".into(),
            kind: NodeKind::Sink,
            inputs: vec!["n5".into()],
            config: json!({ "database": "sales", "table": "daily_revenue", "mode": "overwrite" }),
            x: 460.0,
            y: 300.0,
        },
    ];
    pipeline.updated_at = crate::now_ms();
    store.save(&pipeline).map_err(|e| e.to_string())?;

    // Populate the demo sink once so the Home view has a real commit.
    let empty = lake
        .info("sales", "daily_revenue")
        .map(|i| i.row_count == 0)
        .unwrap_or(true);
    if empty {
        let run = graphcraft_pipelines::run(lake, &pipeline);
        if run.status != "ok" {
            eprintln!(
                "graphcraft studio: seed pipeline failed: {}",
                run.message.clone().unwrap_or_default()
            );
            for node in &run.nodes {
                eprintln!(
                    "  {} [{}] in={} out={} {}",
                    node.name,
                    node.status,
                    node.rows_in,
                    node.rows_out,
                    node.error.clone().unwrap_or_default()
                );
            }
        }
        let _ = store.record_run(&pipeline.id, &run);
    }
    Ok(())
}

pub fn seed_streams(streams: &StreamRuntime) -> Result<(), String> {
    if streams.status("live_orders").is_ok() {
        return Ok(());
    }
    streams
        .create(NewStream {
            name: "live_orders".into(),
            database: "sales".into(),
            table: "live_orders".into(),
            schema: TableSchema::new(vec![
                ColumnDef {
                    name: "event_id".into(),
                    data_type: DataType::String,
                    nullable: false,
                },
                ColumnDef {
                    name: "ts".into(),
                    data_type: DataType::Timestamp,
                    nullable: true,
                },
                ColumnDef {
                    name: "region".into(),
                    data_type: DataType::String,
                    nullable: true,
                },
                ColumnDef {
                    name: "product".into(),
                    data_type: DataType::String,
                    nullable: true,
                },
                ColumnDef {
                    name: "units".into(),
                    data_type: DataType::Int64,
                    nullable: true,
                },
                ColumnDef {
                    name: "revenue".into(),
                    data_type: DataType::Float64,
                    nullable: true,
                },
            ]),
            flush_interval_ms: 750,
            max_batch: 100,
        })
        .map_err(|e| e.to_string())?;
    Ok(())
}

pub fn save_report(ws: &mut Workspace, path: &Path) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    ws.save(path)
}

pub fn default_agent_config() -> AgentConfig {
    let mut cfg = AgentConfig::default();
    cfg.active_provider = Some("deepseek".into());
    cfg
}

/// A fresh pipeline starts with a source and a sink so the canvas is never an
/// empty, unexplained rectangle.
pub fn ensure_pipeline(
    lake: &Lake,
    store: &PipelineStore,
    pipeline: &mut Pipeline,
) -> Result<(), String> {
    let _ = store;
    if pipeline.nodes.is_empty() {
        let source_table = lake
            .tables("sales")
            .ok()
            .and_then(|t| t.into_iter().find(|t| t.name == "sales"))
            .map(|t| t.name)
            .unwrap_or_else(|| "sales".into());
        let target = "pipeline_output".to_string();
        if !lake.table_exists("sales", &target) {
            if let Ok(schema) = lake.describe("sales", &source_table) {
                let _ = lake.create_table("sales", &target, schema);
            }
        }
        pipeline.nodes = vec![
            Node {
                id: "n1".into(),
                name: "Source".into(),
                kind: NodeKind::Source,
                inputs: vec![],
                config: json!({ "database": "sales", "table": source_table, "limit": 100000 }),
                x: 80.0,
                y: 140.0,
            },
            Node {
                id: "n2".into(),
                name: "Sink".into(),
                kind: NodeKind::Sink,
                inputs: vec!["n1".into()],
                config: json!({ "database": "sales", "table": target, "mode": "overwrite" }),
                x: 420.0,
                y: 140.0,
            },
        ];
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::snake;

    #[test]
    fn snake_cases_power_bi_names() {
        assert_eq!(snake("Total Sales"), "total_sales");
        assert_eq!(snake("Product Category"), "product_category");
        assert_eq!(snake("Order Id"), "order_id");
        assert_eq!(snake("Month Index"), "month_index");
    }
}
