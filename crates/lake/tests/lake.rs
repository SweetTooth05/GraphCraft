//! End-to-end tests for the Delta warehouse, catalog, expressions and SQL.

use std::fs;
use std::path::Path;

use graphcraft_lake::{
    AppendResult, ColumnDef, DataType, Lake, LakeError, QueryResult, TableInfo, TableSchema,
    evaluate, truthy,
};
use serde_json::{Value, json};
use tempfile::TempDir;

// ---------------------------------------------------------------------------
// helpers
// ---------------------------------------------------------------------------

fn temp_lake() -> (TempDir, Lake) {
    let dir = tempfile::tempdir().expect("tempdir");
    let lake = Lake::open(dir.path()).expect("open lake");
    lake.create_database("sales").expect("create database");
    (dir, lake)
}

fn col(name: &str, data_type: DataType, nullable: bool) -> ColumnDef {
    ColumnDef {
        name: name.to_string(),
        data_type,
        nullable,
    }
}

fn orders_schema() -> TableSchema {
    TableSchema::new(vec![
        col("id", DataType::Int64, false),
        col("region", DataType::String, false),
        col("amount", DataType::Float64, true),
        col("order_date", DataType::Date, true),
        col("note", DataType::String, true),
    ])
}

fn orders_rows() -> Vec<Vec<Value>> {
    vec![
        vec![
            json!(1),
            json!("East"),
            json!(10.0),
            json!("2024-01-05"),
            json!("first"),
        ],
        vec![
            json!(2),
            json!("West"),
            json!(20.5),
            json!("2024-02-10"),
            Value::Null,
        ],
        vec![
            json!(3),
            json!("East"),
            json!(5.0),
            json!("2024-02-15"),
            json!("east"),
        ],
        vec![
            json!(4),
            json!("North"),
            json!(30.0),
            json!("2023-12-31"),
            Value::Null,
        ],
    ]
}

fn seed_orders(lake: &Lake) -> AppendResult {
    lake.create_table("sales", "orders", orders_schema())
        .expect("create orders");
    lake.append("sales", "orders", orders_rows())
        .expect("append orders")
}

fn log_lines(root: &Path, version: u64) -> Vec<Value> {
    let path = root
        .join("warehouse")
        .join("sales")
        .join("orders")
        .join("_delta_log")
        .join(format!("{version:020}.json"));
    let text = fs::read_to_string(path).expect("read log");
    text.lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| serde_json::from_str(line).expect("parse action"))
        .collect()
}

fn column_values(result: &QueryResult, name: &str) -> Vec<Value> {
    let idx = result
        .columns
        .iter()
        .position(|column| column.name.eq_ignore_ascii_case(name))
        .expect("column present");
    result.rows.iter().map(|row| row[idx].clone()).collect()
}

fn message(err: &LakeError) -> String {
    err.message()
}

// ---------------------------------------------------------------------------
// storage and catalog
// ---------------------------------------------------------------------------

#[test]
fn create_append_read_and_reopen() {
    let (dir, lake) = temp_lake();
    lake.create_table("sales", "orders", orders_schema())
        .expect("create table");
    let created = lake.info("sales", "orders").expect("info");
    assert_eq!(created.version, 0);
    assert_eq!(created.row_count, 0);
    assert_eq!(created.schema.columns.len(), 5);

    let first = lake
        .append("sales", "orders", orders_rows())
        .expect("append");
    assert_eq!(first.rows, 4);
    assert_eq!(first.version, 1);
    assert_eq!(first.files, 1);

    let data = lake.read("sales", "orders").expect("read");
    assert_eq!(data.version, 1);
    assert_eq!(data.rows.len(), 4);
    assert_eq!(data.rows[0][1], json!("East"));
    assert_eq!(data.rows[1][4], Value::Null);

    // Physical layout: Parquet files plus JSON log versions.
    let table_dir = lake.table_path("sales", "orders");
    assert!(table_dir.join("_delta_log").is_dir());
    let parquet_files: Vec<_> = fs::read_dir(&table_dir)
        .unwrap()
        .filter_map(Result::ok)
        .filter(|entry| entry.path().extension().is_some_and(|ext| ext == "parquet"))
        .collect();
    assert_eq!(parquet_files.len(), 1);

    // Reopen from disk: catalog and rows survive.
    drop(lake);
    let lake = Lake::open(dir.path()).expect("reopen lake");
    let databases = lake.databases().expect("databases");
    assert_eq!(databases, vec!["sales".to_string()]);
    let info = lake.info("sales", "orders").expect("info after reopen");
    assert_eq!(info.version, 1);
    assert_eq!(info.row_count, 4);
    assert!(info.size_bytes > 0);
    assert!(info.last_commit.as_deref().unwrap_or("").contains("APPEND"));
    let reopened = lake.read("sales", "orders").expect("read after reopen");
    assert_eq!(reopened.rows.len(), 4);

    let second = lake
        .append(
            "sales",
            "orders",
            vec![vec![
                json!(5),
                json!("South"),
                json!(7.5),
                json!("2024-03-01"),
                Value::Null,
            ]],
        )
        .expect("second append");
    assert_eq!(second.version, 2);
    assert_eq!(lake.version("sales", "orders").unwrap(), 2);
    assert_eq!(lake.read("sales", "orders").unwrap().rows.len(), 5);
}

