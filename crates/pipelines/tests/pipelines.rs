use graphcraft_lake::{ColumnDef, DataType, Lake, TableSchema};
use graphcraft_pipelines::{Node, NodeKind, Pipeline, PipelineRun, PipelineStore, plan, run};
use serde_json::{Value, json};
use tempfile::TempDir;

fn schema(columns: &[(&str, DataType)]) -> TableSchema {
    TableSchema::new(
        columns
            .iter()
            .map(|(name, data_type)| ColumnDef {
                name: (*name).to_string(),
                data_type: *data_type,
                nullable: true,
            })
            .collect(),
    )
}

fn setup() -> (TempDir, Lake) {
    let dir = tempfile::tempdir().expect("tempdir");
    let lake = Lake::open(dir.path()).expect("lake");
    lake.create_database("sales").expect("db");

    lake.create_table(
        "sales",
        "sales",
        schema(&[
            ("order_id", DataType::Int64),
            ("region", DataType::String),
            ("product_key", DataType::Int64),
            ("total_sales", DataType::Float64),
            ("order_date", DataType::Timestamp),
        ]),
    )
    .expect("sales table");
    lake.append(
        "sales",
        "sales",
        vec![
            vec![
                json!(1),
                json!("Europe"),
                json!(10),
                json!(100.0),
                json!("2026-01-01T00:00:00Z"),
            ],
            vec![
                json!(2),
                json!("Europe"),
                json!(11),
                json!(150.0),
                json!("2026-01-01T12:00:00Z"),
            ],
            vec![
                json!(3),
                json!("America"),
                json!(10),
                json!(200.0),
                json!("2026-01-02T00:00:00Z"),
            ],
            vec![
                json!(4),
                json!("Europe"),
                json!(10),
                json!(50.0),
                json!("2026-01-02T12:00:00Z"),
            ],
        ],
    )
    .expect("append sales");

    lake.create_table(
        "sales",
        "product",
        schema(&[
            ("product_key", DataType::Int64),
            ("product_name", DataType::String),
            ("category", DataType::String),
        ]),
    )
    .expect("product table");
    lake.append(
        "sales",
        "product",
        vec![
            vec![json!(10), json!("Widget"), json!("Hardware")],
            vec![json!(11), json!("Gadget"), json!("Hardware")],
        ],
    )
    .expect("append products");

    lake.create_table(
        "sales",
        "products",
        schema(&[
            ("product_name", DataType::String),
            ("sales", DataType::Float64),
        ]),
    )
    .expect("products table");
    lake.append(
        "sales",
        "products",
        vec![
            vec![json!("Widget"), json!(500.0)],
            vec![json!("Gadget"), json!(250.0)],
        ],
    )
    .expect("append ranking products");

    lake.create_table(
        "sales",
        "orders",
        schema(&[
            ("order_id", DataType::Int64),
            ("region", DataType::String),
            ("amount", DataType::Float64),
        ]),
    )
    .expect("orders table");
    lake.append(
        "sales",
        "orders",
        vec![
            vec![json!(1), json!("Europe"), json!(10.0)],
            vec![json!(2), json!("America"), json!(20.0)],
        ],
    )
    .expect("append orders");
    (dir, lake)
}

fn node(
    id: &str,
    name: &str,
    kind: NodeKind,
    inputs: Vec<&str>,
    config: Value,
    x: f32,
    y: f32,
) -> Node {
    Node::new(
        id,
        name,
        kind,
        inputs.into_iter().map(str::to_string).collect(),
        config,
        x,
        y,
    )
}

fn pipeline(id: &str, nodes: Vec<Node>) -> Pipeline {
    Pipeline {
        id: id.to_string(),
        name: "Test pipeline".to_string(),
        description: String::new(),
        nodes,
        created_at: 1,
        updated_at: 1,
    }
}

fn run_node<'a>(run: &'a PipelineRun, id: &str) -> &'a graphcraft_pipelines::NodeRun {
    run.nodes
        .iter()
        .find(|node| node.node_id == id)
        .unwrap_or_else(|| panic!("node {id} missing from run"))
}

fn read_rows(lake: &Lake, table: &str) -> Vec<Vec<Value>> {
    lake.read("sales", table).expect("read target").rows
}

