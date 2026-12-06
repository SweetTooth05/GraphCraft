use std::fs::OpenOptions;
use std::io::Write;
use std::time::{Duration, Instant};

use graphcraft_lake::{ColumnDef, DataType, Lake, TableSchema};
use graphcraft_streams::{NewStream, StreamRuntime};
use serde_json::{Value, json};
use tempfile::TempDir;

fn open_lake() -> (TempDir, Lake) {
    let dir = tempfile::tempdir().expect("tempdir");
    let lake = Lake::open(dir.path()).expect("open lake");
    (dir, lake)
}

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

fn stream(name: &str, schema: TableSchema) -> NewStream {
    NewStream {
        name: name.to_string(),
        database: "events".to_string(),
        table: "orders".to_string(),
        schema,
        // Long enough that the background flusher never fires in these tests.
        flush_interval_ms: 60_000,
        max_batch: 500,
    }
}

fn column_index(schema: &TableSchema, name: &str) -> usize {
    schema
        .column(name)
        .unwrap_or_else(|| panic!("column {name} missing from {:?}", schema.names()))
        .0
}

fn event_rows(lake: &Lake) -> Vec<Vec<Value>> {
    lake.read("events", "orders").expect("read target").rows
}

#[test]
fn create_push_flush_lands_rows() {
    let (_dir, lake) = open_lake();
    let runtime = StreamRuntime::open(lake).expect("runtime");
    let status = runtime
        .create(stream(
            "orders",
            schema(&[
                ("id", DataType::Int64),
                ("name", DataType::String),
                ("amount", DataType::Float64),
            ]),
        ))
        .expect("create");
    assert_eq!(status.pending, 0);
    assert_eq!(status.committed_events, 0);

    let pushed = runtime
        .push(
            "orders",
            vec![
                json!({"id": 1, "name": "alpha", "amount": 1.5}),
                json!({"id": 2, "name": "beta", "amount": 2.5}),
                json!({"id": 3, "name": "gamma", "amount": 3.5}),
            ],
        )
        .expect("push");
    assert_eq!(pushed.accepted, 3);
    assert_eq!(pushed.pending, 3);
    assert_eq!(pushed.seq_from, 1);
    assert_eq!(pushed.seq_to, 3);

    let status = runtime.status("orders").expect("status");
    assert_eq!(status.pending, 3);
    assert_eq!(status.total_events, 3);
    assert_eq!(status.committed_events, 0);

    let appended = runtime.flush("orders").expect("flush");
    assert_eq!(appended.rows, 3);

    let data = runtime.lake().read("events", "orders").expect("read");
    assert_eq!(data.rows.len(), 3);
    let names = data.schema.names();
    assert!(names.iter().any(|name| name == "_ingest_ts"));
    assert!(names.iter().any(|name| name == "_stream"));
    assert_eq!(names.len(), 5);

    let id = column_index(&data.schema, "id");
    let name = column_index(&data.schema, "name");
    let amount = column_index(&data.schema, "amount");
    let stream_name = column_index(&data.schema, "_stream");
    let ingest = column_index(&data.schema, "_ingest_ts");
    assert_eq!(data.rows[0][id], json!(1));
    assert_eq!(data.rows[0][name], json!("alpha"));
    assert_eq!(data.rows[0][amount], json!(1.5));
    assert_eq!(data.rows[0][stream_name], json!("orders"));
    assert!(data.rows[0][ingest].as_str().unwrap().contains('T'));

    let status = runtime.status("orders").expect("status");
    assert_eq!(status.pending, 0);
    assert_eq!(status.committed_events, 3);
    assert_eq!(status.total_events, 3);
    assert!(status.last_flush_at.is_some());
    assert!(status.last_error.is_none());

    let wal = std::fs::read_to_string(
        runtime
            .lake()
            .root()
            .join("streams")
            .join("orders")
            .join("wal.jsonl"),
    )
    .expect("wal");
    assert!(
        wal.trim().is_empty(),
        "WAL should be empty after flush: {wal}"
    );
}