#[test]
fn delta_log_has_protocol_metadata_add_and_remove() {
    let (dir, lake) = temp_lake();
    seed_orders(&lake);

    let v0 = log_lines(dir.path(), 0);
    assert_eq!(v0.len(), 3);
    assert!(v0[0].get("commitInfo").is_some());
    assert_eq!(v0[1]["protocol"]["minReaderVersion"].as_u64(), Some(1));
    assert_eq!(v0[1]["protocol"]["minWriterVersion"].as_u64(), Some(2));
    let metadata = &v0[2]["metaData"];
    assert!(metadata.get("id").is_some());
    assert_eq!(metadata["format"]["provider"], json!("parquet"));
    let schema_string = metadata["schemaString"].as_str().expect("schema string");
    let schema_json: Value = serde_json::from_str(schema_string).expect("schema JSON");
    assert_eq!(schema_json["type"], json!("struct"));
    assert_eq!(schema_json["fields"][0]["type"], json!("long"));
    assert_eq!(schema_json["fields"][1]["type"], json!("string"));

    let v1 = log_lines(dir.path(), 1);
    assert_eq!(v1[0]["commitInfo"]["operation"], json!("APPEND"));
    let add = &v1[1]["add"];
    let path = add["path"].as_str().expect("add path");
    assert!(path.starts_with("part-") && path.ends_with(".snappy.parquet"));
    assert!(add["size"].as_u64().unwrap() > 0);
    let stats: Value = serde_json::from_str(add["stats"].as_str().unwrap()).unwrap();
    assert_eq!(stats["numRecords"].as_u64(), Some(4));

    lake.overwrite(
        "sales",
        "orders",
        vec![vec![
            json!(9),
            json!("Only"),
            json!(1.0),
            json!("2024-04-01"),
            Value::Null,
        ]],
    )
    .expect("overwrite");
    let v2 = log_lines(dir.path(), 2);
    assert_eq!(v2[0]["commitInfo"]["operation"], json!("OVERWRITE"));
    let removes = v2
        .iter()
        .filter(|action| action.get("remove").is_some())
        .count();
    let adds = v2
        .iter()
        .filter(|action| action.get("add").is_some())
        .count();
    assert_eq!(removes, 1);
    assert_eq!(adds, 1);
    assert_eq!(lake.read("sales", "orders").unwrap().rows.len(), 1);
    // Time travel still sees the pre-overwrite data.
    assert_eq!(
        lake.read_version("sales", "orders", 1).unwrap().rows.len(),
        4
    );
}

#[test]
fn overwrite_replaces_rows_and_empty_overwrite_clears() {
    let (_dir, lake) = temp_lake();
    seed_orders(&lake);
    let result = lake
        .overwrite(
            "sales",
            "orders",
            vec![vec![
                json!(11),
                json!("Solo"),
                json!(99.0),
                json!("2024-06-01"),
                json!("note"),
            ]],
        )
        .expect("overwrite");
    assert_eq!(result.rows, 1);
    assert_eq!(result.version, 2);
    assert_eq!(result.files, 1);
    let data = lake.read("sales", "orders").unwrap();
    assert_eq!(data.rows.len(), 1);
    assert_eq!(data.rows[0][1], json!("Solo"));
    let info = lake.info("sales", "orders").unwrap();
    assert_eq!(info.row_count, 1);

    let cleared = lake.overwrite("sales", "orders", Vec::new()).unwrap();
    assert_eq!(cleared.rows, 0);
    assert_eq!(cleared.files, 0);
    assert_eq!(cleared.version, 3);
    assert!(lake.read("sales", "orders").unwrap().rows.is_empty());
    assert_eq!(lake.info("sales", "orders").unwrap().row_count, 0);
}