fn source_node(id: &str, table: &str) -> Node {
    node(
        id,
        "Source",
        NodeKind::Source,
        vec![],
        json!({"database": "sales", "table": table, "limit": 100000}),
        40.0,
        80.0,
    )
}

#[test]
fn source_filter_derive_aggregate_sink() {
    let (_dir, lake) = setup();
    lake.create_table(
        "sales",
        "sales_summary",
        schema(&[("region", DataType::String), ("revenue", DataType::Float64)]),
    )
    .expect("summary table");

    let pipeline = pipeline(
        "p1",
        vec![
            source_node("source", "sales"),
            node(
                "filter",
                "Europe only",
                NodeKind::Filter,
                vec!["source"],
                json!({"expr": "region = 'Europe'"}),
                240.0,
                80.0,
            ),
            node(
                "derive",
                "Double",
                NodeKind::Derive,
                vec!["filter"],
                json!({"name": "double", "expr": "total_sales * 2"}),
                440.0,
                80.0,
            ),
            node(
                "aggregate",
                "Revenue by region",
                NodeKind::Aggregate,
                vec!["derive"],
                json!({
                    "group_by": ["region"],
                    "aggregations": [{"name": "revenue", "func": "sum", "expr": "total_sales"}]
                }),
                640.0,
                80.0,
            ),
            node(
                "sink",
                "Write summary",
                NodeKind::Sink,
                vec!["aggregate"],
                json!({"database": "sales", "table": "sales_summary", "mode": "overwrite"}),
                840.0,
                80.0,
            ),
        ],
    );

    let result = run(&lake, &pipeline);
    assert_eq!(result.status, "ok", "{:?}", result.message);
    assert!(result.nodes.iter().all(|node| node.status == "ok"));
    assert_eq!(run_node(&result, "source").rows_out, 4);
    assert_eq!(run_node(&result, "filter").rows_out, 3);
    assert_eq!(run_node(&result, "derive").rows_out, 3);
    assert_eq!(run_node(&result, "derive").preview.len(), 3);
    assert_eq!(run_node(&result, "aggregate").rows_out, 1);
    assert_eq!(run_node(&result, "sink").rows_out, 1);

    let rows = read_rows(&lake, "sales_summary");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0][0], json!("Europe"));
    assert_eq!(rows[0][1], json!(300.0));
}

#[test]
fn join_then_select_writes_product_names() {
    let (_dir, lake) = setup();
    lake.create_table(
        "sales",
        "join_summary",
        schema(&[
            ("product_name", DataType::String),
            ("total_sales", DataType::Float64),
        ]),
    )
    .expect("join table");

    let pipeline = pipeline(
        "p2",
        vec![
            source_node("sales_source", "sales"),
            source_node("product_source", "product"),
            node(
                "join",
                "Join product",
                NodeKind::Join,
                vec!["sales_source", "product_source"],
                json!({
                    "with": "product_source",
                    "on": [{"left": "product_key", "right": "product_key"}],
                    "how": "inner"
                }),
                440.0,
                80.0,
            ),
            node(
                "select",
                "Project",
                NodeKind::Select,
                vec!["join"],
                json!({
                    "columns": [
                        {"name": "product_name", "expr": "product_name"},
                        {"name": "total_sales", "expr": "total_sales"}
                    ]
                }),
                640.0,
                80.0,
            ),
            node(
                "sink",
                "Write",
                NodeKind::Sink,
                vec!["select"],
                json!({"database": "sales", "table": "join_summary", "mode": "overwrite"}),
                840.0,
                80.0,
            ),
        ],
    );
    let result = run(&lake, &pipeline);
    assert_eq!(result.status, "ok", "{:?}", result.message);
    assert_eq!(run_node(&result, "join").rows_in, 6);
    assert_eq!(run_node(&result, "join").rows_out, 4);
    assert_eq!(run_node(&result, "select").rows_out, 4);
    assert_eq!(read_rows(&lake, "join_summary").len(), 4);
}

