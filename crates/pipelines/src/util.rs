//! Small helpers shared by the pipeline store, executor and planner.

use chrono::{DateTime, NaiveDate, Utc};
use graphcraft_lake::DataType;
use serde_json::Value;
use std::cmp::Ordering;

pub(crate) fn now_ms() -> i64 {
    Utc::now().timestamp_millis()
}

/// A filesystem-safe, human-readable prefix for pipeline ids.
pub(crate) fn slugify(text: &str) -> String {
    let mut out = String::new();
    let mut dash = false;
    for ch in text.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            dash = false;
        } else if !dash && !out.is_empty() {
            out.push('-');
            dash = true;
        }
        if out.len() >= 48 {
            break;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    if out.is_empty() {
        "pipeline".to_string()
    } else {
        out
    }
}

/// Stable string form used for hashing group keys and join keys. Numeric values
/// that are integral compare equal to their integer form.
pub(crate) fn value_key(value: &Value) -> String {
    match value {
        Value::Null => "\u{0}n".to_string(),
        Value::Bool(flag) => format!("b{flag}"),
        Value::Number(number) => {
            if let Some(int) = number.as_i64() {
                format!("i{int}")
            } else if let Some(float) = number.as_f64() {
                if float.fract() == 0.0 && float >= i64::MIN as f64 && float <= i64::MAX as f64 {
                    format!("i{}", float as i64)
                } else {
                    format!("f{float}")
                }
            } else {
                format!("f{}", number)
            }
        }
        Value::String(text) => format!("s{}:{text}", text.len()),
        Value::Array(_) | Value::Object(_) => {
            format!("j{}", serde_json::to_string(value).unwrap_or_default())
        }
    }
}

pub(crate) fn tuple_key(values: &[Value]) -> String {
    values
        .iter()
        .map(value_key)
        .collect::<Vec<_>>()
        .join("\u{1f}")
}

/// Total ordering used by sort, min and max. Null is ordered last when sorting
/// (handled by the caller) and is otherwise treated as the largest value.
pub(crate) fn compare_values(left: &Value, right: &Value) -> Ordering {
    fn rank(value: &Value) -> u8 {
        match value {
            Value::Null => 0,
            Value::Bool(_) => 1,
            Value::Number(_) => 2,
            Value::String(_) => 3,
            Value::Array(_) => 4,
            Value::Object(_) => 5,
        }
    }
    let left_rank = rank(left);
    let right_rank = rank(right);
    if left_rank != right_rank {
        return left_rank.cmp(&right_rank);
    }
    match (left, right) {
        (Value::Bool(a), Value::Bool(b)) => a.cmp(b),
        (Value::Number(a), Value::Number(b)) => a
            .as_f64()
            .unwrap_or(0.0)
            .partial_cmp(&b.as_f64().unwrap_or(0.0))
            .unwrap_or(Ordering::Equal),
        (Value::String(a), Value::String(b)) => a.cmp(b),
        (Value::Array(_), Value::Array(_)) | (Value::Object(_), Value::Object(_)) => {
            serde_json::to_string(left)
                .unwrap_or_default()
                .cmp(&serde_json::to_string(right).unwrap_or_default())
        }
        _ => Ordering::Equal,
    }
}

pub(crate) fn numeric(value: &Value) -> Option<(f64, bool)> {
    match value {
        Value::Number(number) => {
            if let Some(int) = number.as_i64() {
                Some((int as f64, true))
            } else {
                number.as_f64().map(|float| (float, false))
            }
        }
        Value::String(text) => {
            let trimmed = text.trim();
            if let Ok(int) = trimmed.parse::<i64>() {
                Some((int as f64, true))
            } else {
                trimmed.parse::<f64>().ok().map(|float| (float, false))
            }
        }
        _ => None,
    }
}

/// Infer a Delta type from values produced by an expression.
pub(crate) fn infer_type_from_values<'a>(values: impl IntoIterator<Item = &'a Value>) -> DataType {
    let mut non_null = Vec::new();
    for value in values {
        if !value.is_null() {
            non_null.push(value);
        }
    }
    if non_null.is_empty() {
        return DataType::String;
    }

    let all = |check: fn(&Value) -> bool| non_null.iter().all(|value| check(value));

    if all(|value| matches!(value, Value::Bool(_))) {
        return DataType::Boolean;
    }
    if all(|value| matches!(value, Value::Number(_))) {
        if non_null.iter().all(|value| {
            value.as_i64().is_some()
                || value
                    .as_f64()
                    .map(|float| float.fract() == 0.0)
                    .unwrap_or(false)
        }) {
            return DataType::Int64;
        }
        return DataType::Float64;
    }
    if all(|value| matches!(value, Value::String(_))) {
        let strings: Vec<&str> = non_null.iter().filter_map(|value| value.as_str()).collect();
        if !strings.is_empty()
            && strings
                .iter()
                .all(|text| NaiveDate::parse_from_str(text, "%Y-%m-%d").is_ok())
        {
            return DataType::Date;
        }
        if !strings.is_empty()
            && strings
                .iter()
                .all(|text| DateTime::parse_from_rfc3339(text).is_ok())
        {
            return DataType::Timestamp;
        }
        return DataType::String;
    }
    if non_null
        .iter()
        .any(|value| matches!(value, Value::Object(_) | Value::Array(_)))
    {
        return DataType::Json;
    }

    // Mixed numbers and numeric strings: choose the wider numeric type.
    if non_null.iter().all(|value| numeric(value).is_some()) {
        if non_null
            .iter()
            .all(|value| numeric(value).map(|(_, is_int)| is_int).unwrap_or(false))
        {
            return DataType::Int64;
        }
        return DataType::Float64;
    }
    DataType::String
}

/// Infer a Delta type for a direct column reference, falling back to String.
pub(crate) fn expression_type(expr: &str, schema: &graphcraft_lake::TableSchema) -> DataType {
    let name = expr.trim().trim_matches('"');
    schema
        .column(name)
        .map(|(_, column)| column.data_type)
        .unwrap_or(DataType::String)
}
