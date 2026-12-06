//! The Delta Lake storage engine: Parquet data files plus `_delta_log` commits.
//!
//! Protocol choices, deliberately boring and stable:
//!
//! * Version 0 of a table writes three actions: `commitInfo`, `protocol`
//!   (`minReaderVersion` 1, `minWriterVersion` 2) and `metaData` with a Spark
//!   `schemaString`.
//! * Every later commit is one JSON object per line, using `add` and/or
//!   `remove` actions. The newest fully written log file wins.
//! * Data files are written and closed *before* the log file is created. The
//!   log file is created with `create_new`, so a version is never overwritten
//!   and two writers racing for the same version cannot both win.
//! * `remove` is a logical delete. Old Parquet files are left in place so
//!   versioned reads (`read_version`) keep working; `DROP TABLE` removes the
//!   directory.
//! * `stats` is the Delta JSON string form and carries `numRecords`, which is
//!   what the catalog uses for row counts without scanning the table.
//! * Checkpoints are not written. If a directory contains checkpoint files and
//!   still has log version 0, they are ignored and the JSON log is replayed;
//!   a checkpoint without the early log versions is an error rather than a
//!   silently incomplete table.

use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use arrow_array::builder::{
    BooleanBuilder, Date32Builder, Float64Builder, Int64Builder, StringBuilder,
    TimestampMicrosecondBuilder,
};
use arrow_array::{
    Array, ArrayRef, BooleanArray, Date32Array, Float32Array, Float64Array, Int8Array, Int16Array,
    Int32Array, Int64Array, LargeStringArray, RecordBatch, StringArray, StringViewArray,
    TimestampMicrosecondArray, TimestampMillisecondArray, TimestampNanosecondArray,
    TimestampSecondArray, UInt8Array, UInt16Array, UInt32Array, UInt64Array,
};
use arrow_schema::{DataType as ArrowDataType, Field, Schema as ArrowSchema, SchemaRef, TimeUnit};
use parquet::arrow::ArrowWriter;
use parquet::arrow::arrow_reader::ParquetRecordBatchReaderBuilder;
use parquet::basic::Compression;
use parquet::file::properties::WriterProperties;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::error::LakeError;
use crate::schema::{
    ColumnDef, DataType, TableSchema, format_date_days, format_timestamp_micros,
    format_unix_millis, parse_date_days, parse_timestamp_micros, parse_timestamp_string,
};

/// A Parquet file currently referenced by the Delta log.
#[derive(Debug, Clone)]
pub(crate) struct ActiveFile {
    pub path: String,
    pub size: u64,
    pub rows: u64,
}