#[test]
fn wal_and_recent_survive_reopen() {
    let (dir, lake) = open_lake();
    {
        let runtime = StreamRuntime::open(lake).expect("runtime");
        runtime
            .create(stream(
                "orders",
                schema(&[("id", DataType::Int64), ("amount", DataType::Float64)]),
            ))
            .expect("create");
        runtime
            .push(
                "orders",
                vec![
                    json!({"id": 1, "amount": 10.0}),
                    json!({"id": 2, "amount": 20.0}),
                ],
            )
            .expect("push");
        assert_eq!(runtime.status("orders").unwrap().pending, 2);
        // Drop stops the flusher with the WAL still holding both events.
    }

    let lake = Lake::open(dir.path()).expect("reopen lake");
    let runtime = StreamRuntime::open(lake).expect("reopen runtime");
    let status = runtime.status("orders").expect("status after reopen");
    assert_eq!(status.pending, 2);
    assert_eq!(status.total_events, 2);
    assert_eq!(status.committed_events, 0);

    let recent = runtime.recent("orders", 0, 10).expect("recent");
    assert_eq!(recent.len(), 2);
    assert_eq!(recent[0].seq, 1);
    assert_eq!(recent[1].seq, 2);
    assert_eq!(recent[0].event["id"], json!(1));

    let appended = runtime.flush("orders").expect("flush after reopen");
    assert_eq!(appended.rows, 2);

    // A flush persists the live tail, a later push is recovered from the WAL,
    // and reopening again sees both without double counting.
    runtime
        .push("orders", vec![json!({"id": 3, "amount": 30.0})])
        .expect("push 3");
    drop(runtime);

    let lake = Lake::open(dir.path()).expect("third open");
    let runtime = StreamRuntime::open(lake).expect("third runtime");
    let status = runtime.status("orders").expect("status");
    assert_eq!(status.pending, 1);
    assert_eq!(status.committed_events, 2);
    assert_eq!(status.total_events, 3);
    let recent = runtime.recent("orders", 0, 10).expect("recent");
    assert_eq!(
        recent.iter().map(|event| event.seq).collect::<Vec<_>>(),
        vec![1, 2, 3]
    );
    runtime.flush("orders").expect("final flush");
    assert_eq!(event_rows(runtime.lake()).len(), 3);
}

#[test]
fn schema_coercion_drops_unknown_fields() {
    let (_dir, lake) = open_lake();
    let runtime = StreamRuntime::open(lake).expect("runtime");
    runtime
        .create(stream(
            "orders",
            schema(&[
                ("id", DataType::Int64),
                ("amount", DataType::Float64),
                ("active", DataType::Boolean),
                ("label", DataType::String),
            ]),
        ))
        .expect("create");

    runtime
        .push(
            "orders",
            vec![
                json!({
                    "id": "42",
                    "amount": 3,
                    "active": "true",
                    "label": 123,
                    "extra": "must be dropped"
                }),
                json!({"id": 7, "active": false}),
            ],
        )
        .expect("push");
    runtime.flush("orders").expect("flush");

    let data = runtime.lake().read("events", "orders").expect("read");
    let names = data.schema.names();
    assert!(!names.iter().any(|name| name == "extra"));
    let id = column_index(&data.schema, "id");
    let amount = column_index(&data.schema, "amount");
    let active = column_index(&data.schema, "active");
    let label = column_index(&data.schema, "label");

    assert_eq!(data.rows[0][id], json!(42));
    assert_eq!(data.rows[0][amount], json!(3.0));
    assert_eq!(data.rows[0][active], json!(true));
    assert_eq!(data.rows[0][label], json!("123"));
    assert_eq!(data.rows[1][id], json!(7));
    assert_eq!(data.rows[1][amount], Value::Null);
    assert_eq!(data.rows[1][active], json!(false));
    assert_eq!(data.rows[1][label], Value::Null);
}