#[test]
fn date_and_timestamp_round_trip() {
    let (_dir, lake) = temp_lake();
    lake.create_table(
        "sales",
        "calendar",
        TableSchema::new(vec![
            col("day", DataType::Date, true),
            col("at", DataType::Timestamp, true),
            col("stamp", DataType::Timestamp, true),
        ]),
    )
    .expect("create");
    lake.append(
        "sales",
        "calendar",
        vec![vec![
            json!("2024-02-29"),
            json!("2024-02-29T23:59:58.123456Z"),
            Value::Null,
        ]],
    )
    .expect("append");
    let data = lake.read("sales", "calendar").unwrap();
    assert_eq!(data.rows[0][0], json!("2024-02-29"));
    assert_eq!(data.rows[0][1], json!("2024-02-29T23:59:58.123456Z"));
    assert_eq!(data.rows[0][2], Value::Null);
}

#[test]
fn schema_json_shape_and_round_trip() {
    let schema = TableSchema::new(vec![
        col("flag", DataType::Boolean, false),
        col("id", DataType::Int64, false),
        col("amount", DataType::Float64, true),
        col("name", DataType::String, true),
        col("day", DataType::Date, true),
        col("at", DataType::Timestamp, true),
        col("payload", DataType::Json, true),
    ]);
    let json = schema.to_delta_json();
    assert_eq!(json["type"], json!("struct"));
    let fields = json["fields"].as_array().unwrap();
    let types: Vec<&str> = fields
        .iter()
        .map(|field| field["type"].as_str().unwrap())
        .collect();
    assert_eq!(
        types,
        vec![
            "boolean",
            "long",
            "double",
            "string",
            "date",
            "timestamp",
            "string"
        ]
    );
    assert_eq!(fields[6]["metadata"]["graphcraft"], json!("json"));
    let parsed = TableSchema::from_delta_json(&json).expect("round trip");
    assert_eq!(parsed, schema);
    assert_eq!(DataType::parse_delta("long"), Some(DataType::Int64));
    assert_eq!(DataType::from_sql("VARCHAR(42)"), Some(DataType::String));
    assert_eq!(
        DataType::from_sql("TIMESTAMP WITH TIME ZONE"),
        Some(DataType::Timestamp)
    );
    assert_eq!(DataType::Int64.delta_name(), "long");
    assert_eq!(DataType::Json.label(), "json");
}

#[test]
fn read_limit_and_read_version() {
    let (_dir, lake) = temp_lake();
    seed_orders(&lake);
    let limited = lake.read_limit("sales", "orders", 2).unwrap();
    assert_eq!(limited.rows.len(), 2);
    assert!(
        lake.read_limit("sales", "orders", 0)
            .unwrap()
            .rows
            .is_empty()
    );
    let v0 = lake.read_version("sales", "orders", 0).unwrap();
    assert_eq!(v0.version, 0);
    assert!(v0.rows.is_empty());
    let err = lake.read_version("sales", "orders", 99).unwrap_err();
    assert!(message(&err).contains("99"));
}

// ---------------------------------------------------------------------------
// SQL
// ---------------------------------------------------------------------------