/// The replayed state of a table at one log version.
#[derive(Debug, Clone)]
pub(crate) struct DeltaState {
    pub version: u64,
    pub schema: TableSchema,
    pub files: Vec<ActiveFile>,
    pub last_commit_at: i64,
    pub last_operation: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WriteMode {
    Append,
    Overwrite,
}

#[derive(Debug, Clone)]
struct DataFile {
    path: String,
    size: u64,
    rows: u64,
}

pub(crate) fn log_dir(table_dir: &Path) -> PathBuf {
    table_dir.join("_delta_log")
}

pub(crate) fn now_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Human-readable "last commit" descriptor shown in the catalog.
pub(crate) fn format_last_commit(version: u64, operation: &str, ts: i64) -> String {
    if ts > 0 {
        format!("v{version} {operation} at {}", format_unix_millis(ts))
    } else {
        format!("v{version} {operation}")
    }
}

fn version_file_name(version: u64) -> String {
    format!("{version:020}.json")
}

/// List the JSON log versions present in a table, sorted ascending.
fn log_versions(table_dir: &Path) -> Result<Vec<(u64, PathBuf)>, LakeError> {
    let dir = log_dir(table_dir);
    if !dir.is_dir() {
        return Err(LakeError::not_found(format!(
            "table directory '{}' has no _delta_log",
            table_dir.display()
        )));
    }
    let mut versions = Vec::new();
    for entry in fs::read_dir(&dir)? {
        let entry = entry?;
        if !entry.file_type()?.is_file() {
            continue;
        }
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        let Some(stem) = name.strip_suffix(".json") else {
            continue;
        };
        if stem.len() != 20 || !stem.bytes().all(|b| b.is_ascii_digit()) {
            // Ignore _last_checkpoint, checkpoints, crc files, etc.
            continue;
        }
        if let Ok(version) = stem.parse::<u64>() {
            versions.push((version, entry.path()));
        }
    }
    versions.sort_by_key(|(v, _)| *v);
    Ok(versions)
}

/// Replay the JSON log (optionally only through `upto`) into an active state.
pub(crate) fn read_state(table_dir: &Path, upto: Option<u64>) -> Result<DeltaState, LakeError> {
    let versions = log_versions(table_dir)?;
    if versions.is_empty() {
        return Err(LakeError::not_found(format!(
            "Delta log in '{}' has no commit files",
            table_dir.display()
        )));
    }
    if versions[0].0 != 0 {
        return Err(LakeError::invalid(format!(
            "Delta log in '{}' starts at version {}; checkpoints without early log versions are not supported",
            table_dir.display(),
            versions[0].0
        )));
    }

    let upper = upto.unwrap_or(u64::MAX);
    let mut expected = 0u64;
    let mut last_version = None;
    let mut schema: Option<TableSchema> = None;
    let mut files: Vec<ActiveFile> = Vec::new();
    let mut last_commit_at = 0i64;
    let mut last_operation = String::from("CREATE TABLE");

    for (version, path) in &versions {
        let version = *version;
        if version > upper {
            break;
        }
        if version != expected {
            return Err(LakeError::invalid(format!(
                "missing Delta log version {expected} in '{}' (found {} after {})",
                table_dir.display(),
                version,
                expected.saturating_sub(1)
            )));
        }
        let file = File::open(path)?;
        let reader = BufReader::new(file);
        for (line_no, line) in reader.lines().enumerate() {
            let line = line?;
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            let action: Value = serde_json::from_str(line).map_err(|err| {
                LakeError::invalid(format!(
                    "malformed JSON in {} at line {}: {err}",
                    path.display(),
                    line_no + 1
                ))
            })?;
            apply_action(
                &action,
                &mut schema,
                &mut files,
                &mut last_commit_at,
                &mut last_operation,
            )?;
        }
        last_version = Some(version);
        expected = version + 1;
    }

    if let Some(wanted) = upto {
        match last_version {
            Some(latest) if latest >= wanted => {}
            Some(latest) => {
                return Err(LakeError::not_found(format!(
                    "table version {wanted} does not exist in '{}' (latest is {latest})",
                    table_dir.display()
                )));
            }
            None => {
                return Err(LakeError::not_found(format!(
                    "table version {wanted} does not exist in '{}'",
                    table_dir.display()
                )));
            }
        }
    }

    let schema = schema.ok_or_else(|| {
        LakeError::invalid(format!(
            "Delta log in '{}' has no metaData action",
            table_dir.display()
        ))
    })?;
    Ok(DeltaState {
        version: last_version.unwrap_or(0),
        schema,
        files,
        last_commit_at,
        last_operation,
    })
}

fn apply_action(
    action: &Value,
    schema: &mut Option<TableSchema>,
    files: &mut Vec<ActiveFile>,
    last_commit_at: &mut i64,
    last_operation: &mut String,
) -> Result<(), LakeError> {
    if let Some(meta) = action.get("metaData") {
        let schema_string = meta
            .get("schemaString")
            .ok_or_else(|| LakeError::invalid("metaData action is missing schemaString"))?;
        let parsed = TableSchema::from_delta_json(schema_string)?;
        *schema = Some(parsed);
    } else if let Some(add) = action.get("add") {
        let path = add
            .get("path")
            .and_then(Value::as_str)
            .ok_or_else(|| LakeError::invalid("add action is missing path"))?;
        let size = add.get("size").and_then(Value::as_u64).unwrap_or(0);
        let rows = add
            .get("stats")
            .map(stats_row_count)
            .transpose()?
            .unwrap_or(0);
        // An add for an already-active path replaces the file entry.
        files.retain(|f| f.path != path);
        files.push(ActiveFile {
            path: path.to_string(),
            size,
            rows,
        });
    } else if let Some(remove) = action.get("remove") {
        if let Some(path) = remove.get("path").and_then(Value::as_str) {
            files.retain(|f| f.path != path);
        }
    } else if let Some(info) = action.get("commitInfo") {
        if let Some(ts) = info.get("timestamp").and_then(Value::as_i64) {
            *last_commit_at = ts;
        }
        if let Some(op) = info.get("operation").and_then(Value::as_str) {
            *last_operation = op.to_string();
        }
    }
    // `protocol`, `txn`, `domainMetadata`, `cdc` and future actions are safely
    // ignored: they do not change the active file set.
    Ok(())
}

fn stats_row_count(stats: &Value) -> Result<u64, LakeError> {
    let parsed;
    let stats = match stats {
        Value::String(s) => {
            parsed = serde_json::from_str::<Value>(s)?;
            &parsed
        }
        other => other,
    };
    Ok(stats.get("numRecords").and_then(Value::as_u64).unwrap_or(0))
}

/// Write a brand-new Delta table (version 0).
pub(crate) fn create_table(table_dir: &Path, schema: &TableSchema) -> Result<(), LakeError> {
    if schema.columns.is_empty() {
        return Err(LakeError::invalid("a table must have at least one column"));
    }
    validate_schema(schema)?;
    let log = log_dir(table_dir);
    fs::create_dir_all(&log)?;
    let path = log.join(version_file_name(0));
    if path.exists() {
        return Err(LakeError::AlreadyExists(format!(
            "table '{}' already has a Delta log",
            table_dir.display()
        )));
    }
    let ts = now_millis();
    let actions = vec![
        commit_info("CREATE TABLE", json!({}), 0, ts),
        json!({"protocol": {"minReaderVersion": 1, "minWriterVersion": 2}}),
        metadata_action(schema, ts),
    ];
    match try_commit_version(table_dir, 0, &actions)? {
        true => Ok(()),
        false => Err(LakeError::AlreadyExists(format!(
            "table '{}' already has a Delta log",
            table_dir.display()
        ))),
    }
}

fn metadata_action(schema: &TableSchema, ts: i64) -> Value {
    let schema_string = serde_json::to_string(&schema.to_delta_json())
        .expect("schema JSON serialisation cannot fail");
    json!({
        "metaData": {
            "id": Uuid::new_v4().to_string(),
            "format": {"provider": "parquet", "options": {}},
            "schemaString": schema_string,
            "partitionColumns": [],
            "configuration": {},
            "createdTime": ts
        }
    })
}

fn commit_info(operation: &str, parameters: Value, version: u64, ts: i64) -> Value {
    json!({
        "commitInfo": {
            "timestamp": ts,
            "operation": operation,
            "operationParameters": parameters,
            "engineInfo": concat!("graphcraft-lake/", env!("CARGO_PKG_VERSION")),
            "version": version
        }
    })
}

fn add_action(file: &DataFile, ts: i64) -> Value {
    let stats = serde_json::to_string(&json!({"numRecords": file.rows}))
        .expect("stats JSON serialisation cannot fail");
    json!({
        "add": {
            "path": file.path,
            "partitionValues": {},
            "size": file.size,
            "modificationTime": ts,
            "dataChange": true,
            "stats": stats
        }
    })
}

fn remove_action(path: &str, ts: i64) -> Value {
    json!({
        "remove": {
            "path": path,
            "deletionTimestamp": ts,
            "dataChange": true,
            "extendedFileMetadata": false
        }
    })
}

/// Atomically-ish create one numbered log file. Returns `false` when another
/// writer already created that version (the caller should retry at the next
/// version). The file is written with `create_new`, never truncated.
fn try_commit_version(
    table_dir: &Path,
    version: u64,
    actions: &[Value],
) -> Result<bool, LakeError> {
    let log = log_dir(table_dir);
    fs::create_dir_all(&log)?;
    let path = log.join(version_file_name(version));
    let file = match OpenOptions::new().write(true).create_new(true).open(&path) {
        Ok(file) => file,
        Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => return Ok(false),
        Err(err) => return Err(LakeError::Io(err)),
    };
    let result = write_actions(file, actions);
    if result.is_err() {
        // A partially written log must not be mistaken for a valid version.
        let _ = fs::remove_file(&path);
    }
    result.map(|_| true)
}

fn write_actions(mut file: File, actions: &[Value]) -> Result<(), LakeError> {
    let mut buffer = Vec::new();
    for action in actions {
        serde_json::to_writer(&mut buffer, action)?;
        buffer.push(b'\n');
    }
    file.write_all(&buffer)?;
    file.flush()?;
    file.sync_all()?;
    Ok(())
}

/// Write one Parquet data file and return its Delta `add` descriptor.
fn write_parquet(
    table_dir: &Path,
    schema: &TableSchema,
    rows: &[Vec<Value>],
) -> Result<DataFile, LakeError> {
    let normalized = coerce_rows(schema, rows)?;
    let arrow_schema = arrow_schema(schema);
    let arrays = build_arrays(schema, &normalized)?;
    let batch = RecordBatch::try_new(arrow_schema.clone(), arrays)
        .map_err(|err| LakeError::Arrow(format!("building record batch: {err}")))?;

    let file_name = format!("part-{}.snappy.parquet", Uuid::new_v4());
    let path = table_dir.join(&file_name);
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)?;
    // ArrowWriter currently writes to &mut W, so buffer through the File.
    let props = WriterProperties::builder()
        .set_compression(Compression::SNAPPY)
        .set_created_by(format!("graphcraft-lake {}", env!("CARGO_PKG_VERSION")))
        .build();
    let result = (|| -> Result<(), LakeError> {
        let mut writer = ArrowWriter::try_new(&mut file, arrow_schema, Some(props))
            .map_err(|err| LakeError::Parquet(err.to_string()))?;
        writer
            .write(&batch)
            .map_err(|err| LakeError::Parquet(err.to_string()))?;
        writer
            .close()
            .map_err(|err| LakeError::Parquet(err.to_string()))?;
        file.flush()?;
        file.sync_all()?;
        Ok(())
    })();
    if let Err(err) = result {
        let _ = fs::remove_file(&path);
        return Err(err);
    }
    let size = fs::metadata(&path)?.len();
    Ok(DataFile {
        path: file_name,
        size,
        rows: rows.len() as u64,
    })
}