#[test]
fn left_join_keeps_unmatched_rows() {
    let (_dir, lake) = setup();
    lake.append(
        "sales",
        "sales",
        vec![vec![
            json!(5),
            json!("Asia"),
            json!(99),
            json!(25.0),
            json!("2026-01-03T00:00:00Z"),
        ]],
    )
    .expect("extra sale");
    lake.create_table(
        "sales",
        "left_join_summary",
        schema(&[
            ("order_id", DataType::Int64),
            ("product_name", DataType::String),
        ]),
    )
    .expect("target");

    let pipeline = pipeline(
        "p3",
        vec![
            source_node("sales_source", "sales"),
            source_node("product_source", "product"),
            node(
                "join",
                "Left join",
                NodeKind::Join,
                vec!["sales_source", "product_source"],
                json!({
                    "with": "product_source",
                    "on": [{"left": "product_key", "right": "product_key"}],
                    "how": "left"
                }),
                440.0,
                80.0,
            ),
            node(
                "select",
                "Project",
                NodeKind::Select,
                vec!["join"],
                json!({
                    "columns": [
                        {"name": "order_id", "expr": "order_id"},
                        {"name": "product_name", "expr": "product_name"}
                    ]
                }),
                640.0,
                80.0,
            ),
            node(
                "sink",
                "Write",
                NodeKind::Sink,
                vec!["select"],
                json!({"database": "sales", "table": "left_join_summary", "mode": "overwrite"}),
                840.0,
                80.0,
            ),
        ],
    );
    let result = run(&lake, &pipeline);
    assert_eq!(result.status, "ok", "{:?}", result.message);
    assert_eq!(run_node(&result, "join").rows_out, 5);
    let rows = read_rows(&lake, "left_join_summary");
    assert_eq!(rows.len(), 5);
    let unmatched = rows
        .iter()
        .find(|row| row[0] == json!(5))
        .expect("unmatched row");
    assert_eq!(unmatched[1], Value::Null);
}

#[test]
fn aggregate_supports_every_documented_function() {
    let (_dir, lake) = setup();
    lake.create_table(
        "sales",
        "agg_summary",
        schema(&[
            ("region", DataType::String),
            ("n", DataType::Int64),
            ("revenue", DataType::Float64),
            ("avg_sales", DataType::Float64),
            ("min_sales", DataType::Float64),
            ("max_sales", DataType::Float64),
            ("distinct_products", DataType::Int64),
        ]),
    )
    .expect("agg target");

    let pipeline = pipeline(
        "p4",
        vec![
            source_node("source", "sales"),
            node(
                "aggregate",
                "All aggregates",
                NodeKind::Aggregate,
                vec!["source"],
                json!({
                    "group_by": ["region"],
                    "aggregations": [
                        {"name": "n", "func": "count", "expr": "*"},
                        {"name": "revenue", "func": "sum", "expr": "total_sales"},
                        {"name": "avg_sales", "func": "avg", "expr": "total_sales"},
                        {"name": "min_sales", "func": "min", "expr": "total_sales"},
                        {"name": "max_sales", "func": "max", "expr": "total_sales"},
                        {"name": "distinct_products", "func": "count_distinct", "expr": "product_key"}
                    ]
                }),
                440.0,
                80.0,
            ),
            node(
                "sink",
                "Write",
                NodeKind::Sink,
                vec!["aggregate"],
                json!({"database": "sales", "table": "agg_summary", "mode": "overwrite"}),
                640.0,
                80.0,
            ),
        ],
    );
    let result = run(&lake, &pipeline);
    assert_eq!(result.status, "ok", "{:?}", result.message);
    let rows = read_rows(&lake, "agg_summary");
    assert_eq!(rows.len(), 2);
    let europe = rows.iter().find(|row| row[0] == json!("Europe")).unwrap();
    assert_eq!(europe[1], json!(3));
    assert_eq!(europe[2], json!(300.0));
    assert_eq!(europe[3], json!(100.0));
    assert_eq!(europe[4], json!(50.0));
    assert_eq!(europe[5], json!(150.0));
    assert_eq!(europe[6], json!(2));
}