#[test]
fn sql_projection_filter_order_limit() {
    let (_dir, lake) = temp_lake();
    seed_orders(&lake);
    let result = lake
        .query(
            "SELECT region, amount AS total FROM sales.orders WHERE amount > 10 ORDER BY total DESC LIMIT 2",
            100,
        )
        .expect("query");
    assert_eq!(result.columns.len(), 2);
    assert_eq!(result.columns[0].name, "region");
    assert_eq!(result.columns[1].name, "total");
    assert_eq!(result.columns[1].data_type, DataType::Float64);
    assert_eq!(result.row_count, 2);
    assert!(!result.truncated);
    assert_eq!(
        column_values(&result, "region"),
        vec![json!("North"), json!("West")]
    );
    assert_eq!(
        column_values(&result, "total"),
        vec![json!(30.0), json!(20.5)]
    );

    // `*` projection keeps schema order and types.
    let star = lake
        .query(
            "SELECT * FROM orders WHERE region = 'East' ORDER BY id",
            100,
        )
        .expect("star");
    assert_eq!(star.columns.len(), 5);
    assert_eq!(star.columns[0].name, "id");
    assert_eq!(star.columns[3].name, "order_date");
    assert_eq!(star.columns[3].data_type, DataType::Date);
    assert!(!star.columns[0].nullable);
    assert!(star.columns[2].nullable);
    assert_eq!(star.rows.len(), 2);
    assert_eq!(star.rows[0][0], json!(1));

    // max_rows truncates with the flag set.
    let truncated = lake
        .query("SELECT id FROM orders ORDER BY id", 2)
        .expect("truncated");
    assert_eq!(truncated.rows.len(), 2);
    assert!(truncated.truncated);

    let page = lake
        .query("SELECT id FROM orders ORDER BY id LIMIT 2 OFFSET 1", 10)
        .expect("limit offset");
    assert_eq!(column_values(&page, "id"), vec![json!(2), json!(3)]);
}

#[test]
fn sql_group_by_having_and_aggregates() {
    let (_dir, lake) = temp_lake();
    seed_orders(&lake);
    let result = lake
        .query(
            "SELECT region, count(*) AS n, sum(amount) AS total, avg(amount) AS avg_amount, min(amount) AS lo, max(amount) AS hi \
             FROM orders GROUP BY region HAVING sum(amount) >= 15 ORDER BY total DESC",
            100,
        )
        .expect("group query");
    assert_eq!(result.columns.len(), 6);
    assert_eq!(result.rows.len(), 3);
    assert_eq!(
        column_values(&result, "region"),
        vec![json!("North"), json!("West"), json!("East")]
    );
    assert_eq!(
        column_values(&result, "n"),
        vec![json!(1), json!(1), json!(2)]
    );
    assert_eq!(
        column_values(&result, "lo"),
        vec![json!(30.0), json!(20.5), json!(5.0)]
    );
    let totals: Vec<f64> = column_values(&result, "total")
        .into_iter()
        .map(|value| value.as_f64().unwrap())
        .collect();
    assert_eq!(totals, vec![30.0, 20.5, 15.0]);

    let distinct = lake
        .query("SELECT count(DISTINCT region) AS regions FROM orders", 10)
        .expect("count distinct");
    assert_eq!(distinct.rows[0][0], json!(3));

    let regions = lake
        .query("SELECT DISTINCT region FROM orders ORDER BY region", 10)
        .expect("select distinct");
    assert_eq!(
        column_values(&regions, "region"),
        vec![json!("East"), json!("North"), json!("West")]
    );

    let global = lake
        .query("SELECT count(*) AS n, sum(amount) AS total FROM orders", 10)
        .expect("global aggregate");
    assert_eq!(global.rows[0][0], json!(4));
    assert_eq!(global.rows[0][1].as_f64().unwrap(), 65.5);

    // Empty input still yields one aggregate row.
    let empty = lake
        .query("SELECT count(*) AS n FROM orders WHERE id < 0", 10)
        .expect("empty aggregate");
    assert_eq!(empty.rows[0][0], json!(0));
}

#[test]
fn sql_scalar_functions_and_dates() {
    let (_dir, lake) = temp_lake();
    seed_orders(&lake);
    let result = lake
        .query(
            "SELECT lower(region) AS r, upper(region) AS u, length(region) AS l, abs(-amount) AS a, \
                    round(amount, 1) AS rr, coalesce(note, 'none') AS note, concat(region, '-', note) AS label, \
                    trim('  padded  ') AS trimmed, \
                    year(order_date) AS y, month(order_date) AS m, day(order_date) AS d, \
                    date_trunc('month', order_date) AS month_start \
             FROM orders WHERE id = 1",
            10,
        )
        .expect("scalar query");
    assert_eq!(result.rows.len(), 1);
    let row = &result.rows[0];
    assert_eq!(row[0], json!("east"));
    assert_eq!(row[1], json!("EAST"));
    assert_eq!(row[2], json!(4));
    assert_eq!(row[3].as_f64(), Some(10.0));
    assert_eq!(row[4].as_f64(), Some(10.0));
    assert_eq!(row[5], json!("first"));
    assert_eq!(row[6], json!("East-first"));
    assert_eq!(row[7], json!("padded"));
    assert_eq!(row[8], json!(2024));
    assert_eq!(row[9], json!(1));
    assert_eq!(row[10], json!(5));
    assert_eq!(row[11], json!("2024-01-01"));

    let casted = lake
        .query(
            "SELECT CAST(amount AS BIGINT) AS whole FROM orders WHERE id = 2",
            10,
        )
        .expect("cast");
    assert_eq!(casted.rows[0][0], json!(21));
    assert_eq!(casted.columns[0].data_type, DataType::Int64);
}