/// Append or overwrite rows. Parquet is written first; the commit then retries
/// with the next version if another process won the race.
pub(crate) fn write_rows(
    table_dir: &Path,
    schema: &TableSchema,
    rows: Vec<Vec<Value>>,
    mode: WriteMode,
) -> Result<(usize, u64, usize), LakeError> {
    let data_file = if rows.is_empty() {
        None
    } else {
        Some(write_parquet(table_dir, schema, &rows)?)
    };
    let rows_written = rows.len();
    let file_count = usize::from(data_file.is_some());
    let operation = match mode {
        WriteMode::Append => "APPEND",
        WriteMode::Overwrite => "OVERWRITE",
    };

    for attempt in 0..10 {
        let state = read_state(table_dir, None)?;
        let version = state.version + 1;
        let ts = now_millis();
        let parameters = match mode {
            WriteMode::Append => json!({"mode": "append", "numRows": rows_written}),
            WriteMode::Overwrite => {
                json!({"mode": "overwrite", "numRows": rows_written, "numRemovedFiles": state.files.len()})
            }
        };
        let mut actions = vec![commit_info(operation, parameters, version, ts)];
        if mode == WriteMode::Overwrite {
            for file in &state.files {
                actions.push(remove_action(&file.path, ts));
            }
        }
        if let Some(file) = &data_file {
            actions.push(add_action(file, ts));
        }
        if try_commit_version(table_dir, version, &actions)? {
            return Ok((rows_written, version, file_count));
        }
        // Another writer created this version between our replay and commit.
        // Replay again and retry; the data file itself is safe to reuse.
        if attempt < 9 {
            std::thread::sleep(Duration::from_millis(10 + attempt as u64 * 5));
        }
    }

    if let Some(file) = &data_file {
        let _ = fs::remove_file(table_dir.join(&file.path));
    }
    Err(LakeError::invalid(
        "could not commit: too many concurrent writers for this table",
    ))
}