#[test]
fn derive_replaces_an_existing_column_in_place() {
    let (_dir, lake) = setup();
    lake.create_table(
        "sales",
        "overwrite_summary",
        schema(&[
            ("region", DataType::String),
            ("total_sales", DataType::Float64),
        ]),
    )
    .expect("target");

    let pipeline = pipeline(
        "p9",
        vec![
            source_node("source", "sales"),
            node(
                "derive",
                "Double sales",
                NodeKind::Derive,
                vec!["source"],
                json!({"name": "total_sales", "expr": "total_sales * 2"}),
                240.0,
                80.0,
            ),
            node(
                "select",
                "Keep two columns",
                NodeKind::Select,
                vec!["derive"],
                json!({
                    "columns": [
                        {"name": "region", "expr": "region"},
                        {"name": "total_sales", "expr": "total_sales"}
                    ]
                }),
                440.0,
                80.0,
            ),
            node(
                "sink",
                "Write",
                NodeKind::Sink,
                vec!["select"],
                json!({"database": "sales", "table": "overwrite_summary", "mode": "overwrite"}),
                640.0,
                80.0,
            ),
        ],
    );
    let result = run(&lake, &pipeline);
    assert_eq!(result.status, "ok", "{:?}", result.message);
    let rows = read_rows(&lake, "overwrite_summary");
    assert_eq!(rows.len(), 4);
    assert!(
        rows.iter()
            .any(|row| row == &vec![json!("Europe"), json!(200.0)])
    );
    assert!(
        rows.iter()
            .any(|row| row == &vec![json!("Europe"), json!(300.0)])
    );
}

#[test]
fn failing_node_skips_downstream_and_does_not_write_sink() {
    let (_dir, lake) = setup();
    lake.create_table(
        "sales",
        "sales_summary",
        schema(&[("region", DataType::String)]),
    )
    .expect("target");

    let pipeline = pipeline(
        "p5",
        vec![
            source_node("source", "sales"),
            node(
                "filter",
                "Broken filter",
                NodeKind::Filter,
                vec!["source"],
                json!({"expr": "missing_column = 1"}),
                240.0,
                80.0,
            ),
            node(
                "aggregate",
                "After",
                NodeKind::Aggregate,
                vec!["filter"],
                json!({
                    "group_by": ["region"],
                    "aggregations": [{"name": "n", "func": "count", "expr": "*"}]
                }),
                440.0,
                80.0,
            ),
            node(
                "sink",
                "Write",
                NodeKind::Sink,
                vec!["aggregate"],
                json!({"database": "sales", "table": "sales_summary", "mode": "overwrite"}),
                640.0,
                80.0,
            ),
        ],
    );
    let result = run(&lake, &pipeline);
    assert_eq!(result.status, "error");
    assert_eq!(run_node(&result, "source").status, "ok");
    assert_eq!(run_node(&result, "filter").status, "error");
    assert_eq!(run_node(&result, "aggregate").status, "skipped");
    assert_eq!(run_node(&result, "sink").status, "skipped");
    let message = result.message.expect("run message");
    assert!(message.contains("Broken filter"), "{message}");
    assert!(message.contains("missing_column"), "{message}");
    assert!(read_rows(&lake, "sales_summary").is_empty());
}

#[test]
fn sink_append_and_overwrite_modes() {
    let (_dir, lake) = setup();
    lake.create_table(
        "sales",
        "dest",
        schema(&[
            ("region", DataType::String),
            ("total_sales", DataType::Float64),
        ]),
    )
    .expect("dest");

    let mut pipeline = pipeline(
        "p6",
        vec![
            source_node("source", "sales"),
            node(
                "sink",
                "Write",
                NodeKind::Sink,
                vec!["source"],
                json!({"database": "sales", "table": "dest", "mode": "append"}),
                440.0,
                80.0,
            ),
        ],
    );
    let first = run(&lake, &pipeline);
    assert_eq!(first.status, "ok", "{:?}", first.message);
    assert_eq!(read_rows(&lake, "dest").len(), 4);
    let second = run(&lake, &pipeline);
    assert_eq!(second.status, "ok");
    assert_eq!(read_rows(&lake, "dest").len(), 8);

    pipeline.nodes[1].config = json!({
        "database": "sales",
        "table": "dest",
        "mode": "overwrite"
    });
    let third = run(&lake, &pipeline);
    assert_eq!(third.status, "ok");
    assert_eq!(run_node(&third, "sink").rows_out, 4);
    assert_eq!(read_rows(&lake, "dest").len(), 4);
}

