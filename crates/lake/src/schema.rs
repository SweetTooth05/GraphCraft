//! Table schemas, the wire data types, and the JSON shapes shared with Studio.
//!
//! Delta Lake has no native JSON type, so `DataType::Json` is stored physically
//! as a Spark `string` and tagged in the field metadata. Everything else maps
//! one-to-one onto Spark's schema-string vocabulary (`boolean`, `long`,
//! `double`, `string`, `date`, `timestamp`). Keeping the mapping explicit here
//! is what makes the tables readable by Spark and DuckDB without GraphCraft.

use std::fmt;

use chrono::{DateTime, NaiveDate, SecondsFormat, TimeZone, Utc};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Map, Value};

use crate::error::LakeError;

/// The logical type of a lake column.
///
/// `Int64` and `Float64` are the only numeric types written by GraphCraft, but
/// the reader also accepts narrower Spark integer types and promotes them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DataType {
    Boolean,
    Int64,
    Float64,
    String,
    Date,
    Timestamp,
    /// Semi-structured JSON. Persisted as a Spark string (see module docs).
    Json,
}

impl DataType {
    /// The Delta/Spark schema-string name for this type.
    ///
    /// Note that JSON has no Spark type; it is stored as `string` and tagged
    /// through the field metadata in [`TableSchema::to_delta_json`].
    pub fn delta_name(self) -> &'static str {
        match self {
            DataType::Boolean => "boolean",
            DataType::Int64 => "long",
            DataType::Float64 => "double",
            DataType::String => "string",
            DataType::Date => "date",
            DataType::Timestamp => "timestamp",
            DataType::Json => "string",
        }
    }

    /// Parse a Delta/Spark schema-string type name.
    ///
    /// Accepts the Spark aliases that appear in real tables (`integer`,
    /// `float`, `decimal`, `timestamp_ntz`, ...) in addition to the canonical
    /// names.
    pub fn parse_delta(s: &str) -> Option<DataType> {
        parse_type_name(s)
    }

    /// Parse a SQL type name, with or without a length/precision suffix.
    ///
    /// Leading and trailing whitespace is ignored; matching is case-insensitive.
    pub fn from_sql(s: &str) -> Option<DataType> {
        parse_type_name(s)
    }

    /// Stable lowercase label used in Studio JSON and UI controls.
    pub fn label(self) -> &'static str {
        match self {
            DataType::Boolean => "boolean",
            DataType::Int64 => "int64",
            DataType::Float64 => "float64",
            DataType::String => "string",
            DataType::Date => "date",
            DataType::Timestamp => "timestamp",
            DataType::Json => "json",
        }
    }
}

fn parse_type_name(raw: &str) -> Option<DataType> {
    let mut s = raw.trim().to_ascii_lowercase();
    if let Some(idx) = s.find('(') {
        s.truncate(idx);
    }
    let s = s.trim();
    // Strip common multi-word SQL suffixes.
    let s = s
        .strip_suffix(" with time zone")
        .or_else(|| s.strip_suffix(" without time zone"))
        .unwrap_or(s)
        .trim();
    match s {
        "boolean" | "bool" => Some(DataType::Boolean),
        "int64" | "long" | "bigint" | "int" | "integer" | "smallint" | "tinyint" | "byte"
        | "int32" | "int16" | "int8" | "uint" | "ubyte" => Some(DataType::Int64),
        "float64" | "double" | "double precision" | "float32" | "float" | "real" | "decimal"
        | "numeric" => Some(DataType::Float64),
        "string" | "text" | "varchar" | "char" | "character" | "character varying" | "utf8"
        | "clob" => Some(DataType::String),
        "date" => Some(DataType::Date),
        "timestamp" | "timestamp_ntz" | "timestamp_ltz" | "datetime" => Some(DataType::Timestamp),
        "json" | "jsonb" | "variant" | "object" => Some(DataType::Json),
        _ => None,
    }
}

impl fmt::Display for DataType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

impl Serialize for DataType {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(self.label())
    }
}

impl<'de> Deserialize<'de> for DataType {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let s = String::deserialize(deserializer)?;
        DataType::from_sql(&s).ok_or_else(|| {
            serde::de::Error::custom(format!(
                "unknown column type '{s}' (expected boolean, int64, float64, string, date, timestamp or json)"
            ))
        })
    }
}

/// One column in a table schema.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ColumnDef {
    pub name: String,
    pub data_type: DataType,
    pub nullable: bool,
}

impl ColumnDef {
    pub fn new(name: impl Into<String>, data_type: DataType, nullable: bool) -> Self {
        ColumnDef {
            name: name.into(),
            data_type,
            nullable,
        }
    }
}

/// Ordered table schema.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct TableSchema {
    pub columns: Vec<ColumnDef>,
}

impl TableSchema {
    pub fn new(columns: Vec<ColumnDef>) -> Self {
        TableSchema { columns }
    }