#[test]
fn recent_is_ordered_and_filtered_by_sequence() {
    let (_dir, lake) = open_lake();
    let runtime = StreamRuntime::open(lake).expect("runtime");
    runtime
        .create(stream("orders", schema(&[("id", DataType::Int64)])))
        .expect("create");
    runtime
        .push("orders", (1..=5).map(|id| json!({"id": id})).collect())
        .expect("push");

    let first = runtime.recent("orders", 0, 2).expect("recent");
    assert_eq!(
        first.iter().map(|event| event.seq).collect::<Vec<_>>(),
        vec![1, 2]
    );
    let after = runtime.recent("orders", 3, 10).expect("recent");
    assert_eq!(
        after.iter().map(|event| event.seq).collect::<Vec<_>>(),
        vec![4, 5]
    );
    assert!(runtime.recent("orders", 99, 10).unwrap().is_empty());

    runtime.flush("orders").expect("flush");
    let after_flush = runtime.recent("orders", 0, 10).expect("recent");
    assert_eq!(after_flush.len(), 5);
    assert_eq!(after_flush[4].event["id"], json!(5));
}

#[test]
fn background_flusher_commits_due_batches() {
    let (_dir, lake) = open_lake();
    let runtime = StreamRuntime::open(lake).expect("runtime");
    let mut spec = stream("orders", schema(&[("id", DataType::Int64)]));
    spec.flush_interval_ms = 50;
    spec.max_batch = 1;
    runtime.create(spec).expect("create");
    runtime
        .push("orders", (1..=3).map(|id| json!({"id": id})).collect())
        .expect("push");

    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let status = runtime.status("orders").expect("status");
        if status.committed_events == 3 {
            assert_eq!(status.pending, 0);
            break;
        }
        assert!(
            Instant::now() < deadline,
            "background flusher did not commit, status: {status:?}"
        );
        std::thread::sleep(Duration::from_millis(25));
    }
    assert_eq!(event_rows(runtime.lake()).len(), 3);
}

#[test]
fn flush_honours_max_batch() {
    let (_dir, lake) = open_lake();
    let runtime = StreamRuntime::open(lake).expect("runtime");
    let mut spec = stream("orders", schema(&[("id", DataType::Int64)]));
    spec.max_batch = 2;
    runtime.create(spec).expect("create");
    runtime
        .push("orders", (1..=5).map(|id| json!({"id": id})).collect())
        .expect("push");

    assert_eq!(runtime.flush("orders").expect("flush 1").rows, 2);
    assert_eq!(runtime.status("orders").unwrap().pending, 3);
    assert_eq!(runtime.flush("orders").expect("flush 2").rows, 2);
    assert_eq!(runtime.status("orders").unwrap().pending, 1);
    assert_eq!(runtime.flush("orders").expect("flush 3").rows, 1);
    assert_eq!(runtime.status("orders").unwrap().pending, 0);
    assert_eq!(event_rows(runtime.lake()).len(), 5);
}

#[test]
fn delete_removes_stream_but_keeps_table() {
    let (_dir, lake) = open_lake();
    let runtime = StreamRuntime::open(lake).expect("runtime");
    runtime
        .create(stream("orders", schema(&[("id", DataType::Int64)])))
        .expect("create");
    runtime
        .push("orders", vec![json!({"id": 1})])
        .expect("push");

    let dir = runtime.lake().root().join("streams").join("orders");
    assert!(dir.exists());
    runtime.delete("orders").expect("delete");
    assert!(!dir.exists());
    assert!(runtime.lake().table_exists("events", "orders"));
    assert!(runtime.status("orders").is_err());
    assert!(runtime.push("orders", vec![json!({"id": 2})]).is_err());
    assert!(runtime.flush("orders").is_err());
    assert!(runtime.recent("orders", 0, 10).is_err());
    assert!(runtime.delete("orders").is_err());
}