/// Read all active files, or the first `limit` rows when supplied.
pub(crate) fn read_rows(
    table_dir: &Path,
    state: &DeltaState,
    limit: Option<usize>,
) -> Result<Vec<Vec<Value>>, LakeError> {
    if limit == Some(0) {
        return Ok(Vec::new());
    }
    let schema = &state.schema;
    let mut rows = Vec::new();
    for file in &state.files {
        let path = resolve_data_path(table_dir, &file.path)?;
        let handle = File::open(&path)?;
        let builder = ParquetRecordBatchReaderBuilder::try_new(handle)
            .map_err(|err| LakeError::Parquet(format!("opening {}: {err}", path.display())))?;
        let reader = builder
            .with_batch_size(8192)
            .build()
            .map_err(|err| LakeError::Parquet(format!("reading {}: {err}", path.display())))?;
        for batch in reader {
            let batch = batch
                .map_err(|err| LakeError::Parquet(format!("reading {}: {err}", path.display())))?;
            let mapping = batch_column_mapping(schema, &batch);
            for row_idx in 0..batch.num_rows() {
                let mut row = Vec::with_capacity(schema.columns.len());
                for (col_idx, column) in schema.columns.iter().enumerate() {
                    let value = match mapping[col_idx] {
                        Some(batch_idx) => {
                            arrow_value(batch.column(batch_idx).as_ref(), row_idx, column)?
                        }
                        None => Value::Null,
                    };
                    row.push(value);
                }
                rows.push(row);
                if let Some(limit) = limit
                    && rows.len() >= limit
                {
                    return Ok(rows);
                }
            }
        }
    }
    Ok(rows)
}