#[test]
fn sql_show_tables_and_describe() {
    let (_dir, lake) = temp_lake();
    seed_orders(&lake);

    let tables = lake.query("SHOW TABLES", 100).expect("show tables");
    let db_values = column_values(&tables, "database");
    let table_values = column_values(&tables, "table");
    assert!(db_values.contains(&json!("sales")));
    assert!(table_values.contains(&json!("orders")));
    assert_eq!(tables.columns.len(), 5);

    let described = lake.query("DESCRIBE sales.orders", 100).expect("describe");
    assert_eq!(described.columns.len(), 3);
    let names = column_values(&described, "column");
    assert_eq!(names.len(), 5);
    let amount_idx = names
        .iter()
        .position(|name| name == &json!("amount"))
        .unwrap();
    assert_eq!(described.rows[amount_idx][1], json!("float64"));
    assert_eq!(described.rows[amount_idx][2], json!(true));
    assert_eq!(described.rows[0][1], json!("int64"));

    let bare = lake.query("DESCRIBE orders", 100).expect("describe bare");
    assert_eq!(bare.rows.len(), 5);
}

#[test]
fn sql_errors_name_the_bad_table_and_column() {
    let (_dir, lake) = temp_lake();
    seed_orders(&lake);

    let err = lake.query("SELECT * FROM sales.missing", 10).unwrap_err();
    assert!(message(&err).contains("missing"), "{}", message(&err));

    let err = lake.query("SELECT * FROM nowhere", 10).unwrap_err();
    assert!(message(&err).contains("nowhere"), "{}", message(&err));

    let err = lake
        .query("SELECT * FROM orders WHERE not_a_column = 1", 10)
        .unwrap_err();
    assert!(message(&err).contains("not_a_column"), "{}", message(&err));

    let err = lake
        .query("SELECT region, sum(amount) FROM orders", 10)
        .unwrap_err();
    assert!(message(&err).contains("region"), "{}", message(&err));
    assert!(message(&err).contains("GROUP BY"), "{}", message(&err));

    let err = lake
        .query("SELECT frobnicate(amount) FROM orders", 10)
        .unwrap_err();
    assert!(message(&err).contains("frobnicate"), "{}", message(&err));

    let err = lake.query("SELEC * FROM orders", 10).unwrap_err();
    assert!(
        message(&err).to_lowercase().contains("parse"),
        "{}",
        message(&err)
    );

    let err = lake.query("DESCRIBE nope.orders", 10).unwrap_err();
    assert!(message(&err).contains("nope"), "{}", message(&err));
}

// ---------------------------------------------------------------------------
// expressions
// ---------------------------------------------------------------------------