    /// Find a column by name, case-insensitively, returning its index and def.
    pub fn column(&self, name: &str) -> Option<(usize, &ColumnDef)> {
        self.columns
            .iter()
            .enumerate()
            .find(|(_, col)| col.name.eq_ignore_ascii_case(name))
    }

    /// All column names in schema order.
    pub fn names(&self) -> Vec<String> {
        self.columns.iter().map(|c| c.name.clone()).collect()
    }

    /// Render the schema exactly as Delta's `metaData.schemaString` payload
    /// (a JSON object with Spark field type names).
    pub fn to_delta_json(&self) -> Value {
        let fields: Vec<Value> = self
            .columns
            .iter()
            .map(|col| {
                let mut metadata = Map::new();
                if col.data_type == DataType::Json {
                    // Spark readers ignore unknown metadata keys, while
                    // GraphCraft uses this tag to restore the logical type.
                    metadata.insert("graphcraft".to_string(), Value::String("json".into()));
                }
                let mut field = Map::new();
                field.insert("name".to_string(), Value::String(col.name.clone()));
                field.insert(
                    "type".to_string(),
                    Value::String(col.data_type.delta_name().to_string()),
                );
                field.insert("nullable".to_string(), Value::Bool(col.nullable));
                field.insert("metadata".to_string(), Value::Object(metadata));
                Value::Object(field)
            })
            .collect();
        let mut root = Map::new();
        root.insert("type".to_string(), Value::String("struct".into()));
        root.insert("fields".to_string(), Value::Array(fields));
        Value::Object(root)
    }

    /// Parse a Delta `schemaString` payload. Accepts either the raw object or a
    /// string containing the object, because Delta stores it as JSON text.
    pub fn from_delta_json(v: &Value) -> Result<Self, LakeError> {
        let parsed;
        let v = match v {
            Value::String(s) => {
                parsed = serde_json::from_str::<Value>(s)?;
                &parsed
            }
            other => other,
        };
        if v.get("type").and_then(Value::as_str) != Some("struct") {
            return Err(LakeError::invalid(
                "Delta schema must be a JSON object with type 'struct'",
            ));
        }
        let fields = v
            .get("fields")
            .and_then(Value::as_array)
            .ok_or_else(|| LakeError::invalid("Delta schema is missing the 'fields' array"))?;
        let mut columns = Vec::with_capacity(fields.len());
        for field in fields {
            let name = field
                .get("name")
                .and_then(Value::as_str)
                .ok_or_else(|| LakeError::invalid("Delta schema field is missing 'name'"))?;
            let type_name = field.get("type").and_then(Value::as_str).ok_or_else(|| {
                LakeError::invalid(format!(
                    "Delta schema field '{name}' has a nested or missing type"
                ))
            })?;
            // Restore the logical JSON tag before consulting the physical type.
            let tagged_json = field
                .get("metadata")
                .and_then(|m| m.get("graphcraft"))
                .and_then(Value::as_str)
                .is_some_and(|tag| tag.eq_ignore_ascii_case("json"));
            let data_type = if tagged_json {
                DataType::Json
            } else {
                DataType::parse_delta(type_name).ok_or_else(|| {
                    LakeError::invalid(format!(
                        "unsupported Delta type '{type_name}' for column '{name}'"
                    ))
                })?
            };
            let nullable = field
                .get("nullable")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            columns.push(ColumnDef {
                name: name.to_string(),
                data_type,
                nullable,
            });
        }
        Ok(TableSchema { columns })
    }
}

/// Catalog information about a table.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TableInfo {
    pub database: String,
    pub name: String,
    pub schema: TableSchema,
    pub version: u64,
    pub row_count: u64,
    pub size_bytes: u64,
    pub updated_at: i64,
    pub last_commit: Option<String>,
}

/// Result of an append or overwrite.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppendResult {
    pub rows: usize,
    pub version: u64,
    pub files: usize,
}

/// A snapshot of table rows, with the schema and version they belong to.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TableData {
    pub schema: TableSchema,
    pub version: u64,
    pub rows: Vec<Vec<Value>>,
}

/// A result-grid column.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ColumnInfo {
    pub name: String,
    pub data_type: DataType,
    pub nullable: bool,
}

impl From<&ColumnDef> for ColumnInfo {
    fn from(value: &ColumnDef) -> Self {
        ColumnInfo {
            name: value.name.clone(),
            data_type: value.data_type,
            nullable: value.nullable,
        }
    }
}

/// A query result, sized for a browser grid.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct QueryResult {
    pub columns: Vec<ColumnInfo>,
    pub rows: Vec<Vec<Value>>,
    pub row_count: usize,
    /// True when the engine stopped at `max_rows` before exhausting the result.
    pub truncated: bool,
    pub took_ms: u64,
}