#[test]
fn dedupe_sort_and_limit() {
    let (_dir, lake) = setup();
    lake.create_table(
        "sales",
        "top_regions",
        schema(&[
            ("region", DataType::String),
            ("total_sales", DataType::Float64),
        ]),
    )
    .expect("target");

    let pipeline = pipeline(
        "p7",
        vec![
            source_node("source", "sales"),
            node(
                "dedupe",
                "One per region",
                NodeKind::Dedupe,
                vec!["source"],
                json!({"keys": ["region"]}),
                240.0,
                80.0,
            ),
            node(
                "sort",
                "Top sales",
                NodeKind::Sort,
                vec!["dedupe"],
                json!({"by": [{"expr": "total_sales", "desc": true}]}),
                440.0,
                80.0,
            ),
            node(
                "limit",
                "One row",
                NodeKind::Limit,
                vec!["sort"],
                json!({"n": 1}),
                640.0,
                80.0,
            ),
            node(
                "sink",
                "Write",
                NodeKind::Sink,
                vec!["limit"],
                json!({"database": "sales", "table": "top_regions", "mode": "overwrite"}),
                840.0,
                80.0,
            ),
        ],
    );
    let result = run(&lake, &pipeline);
    assert_eq!(result.status, "ok", "{:?}", result.message);
    assert_eq!(run_node(&result, "dedupe").rows_out, 2);
    assert_eq!(run_node(&result, "sort").rows_out, 2);
    assert_eq!(run_node(&result, "limit").rows_out, 1);
    let rows = read_rows(&lake, "top_regions");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0][0], json!("America"));
    assert_eq!(rows[0][1], json!(200.0));
}

#[test]
fn multiple_sinks_run_in_independent_branches() {
    let (_dir, lake) = setup();
    lake.create_table("sales", "branch_a", schema(&[("region", DataType::String)]))
        .expect("a");
    lake.create_table(
        "sales",
        "branch_b",
        schema(&[("order_id", DataType::Int64)]),
    )
    .expect("b");

    let pipeline = pipeline(
        "p8",
        vec![
            source_node("source", "sales"),
            node(
                "sink_a",
                "A",
                NodeKind::Sink,
                vec!["source"],
                json!({"database": "sales", "table": "branch_a", "mode": "overwrite"}),
                440.0,
                40.0,
            ),
            node(
                "sink_b",
                "B",
                NodeKind::Sink,
                vec!["source"],
                json!({"database": "sales", "table": "branch_b", "mode": "overwrite"}),
                440.0,
                160.0,
            ),
        ],
    );
    let result = run(&lake, &pipeline);
    assert_eq!(result.status, "ok", "{:?}", result.message);
    assert_eq!(read_rows(&lake, "branch_a").len(), 4);
    assert_eq!(read_rows(&lake, "branch_b").len(), 4);
}

#[test]
fn plan_grounds_every_name_in_the_catalog_and_materialises_its_sink() {
    let (_dir, lake) = setup();
    let planned = plan(&lake, "daily revenue from sales by region").expect("plan");
    let source = planned
        .nodes
        .iter()
        .find(|node| node.kind == NodeKind::Source)
        .expect("source");
    assert_eq!(source.config["database"], json!("sales"));
    assert_eq!(source.config["table"], json!("sales"));

    let aggregate = planned
        .nodes
        .iter()
        .find(|node| node.kind == NodeKind::Aggregate)
        .expect("aggregate");
    let group_by = aggregate.config["group_by"].as_array().unwrap();
    assert!(
        group_by.iter().any(|value| value == "region"),
        "{group_by:?}"
    );
    assert!(group_by.iter().any(|value| value == "day"), "{group_by:?}");
    let aggregation = &aggregate.config["aggregations"][0];
    assert_eq!(aggregation["func"], json!("sum"));
    assert_eq!(aggregation["expr"], json!("total_sales"));

    let sink = planned
        .nodes
        .iter()
        .find(|node| node.kind == NodeKind::Sink)
        .expect("sink");
    assert_eq!(sink.config["table"], json!("sales_summary"));

    // Planned sinks materialise from the exact output schema, so a grounded
    // plan is runnable without a manual create step.
    assert_eq!(sink.config["auto_create"], json!(true));
    let succeeded = run(&lake, &planned);
    assert_eq!(succeeded.status, "ok", "{:?}", succeeded.message);
    // Three day/region groups: Europe on two days and America on one day.
    assert_eq!(read_rows(&lake, "sales_summary").len(), 3);
}