#[test]
fn evaluate_expressions() {
    let schema = orders_schema();
    let row = vec![
        json!(1),
        json!("East"),
        json!(10.0),
        json!("2024-01-05"),
        json!("first"),
    ];

    assert_eq!(
        evaluate("amount * 2 >= 20", &schema, &row).unwrap(),
        json!(true)
    );
    assert_eq!(
        evaluate("lower(region) = 'east' and id in (1, 2, 3)", &schema, &row).unwrap(),
        json!(true)
    );
    assert_eq!(
        evaluate("region LIKE 'E%'", &schema, &row).unwrap(),
        json!(true)
    );
    assert_eq!(
        evaluate("region LIKE 'e%'", &schema, &row).unwrap(),
        json!(false),
        "LIKE is case-sensitive"
    );
    assert_eq!(
        evaluate("NOT (id = 2)", &schema, &row).unwrap(),
        json!(true)
    );
    assert_eq!(
        evaluate("coalesce(note, 'none')", &schema, &row).unwrap(),
        json!("first")
    );
    assert_eq!(
        evaluate("cast(amount as bigint)", &schema, &row).unwrap(),
        json!(10)
    );
    assert_eq!(
        evaluate("date_trunc('day', order_date)", &schema, &row).unwrap(),
        json!("2024-01-05")
    );
    assert_eq!(
        evaluate("year(order_date)", &schema, &row).unwrap(),
        json!(2024)
    );
    assert_eq!(
        evaluate("month(order_date)", &schema, &row).unwrap(),
        json!(1)
    );
    assert_eq!(
        evaluate("day(order_date)", &schema, &row).unwrap(),
        json!(5)
    );
    assert_eq!(evaluate("id % 2", &schema, &row).unwrap(), json!(1));
    assert_eq!(
        evaluate("id / 2", &schema, &row).unwrap().as_f64(),
        Some(0.5)
    );
    assert_eq!(
        evaluate("note IS NOT NULL", &schema, &row).unwrap(),
        json!(true)
    );
    assert_eq!(
        evaluate("note = 'first'", &schema, &row).unwrap(),
        json!(true)
    );
    assert_eq!(
        evaluate("trim('  padded  ') = 'padded'", &schema, &row).unwrap(),
        json!(true)
    );

    // Null semantics.
    let null_row = vec![
        json!(2),
        json!("West"),
        Value::Null,
        Value::Null,
        Value::Null,
    ];
    assert_eq!(
        evaluate("note IS NULL", &schema, &null_row).unwrap(),
        json!(true)
    );
    assert_eq!(
        evaluate("note = 'x'", &schema, &null_row).unwrap(),
        Value::Null
    );
    assert_eq!(
        evaluate("amount > 1", &schema, &null_row).unwrap(),
        Value::Null
    );
    assert!(!truthy(&Value::Null));
    assert!(truthy(&json!(1)));
    assert!(!truthy(&json!(0)));

    // Case-insensitive column lookup.
    assert_eq!(evaluate("REGION", &schema, &row).unwrap(), json!("East"));

    // Clear errors.
    let err = evaluate("missing_column + 1", &schema, &row).unwrap_err();
    assert!(message(&err).contains("missing_column"));
    let err = evaluate("1 +", &schema, &row).unwrap_err();
    assert!(message(&err).to_lowercase().contains("parse"));
}

#[test]
fn values_are_coerced_to_column_types() {
    let (_dir, lake) = temp_lake();
    lake.create_table(
        "sales",
        "typed",
        TableSchema::new(vec![
            col("b", DataType::Boolean, true),
            col("i", DataType::Int64, true),
            col("f", DataType::Float64, true),
            col("s", DataType::String, true),
            col("d", DataType::Date, true),
            col("t", DataType::Timestamp, true),
            col("j", DataType::Json, true),
        ]),
    )
    .expect("create typed");
    lake.append(
        "sales",
        "typed",
        vec![
            vec![
                json!("true"),
                json!("42"),
                json!(3.5),
                json!(123),
                json!("2024-05-06"),
                json!("2024-05-06T07:08:09.123Z"),
                json!({"a": 1}),
            ],
            vec![
                Value::Null,
                Value::Null,
                Value::Null,
                Value::Null,
                Value::Null,
                Value::Null,
                json!("123"),
            ],
        ],
    )
    .expect("append typed");
    let data = lake.read("sales", "typed").unwrap();
    let row = &data.rows[0];
    assert_eq!(row[0], json!(true));
    assert_eq!(row[1], json!(42));
    assert_eq!(row[2].as_f64(), Some(3.5));
    assert_eq!(row[3], json!("123"));
    assert_eq!(row[4], json!("2024-05-06"));
    assert_eq!(row[5], json!("2024-05-06T07:08:09.123Z"));
    assert_eq!(row[6], json!({"a": 1}));
    // A JSON string stays a string; it is not re-interpreted as a number.
    assert_eq!(data.rows[1][6], json!("123"));

    let err = lake.append(
        "sales",
        "typed",
        vec![vec![
            Value::Null,
            Value::Null,
            Value::Null,
            Value::Null,
            Value::Null,
            Value::Null,
            Value::Null,
        ]],
    );
    assert!(err.is_ok(), "all typed columns are nullable here");
}