fn resolve_data_path(table_dir: &Path, stored: &str) -> Result<PathBuf, LakeError> {
    let path = Path::new(stored);
    if path.is_absolute() {
        return Ok(path.to_path_buf());
    }
    if path
        .components()
        .any(|component| matches!(component, Component::ParentDir))
    {
        return Err(LakeError::invalid(format!(
            "Delta add action path '{stored}' escapes the table directory"
        )));
    }
    Ok(table_dir.join(path))
}

fn batch_column_mapping(schema: &TableSchema, batch: &RecordBatch) -> Vec<Option<usize>> {
    let fields = batch.schema();
    let names: HashMap<String, usize> = fields
        .fields()
        .iter()
        .enumerate()
        .map(|(idx, field)| (field.name().to_ascii_lowercase(), idx))
        .collect();
    schema
        .columns
        .iter()
        .map(|column| names.get(&column.name.to_ascii_lowercase()).copied())
        .collect()
}

fn arrow_schema(schema: &TableSchema) -> SchemaRef {
    let fields: Vec<Field> = schema
        .columns
        .iter()
        .map(|column| {
            Field::new(
                column.name.clone(),
                arrow_type(column.data_type),
                column.nullable,
            )
        })
        .collect();
    Arc::new(ArrowSchema::new(fields))
}

fn arrow_type(data_type: DataType) -> ArrowDataType {
    match data_type {
        DataType::Boolean => ArrowDataType::Boolean,
        DataType::Int64 => ArrowDataType::Int64,
        DataType::Float64 => ArrowDataType::Float64,
        DataType::String => ArrowDataType::Utf8,
        DataType::Date => ArrowDataType::Date32,
        DataType::Timestamp => ArrowDataType::Timestamp(TimeUnit::Microsecond, None),
        DataType::Json => ArrowDataType::Utf8,
    }
}

fn validate_schema(schema: &TableSchema) -> Result<(), LakeError> {
    let mut seen = Vec::with_capacity(schema.columns.len());
    for column in &schema.columns {
        validate_column_name(&column.name)?;
        if seen
            .iter()
            .any(|name: &String| name.eq_ignore_ascii_case(&column.name))
        {
            return Err(LakeError::invalid(format!(
                "duplicate column name '{}'",
                column.name
            )));
        }
        seen.push(column.name.clone());
    }
    Ok(())
}

/// Database and table directory names stay path-safe across platforms. Spaces
/// and dots are allowed because Spark tables commonly use them, but separators,
/// control characters and Windows-reserved punctuation are rejected rather than
/// escaped.
pub(crate) fn validate_identifier(name: &str, what: &str) -> Result<(), LakeError> {
    if name.is_empty() {
        return Err(LakeError::invalid(format!("{what} name cannot be empty")));
    }
    if name == "." || name == ".." {
        return Err(LakeError::invalid(format!(
            "{what} name '{name}' is not allowed"
        )));
    }
    if name.starts_with('.') || name.trim() != name {
        return Err(LakeError::invalid(format!(
            "{what} name '{name}' may not start with '.' or have surrounding whitespace"
        )));
    }
    if name.ends_with('.') || name.ends_with(' ') {
        return Err(LakeError::invalid(format!(
            "{what} name '{name}' may not end with '.' or a space"
        )));
    }
    if name.chars().any(|c| {
        c.is_control() || matches!(c, '/' | '\\' | '<' | '>' | ':' | '"' | '|' | '?' | '*')
    }) {
        return Err(LakeError::invalid(format!(
            "{what} name '{name}' contains a character that is not safe in a path"
        )));
    }
    Ok(())
}

/// Column names are data, not filesystem paths, so Delta/Spark names with
/// spaces or punctuation are accepted. Only empty/control names are rejected.
pub(crate) fn validate_column_name(name: &str) -> Result<(), LakeError> {
    if name.trim().is_empty() {
        return Err(LakeError::invalid("column name cannot be empty"));
    }
    if name.chars().any(char::is_control) {
        return Err(LakeError::invalid(format!(
            "column name '{name}' contains a control character"
        )));
    }
    Ok(())
}