#[test]
fn plan_handles_filter_and_top_patterns() {
    let (_dir, lake) = setup();

    let filtered = plan(&lake, "filter orders where region = Europe").expect("filter plan");
    let source = filtered
        .nodes
        .iter()
        .find(|node| node.kind == NodeKind::Source)
        .unwrap();
    assert_eq!(source.config["table"], json!("orders"));
    let filter = filtered
        .nodes
        .iter()
        .find(|node| node.kind == NodeKind::Filter)
        .expect("filter node");
    assert_eq!(filter.config["expr"], json!("region = 'Europe'"));
    assert_eq!(
        filtered
            .nodes
            .iter()
            .find(|node| node.kind == NodeKind::Sink)
            .unwrap()
            .config["table"],
        json!("orders_summary")
    );

    let top = plan(&lake, "top 10 products by sales").expect("top plan");
    assert!(top.nodes.iter().any(|node| node.kind == NodeKind::Sort));
    let sort = top
        .nodes
        .iter()
        .find(|node| node.kind == NodeKind::Sort)
        .unwrap();
    assert_eq!(sort.config["by"][0]["expr"], json!("sales"));
    assert_eq!(sort.config["by"][0]["desc"], json!(true));
    let limit = top
        .nodes
        .iter()
        .find(|node| node.kind == NodeKind::Limit)
        .unwrap();
    assert_eq!(limit.config["n"], json!(10));
}

#[test]
fn plan_fails_clearly_for_unknown_tables() {
    let (_dir, lake) = setup();
    let error = plan(&lake, "daily revenue from nowhere").expect_err("unknown table");
    assert!(
        error.message().contains("could not match"),
        "{}",
        error.message()
    );
    assert!(
        error.message().contains("sales.sales"),
        "{}",
        error.message()
    );
}

#[test]
fn pipeline_store_round_trip_and_last_run() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = PipelineStore::open(dir.path()).expect("store");
    let created = store
        .create("Daily Revenue", "Revenue by region")
        .expect("create");
    assert!(created.id.starts_with("daily-revenue-"));
    assert_eq!(created.nodes.len(), 0);

    let mut pipeline = created.clone();
    pipeline.nodes.push(source_node("source", "sales"));
    store.save(&pipeline).expect("save");
    let loaded = store.get(&created.id).expect("get");
    assert_eq!(loaded.name, "Daily Revenue");
    assert_eq!(loaded.nodes.len(), 1);
    assert_eq!(loaded.nodes[0].kind, NodeKind::Source);

    let list = store.list().expect("list");
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].id, created.id);
    assert!(list[0].last_run.is_none());

    let run = PipelineRun {
        pipeline_id: created.id.clone(),
        status: "ok".to_string(),
        started_at: 10,
        finished_at: 20,
        nodes: vec![graphcraft_pipelines::NodeRun {
            node_id: "source".to_string(),
            name: "Source".to_string(),
            kind: "source".to_string(),
            status: "ok".to_string(),
            rows_in: 0,
            rows_out: 4,
            ms: 2,
            error: None,
            preview: vec![vec![json!(1)]],
        }],
        message: None,
    };
    store.record_run(&created.id, &run).expect("record run");
    let list = store.list().expect("list after run");
    assert_eq!(list[0].last_run.as_deref(), Some("ok"));
    let raw = std::fs::read_to_string(
        dir.path()
            .join("pipelines")
            .join(format!("{}.run.json", created.id)),
    )
    .expect("run file");
    assert!(raw.contains("\"status\": \"ok\""));

    let another = store.create("Daily Revenue", "").expect("second create");
    assert_ne!(another.id, created.id);
    store.delete(&another.id).expect("delete second");

    store.delete(&created.id).expect("delete");
    assert!(store.get(&created.id).is_err());
    assert!(store.list().unwrap().is_empty());
}