#[test]
fn unknown_streams_and_duplicates_are_rejected() {
    let (_dir, lake) = open_lake();
    let runtime = StreamRuntime::open(lake).expect("runtime");
    assert!(runtime.status("nope").is_err());
    assert!(runtime.push("nope", vec![json!({"id": 1})]).is_err());
    assert!(runtime.recent("nope", 0, 10).is_err());
    assert!(runtime.flush("nope").is_err());
    assert!(runtime.delete("nope").is_err());

    runtime
        .create(stream("orders", schema(&[("id", DataType::Int64)])))
        .expect("create");
    let error = runtime
        .create(stream("orders", schema(&[("id", DataType::Int64)])))
        .expect_err("duplicate must fail");
    assert!(error.message().contains("already exists"));

    assert!(
        runtime
            .push("orders", vec![json!("not an object")])
            .is_err()
    );
    assert!(runtime.push("orders", vec![json!([1, 2, 3])]).is_err());
    assert_eq!(runtime.status("orders").unwrap().pending, 0);
}

#[test]
fn corrupt_wal_lines_are_ignored() {
    let (dir, lake) = open_lake();
    {
        let runtime = StreamRuntime::open(lake).expect("runtime");
        runtime
            .create(stream("orders", schema(&[("id", DataType::Int64)])))
            .expect("create");
        runtime
            .push("orders", vec![json!({"id": 1})])
            .expect("push");
    }

    let wal = dir.path().join("streams").join("orders").join("wal.jsonl");
    let mut file = OpenOptions::new()
        .append(true)
        .open(&wal)
        .expect("open wal");
    // No trailing newline: the next push must separate itself from this torn
    // line instead of gluing a valid record onto it.
    write!(file, "{{ this is not json").expect("write garbage");
    file.sync_all().expect("sync");
    drop(file);

    {
        let lake = Lake::open(dir.path()).expect("reopen lake");
        let runtime = StreamRuntime::open(lake).expect("reopen runtime");
        let status = runtime.status("orders").expect("status");
        assert_eq!(status.pending, 1);
        assert_eq!(status.total_events, 1);
        assert_eq!(runtime.recent("orders", 0, 10).unwrap().len(), 1);
        runtime
            .push("orders", vec![json!({"id": 2})])
            .expect("push after torn line");
    }

    let lake = Lake::open(dir.path()).expect("third lake");
    let runtime = StreamRuntime::open(lake).expect("third runtime");
    assert_eq!(runtime.status("orders").expect("status").pending, 2);
    let recent = runtime.recent("orders", 0, 10).expect("recent");
    assert_eq!(
        recent.iter().map(|event| event.seq).collect::<Vec<_>>(),
        vec![1, 2]
    );
    assert_eq!(runtime.flush("orders").expect("flush").rows, 2);
    assert_eq!(event_rows(runtime.lake()).len(), 2);
}

#[test]
fn list_is_sorted_and_reports_counters() {
    let (_dir, lake) = open_lake();
    let runtime = StreamRuntime::open(lake).expect("runtime");
    runtime
        .create(stream("zulu", schema(&[("id", DataType::Int64)])))
        .expect("create zulu");
    let mut alpha = stream("alpha", schema(&[("id", DataType::Int64)]));
    alpha.table = "alpha_events".to_string();
    runtime.create(alpha).expect("create alpha");
    runtime.push("alpha", vec![json!({"id": 1})]).expect("push");

    let list = runtime.list().expect("list");
    assert_eq!(
        list.iter()
            .map(|status| status.spec.name.as_str())
            .collect::<Vec<_>>(),
        vec!["alpha", "zulu"]
    );
    let alpha = list
        .iter()
        .find(|status| status.spec.name == "alpha")
        .unwrap();
    assert_eq!(alpha.pending, 1);
    assert_eq!(alpha.total_events, 1);
}