/// Coerce every wire value into the physical representation of its column.
fn coerce_rows(schema: &TableSchema, rows: &[Vec<Value>]) -> Result<Vec<Vec<Value>>, LakeError> {
    let mut out = Vec::with_capacity(rows.len());
    for (row_idx, row) in rows.iter().enumerate() {
        if row.len() != schema.columns.len() {
            return Err(LakeError::invalid(format!(
                "row {} has {} values but table has {} columns",
                row_idx + 1,
                row.len(),
                schema.columns.len()
            )));
        }
        let mut normalized = Vec::with_capacity(row.len());
        for (column, value) in schema.columns.iter().zip(row.iter()) {
            if value.is_null() {
                if !column.nullable {
                    return Err(LakeError::invalid(format!(
                        "row {} has null for non-nullable column '{}'",
                        row_idx + 1,
                        column.name
                    )));
                }
                normalized.push(Value::Null);
            } else {
                normalized.push(coerce_value(value, column).map_err(|err| {
                    LakeError::invalid(format!(
                        "row {}, column '{}': {}",
                        row_idx + 1,
                        column.name,
                        err.message()
                    ))
                })?);
            }
        }
        out.push(normalized);
    }
    Ok(out)
}

fn coerce_value(value: &Value, column: &ColumnDef) -> Result<Value, LakeError> {
    match column.data_type {
        DataType::Boolean => coerce_bool(value),
        DataType::Int64 => coerce_i64(value),
        DataType::Float64 => coerce_f64(value),
        DataType::String => coerce_string(value),
        DataType::Date => Ok(Value::String(format_date_days(parse_date_days(value)?))),
        DataType::Timestamp => Ok(Value::String(format_timestamp_micros(
            parse_timestamp_micros(value)?,
        ))),
        // Keep the logical value; the Parquet layer serialises it as JSON text
        // so strings, numbers, booleans and objects all round-trip.
        DataType::Json => Ok(value.clone()),
    }
}

fn coerce_bool(value: &Value) -> Result<Value, LakeError> {
    match value {
        Value::Bool(b) => Ok(Value::Bool(*b)),
        Value::Number(n) => {
            if n.as_i64() == Some(1) || n.as_f64() == Some(1.0) {
                Ok(Value::Bool(true))
            } else if n.as_i64() == Some(0) || n.as_f64() == Some(0.0) {
                Ok(Value::Bool(false))
            } else {
                Err(LakeError::invalid(format!("'{value}' is not a boolean")))
            }
        }
        Value::String(s) => match s.trim().to_ascii_lowercase().as_str() {
            "true" | "t" | "yes" | "1" => Ok(Value::Bool(true)),
            "false" | "f" | "no" | "0" => Ok(Value::Bool(false)),
            _ => Err(LakeError::invalid(format!("'{s}' is not a boolean"))),
        },
        _ => Err(LakeError::invalid(format!("'{value}' is not a boolean"))),
    }
}

fn coerce_i64(value: &Value) -> Result<Value, LakeError> {
    let parsed = match value {
        Value::Number(n) => n.as_i64().or_else(|| {
            n.as_f64().and_then(|f| {
                if f.is_finite() && f.fract() == 0.0 && f >= i64::MIN as f64 && f <= i64::MAX as f64
                {
                    Some(f as i64)
                } else {
                    None
                }
            })
        }),
        Value::String(s) => s.trim().parse::<i64>().ok().or_else(|| {
            s.trim()
                .parse::<f64>()
                .ok()
                .filter(|f| f.fract() == 0.0)
                .map(|f| f as i64)
        }),
        Value::Bool(b) => Some(i64::from(*b)),
        _ => None,
    };
    parsed
        .map(|v| Value::Number(v.into()))
        .ok_or_else(|| LakeError::invalid(format!("'{value}' is not an integer")))
}

fn coerce_f64(value: &Value) -> Result<Value, LakeError> {
    let parsed = match value {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse::<f64>().ok(),
        Value::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
        _ => None,
    };
    let parsed = parsed
        .filter(|f| f.is_finite())
        .ok_or_else(|| LakeError::invalid(format!("'{value}' is not a finite number")))?;
    serde_json::Number::from_f64(parsed)
        .map(Value::Number)
        .ok_or_else(|| LakeError::invalid(format!("'{value}' is not a finite number")))
}