// ---------------------------------------------------------------------------
// Wire value helpers
// ---------------------------------------------------------------------------
//
// Values cross the JSON boundary as serde_json::Value. Dates are
// "YYYY-MM-DD"; timestamps are RFC 3339 in UTC. These helpers are shared by
// the Parquet layer, the expression evaluator and the SQL engine so that all
// three agree on coercion and formatting.

pub(crate) const DATE_FORMAT: &str = "%Y-%m-%d";

/// Parse an input JSON value as a date, returning days since the Unix epoch
/// (Arrow `Date32`).
pub(crate) fn parse_date_days(value: &Value) -> Result<i32, LakeError> {
    match value {
        Value::String(s) => {
            let s = s.trim();
            if let Ok(date) = NaiveDate::parse_from_str(s, DATE_FORMAT) {
                return Ok(days_since_epoch(date));
            }
            if let Ok(dt) = DateTime::parse_from_rfc3339(s) {
                return Ok(days_since_epoch(dt.date_naive()));
            }
            // Accept an RFC3339-ish timestamp without a timezone.
            if let Ok(naive) = chrono::NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M:%S") {
                return Ok(days_since_epoch(naive.date()));
            }
            Err(LakeError::invalid(format!(
                "'{s}' is not a date (expected YYYY-MM-DD)"
            )))
        }
        Value::Number(n) => n
            .as_i64()
            .filter(|v| *v >= i32::MIN as i64 && *v <= i32::MAX as i64)
            .map(|v| v as i32)
            .ok_or_else(|| LakeError::invalid(format!("'{n}' is not a valid date day number"))),
        other => Err(LakeError::invalid(format!(
            "expected a date string, got {other}"
        ))),
    }
}

/// Format an Arrow `Date32` day count as `YYYY-MM-DD`.
pub(crate) fn format_date_days(days: i32) -> String {
    epoch_date()
        .checked_add_signed(chrono::Duration::days(days as i64))
        .map(|d| d.format(DATE_FORMAT).to_string())
        .unwrap_or_else(|| format!("{days}"))
}

fn epoch_date() -> NaiveDate {
    NaiveDate::from_ymd_opt(1970, 1, 1).expect("1970-01-01 is a valid date")
}

fn days_since_epoch(date: NaiveDate) -> i32 {
    (date - epoch_date()).num_days() as i32
}

/// Parse an input value as a UTC timestamp, returning microseconds since the
/// Unix epoch (Arrow `Timestamp(Microsecond)`).
pub(crate) fn parse_timestamp_micros(value: &Value) -> Result<i64, LakeError> {
    match value {
        Value::String(s) => parse_timestamp_string(s),
        Value::Number(n) => {
            // Integers are interpreted as epoch milliseconds, matching the
            // JavaScript/Studio side and most event producers.
            n.as_i64()
                .map(|v| v.saturating_mul(1_000))
                .ok_or_else(|| LakeError::invalid(format!("'{n}' is not a valid timestamp")))
        }
        other => Err(LakeError::invalid(format!(
            "expected an RFC 3339 timestamp string, got {other}"
        ))),
    }
}

pub(crate) fn parse_timestamp_string(raw: &str) -> Result<i64, LakeError> {
    let s = raw.trim();
    if let Ok(dt) = DateTime::parse_from_rfc3339(s) {
        return Ok(dt.with_timezone(&Utc).timestamp_micros());
    }
    if let Ok(date) = NaiveDate::parse_from_str(s, DATE_FORMAT) {
        let dt = date
            .and_hms_opt(0, 0, 0)
            .and_then(|n| Utc.from_local_datetime(&n).single())
            .ok_or_else(|| LakeError::invalid(format!("'{s}' is not a valid timestamp")))?;
        return Ok(dt.timestamp_micros());
    }
    for fmt in [
        "%Y-%m-%dT%H:%M:%S%.f",
        "%Y-%m-%dT%H:%M:%S",
        "%Y-%m-%d %H:%M:%S%.f",
        "%Y-%m-%d %H:%M:%S",
        "%Y-%m-%dT%H:%M",
    ] {
        if let Ok(naive) = chrono::NaiveDateTime::parse_from_str(s, fmt) {
            return Ok(naive.and_utc().timestamp_micros());
        }
    }
    Err(LakeError::invalid(format!(
        "'{s}' is not an RFC 3339 timestamp"
    )))
}

/// Format microseconds since the epoch as RFC 3339 UTC.
pub(crate) fn format_timestamp_micros(micros: i64) -> String {
    match DateTime::from_timestamp_micros(micros) {
        Some(dt) => dt.to_rfc3339_opts(SecondsFormat::AutoSi, true),
        None => format!("{micros}"),
    }
}

/// Format a timestamp as RFC 3339 UTC for catalog metadata.
pub(crate) fn format_unix_millis(millis: i64) -> String {
    match DateTime::from_timestamp_millis(millis) {
        Some(dt) => dt.to_rfc3339_opts(SecondsFormat::Millis, true),
        None => format!("{millis}"),
    }
}