#[test]
fn nullability_and_shape_errors_are_clear() {
    let (_dir, lake) = temp_lake();
    lake.create_table("sales", "orders", orders_schema())
        .expect("create");
    let err = lake
        .append(
            "sales",
            "orders",
            vec![vec![
                Value::Null,
                json!("x"),
                Value::Null,
                Value::Null,
                Value::Null,
            ]],
        )
        .unwrap_err();
    assert!(message(&err).contains("id"), "{}", message(&err));
    assert!(message(&err).contains("non-nullable"), "{}", message(&err));

    let err = lake
        .append("sales", "orders", vec![vec![json!(1), json!("x")]])
        .unwrap_err();
    assert!(message(&err).contains("row 1"), "{}", message(&err));
    assert!(message(&err).contains("5 columns"), "{}", message(&err));

    let err = lake
        .append(
            "sales",
            "orders",
            vec![vec![
                json!("not-an-int"),
                json!("x"),
                json!(1.0),
                json!("2024-01-01"),
                Value::Null,
            ]],
        )
        .unwrap_err();
    assert!(message(&err).contains("id"), "{}", message(&err));

    let err = lake
        .append(
            "sales",
            "orders",
            vec![vec![
                json!(1),
                json!("x"),
                json!(1.0),
                json!("not-a-date"),
                Value::Null,
            ]],
        )
        .unwrap_err();
    assert!(message(&err).contains("order_date"), "{}", message(&err));
}

#[test]
fn catalog_types_serialize_for_studio() {
    let (_dir, lake) = temp_lake();
    seed_orders(&lake);
    let info: TableInfo = lake.info("sales", "orders").unwrap();
    let value = serde_json::to_value(&info).expect("serialize info");
    assert_eq!(value["database"], json!("sales"));
    assert_eq!(value["name"], json!("orders"));
    assert_eq!(value["schema"]["columns"][0]["data_type"], json!("int64"));
    assert_eq!(value["row_count"], json!(4));
    assert!(value["last_commit"].as_str().unwrap().contains("v1"));

    let result = lake.query("SELECT id FROM orders LIMIT 1", 10).unwrap();
    let value = serde_json::to_value(&result).expect("serialize query");
    assert_eq!(value["columns"][0]["data_type"], json!("int64"));
    assert_eq!(value["row_count"], json!(1));
}

#[test]
fn spaces_in_table_and_column_names_are_supported() {
    let (_dir, lake) = temp_lake();
    lake.create_table(
        "sales",
        "order lines",
        TableSchema::new(vec![
            col("order id", DataType::Int64, false),
            col("full name", DataType::String, true),
        ]),
    )
    .expect("create spaced table");
    lake.append(
        "sales",
        "order lines",
        vec![vec![json!(1), json!("Ada Lovelace")]],
    )
    .expect("append");
    let data = lake.read("sales", "order lines").expect("read");
    assert_eq!(data.rows[0][1], json!("Ada Lovelace"));

    let result = lake
        .query(
            "SELECT \"order id\", upper(\"full name\") AS person FROM \"order lines\"",
            10,
        )
        .expect("query spaced");
    assert_eq!(result.rows[0][1], json!("ADA LOVELACE"));

    // Direct expression evaluation accepts the same quoted identifiers.
    let value = evaluate(
        "\"full name\" = 'Ada Lovelace'",
        &TableSchema::new(vec![
            col("order id", DataType::Int64, false),
            col("full name", DataType::String, true),
        ]),
        &[json!(1), json!("Ada Lovelace")],
    )
    .unwrap();
    assert_eq!(value, json!(true));
}

#[test]
fn create_and_drop_table_lifecycle() {
    let (_dir, lake) = temp_lake();
    let info = lake
        .create_table(
            "sales",
            "temp",
            TableSchema::new(vec![col("x", DataType::Int64, true)]),
        )
        .expect("create");
    assert_eq!(info.version, 0);
    assert!(lake.table_exists("sales", "temp"));
    let again = lake
        .create_table(
            "sales",
            "temp",
            TableSchema::new(vec![col("x", DataType::Int64, true)]),
        )
        .unwrap_err();
    assert!(
        message(&again).contains("already exists"),
        "{}",
        message(&again)
    );
    lake.drop_table("sales", "temp").expect("drop");
    assert!(!lake.table_exists("sales", "temp"));
    let missing = lake.drop_table("sales", "temp").unwrap_err();
    assert!(
        message(&missing).contains("does not exist"),
        "{}",
        message(&missing)
    );
}