fn coerce_string(value: &Value) -> Result<Value, LakeError> {
    match value {
        Value::String(s) => Ok(Value::String(s.clone())),
        Value::Number(_) | Value::Bool(_) => Ok(Value::String(value.to_string())),
        Value::Object(_) | Value::Array(_) => Ok(Value::String(value.to_string())),
        Value::Null => Err(LakeError::invalid("null is not a string")),
    }
}

fn build_arrays(schema: &TableSchema, rows: &[Vec<Value>]) -> Result<Vec<ArrayRef>, LakeError> {
    let mut arrays: Vec<ArrayRef> = Vec::with_capacity(schema.columns.len());
    for (col_idx, column) in schema.columns.iter().enumerate() {
        let array: ArrayRef = match column.data_type {
            DataType::Boolean => {
                let mut builder = BooleanBuilder::with_capacity(rows.len());
                for row in rows {
                    match &row[col_idx] {
                        Value::Null => builder.append_null(),
                        Value::Bool(b) => builder.append_value(*b),
                        other => {
                            return Err(LakeError::Arrow(format!(
                                "internal: coerced value {other} is not a boolean"
                            )));
                        }
                    }
                }
                Arc::new(builder.finish())
            }
            DataType::Int64 => {
                let mut builder = Int64Builder::with_capacity(rows.len());
                for row in rows {
                    match &row[col_idx] {
                        Value::Null => builder.append_null(),
                        Value::Number(n) => match n.as_i64() {
                            Some(v) => builder.append_value(v),
                            None => {
                                return Err(LakeError::Arrow(format!(
                                    "internal: coerced value {n} is not an integer"
                                )));
                            }
                        },
                        other => {
                            return Err(LakeError::Arrow(format!(
                                "internal: coerced value {other} is not an integer"
                            )));
                        }
                    }
                }
                Arc::new(builder.finish())
            }
            DataType::Float64 => {
                let mut builder = Float64Builder::with_capacity(rows.len());
                for row in rows {
                    match &row[col_idx] {
                        Value::Null => builder.append_null(),
                        Value::Number(n) => match n.as_f64() {
                            Some(v) => builder.append_value(v),
                            None => {
                                return Err(LakeError::Arrow(format!(
                                    "internal: coerced value {n} is not a number"
                                )));
                            }
                        },
                        other => {
                            return Err(LakeError::Arrow(format!(
                                "internal: coerced value {other} is not a number"
                            )));
                        }
                    }
                }
                Arc::new(builder.finish())
            }
            DataType::String => {
                let mut builder = StringBuilder::with_capacity(rows.len(), rows.len() * 16);
                for row in rows {
                    match &row[col_idx] {
                        Value::Null => builder.append_null(),
                        Value::String(s) => builder.append_value(s),
                        other => builder.append_value(other.to_string()),
                    }
                }
                Arc::new(builder.finish())
            }
            DataType::Json => {
                let mut builder = StringBuilder::with_capacity(rows.len(), rows.len() * 16);
                for row in rows {
                    match &row[col_idx] {
                        Value::Null => builder.append_null(),
                        other => builder.append_value(
                            serde_json::to_string(other)
                                .expect("JSON values always serialise to JSON text"),
                        ),
                    }
                }
                Arc::new(builder.finish())
            }
            DataType::Date => {
                let mut builder = Date32Builder::with_capacity(rows.len());
                for row in rows {
                    match &row[col_idx] {
                        Value::Null => builder.append_null(),
                        Value::String(s) => {
                            builder.append_value(parse_date_days(&Value::String(s.clone()))?)
                        }
                        other => {
                            return Err(LakeError::Arrow(format!(
                                "internal: coerced value {other} is not a date"
                            )));
                        }
                    }
                }
                Arc::new(builder.finish())
            }
            DataType::Timestamp => {
                let mut builder = TimestampMicrosecondBuilder::with_capacity(rows.len());
                for row in rows {
                    match &row[col_idx] {
                        Value::Null => builder.append_null(),
                        Value::String(s) => {
                            builder.append_value(parse_timestamp_string(s)?);
                        }
                        other => {
                            return Err(LakeError::Arrow(format!(
                                "internal: coerced value {other} is not a timestamp"
                            )));
                        }
                    }
                }
                Arc::new(builder.finish())
            }
        };
        arrays.push(array);
    }
    Ok(arrays)
}

fn arrow_value(array: &dyn Array, idx: usize, column: &ColumnDef) -> Result<Value, LakeError> {
    if array.is_null(idx) {
        return Ok(Value::Null);
    }
    let value = match array.data_type() {
        ArrowDataType::Boolean => {
            let arr = downcast::<BooleanArray>(array, column)?;
            Value::Bool(arr.value(idx))
        }
        ArrowDataType::Int8 => number_i64(downcast::<Int8Array>(array, column)?.value(idx) as i64),
        ArrowDataType::Int16 => {
            number_i64(downcast::<Int16Array>(array, column)?.value(idx) as i64)
        }
        ArrowDataType::Int32 => {
            number_i64(downcast::<Int32Array>(array, column)?.value(idx) as i64)
        }
        ArrowDataType::Int64 => number_i64(downcast::<Int64Array>(array, column)?.value(idx)),
        ArrowDataType::UInt8 => {
            number_i64(downcast::<UInt8Array>(array, column)?.value(idx) as i64)
        }
        ArrowDataType::UInt16 => {
            number_i64(downcast::<UInt16Array>(array, column)?.value(idx) as i64)
        }
        ArrowDataType::UInt32 => {
            number_i64(downcast::<UInt32Array>(array, column)?.value(idx) as i64)
        }
        ArrowDataType::UInt64 => {
            let v = downcast::<UInt64Array>(array, column)?.value(idx);
            match i64::try_from(v) {
                Ok(v) => number_i64(v),
                Err(_) => serde_json::Number::from_f64(v as f64)
                    .map(Value::Number)
                    .unwrap_or(Value::String(v.to_string())),
            }
        }
        ArrowDataType::Float32 => {
            number_f64(downcast::<Float32Array>(array, column)?.value(idx) as f64)
        }
        ArrowDataType::Float64 => number_f64(downcast::<Float64Array>(array, column)?.value(idx)),
        ArrowDataType::Utf8 => Value::String(
            downcast::<StringArray>(array, column)?
                .value(idx)
                .to_string(),
        ),
        ArrowDataType::LargeUtf8 => Value::String(
            downcast::<LargeStringArray>(array, column)?
                .value(idx)
                .to_string(),
        ),
        ArrowDataType::Utf8View => Value::String(
            downcast::<StringViewArray>(array, column)?
                .value(idx)
                .to_string(),
        ),
        ArrowDataType::Date32 => Value::String(format_date_days(
            downcast::<Date32Array>(array, column)?.value(idx),
        )),
        ArrowDataType::Timestamp(TimeUnit::Second, _) => Value::String(format_timestamp_micros(
            downcast::<TimestampSecondArray>(array, column)?.value(idx) * 1_000_000,
        )),
        ArrowDataType::Timestamp(TimeUnit::Millisecond, _) => {
            Value::String(format_timestamp_micros(
                downcast::<TimestampMillisecondArray>(array, column)?.value(idx) * 1_000,
            ))
        }
        ArrowDataType::Timestamp(TimeUnit::Microsecond, _) => {
            Value::String(format_timestamp_micros(
                downcast::<TimestampMicrosecondArray>(array, column)?.value(idx),
            ))
        }
        ArrowDataType::Timestamp(TimeUnit::Nanosecond, _) => {
            Value::String(format_timestamp_micros(
                downcast::<TimestampNanosecondArray>(array, column)?.value(idx) / 1_000,
            ))
        }
        other if column.data_type == DataType::Json => {
            return Err(LakeError::Arrow(format!(
                "unsupported JSON storage type {other:?} for column '{}'",
                column.name
            )));
        }
        other => {
            return Err(LakeError::Arrow(format!(
                "unsupported Parquet type {other:?} for column '{}'",
                column.name
            )));
        }
    };
    // JSON columns are physically strings but logically structured values.
    if column.data_type == DataType::Json
        && let Value::String(s) = &value
        && let Ok(parsed) = serde_json::from_str::<Value>(s)
    {
        return Ok(parsed);
    }
    Ok(value)
}

fn downcast<'a, T: Array + 'static>(
    array: &'a dyn Array,
    column: &ColumnDef,
) -> Result<&'a T, LakeError> {
    array.as_any().downcast_ref::<T>().ok_or_else(|| {
        LakeError::Arrow(format!(
            "column '{}' has unexpected Arrow type {:?}",
            column.name,
            array.data_type()
        ))
    })
}

fn number_i64(value: i64) -> Value {
    Value::Number(value.into())
}

fn number_f64(value: f64) -> Value {
    serde_json::Number::from_f64(value)
        .map(Value::Number)
        .unwrap_or(Value::Null)
}
