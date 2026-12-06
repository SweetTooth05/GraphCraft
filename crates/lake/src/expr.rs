//! SQL expression parser and evaluator shared by the SQL engine and pipelines.
//!
//! Expressions are parsed with `sqlparser` so the syntax is exactly what the
//! SQL console accepts, then evaluated against one row of `serde_json::Value`.
//! Values are intentionally untyped at the wire boundary: the evaluator applies
//! SQL-ish coercion (numeric strings, dates/timestamps) and returns JSON values.
//! Comparisons follow SQL null semantics: unknown is represented by `null`, and
//! `truthy(null)` is false.
//!
//! The same module also exposes aggregate-aware evaluation for `sql.rs`, so the
//! projection/HAVING/ORDER BY code can evaluate `sum(x) / count(*)` without a
//! second expression implementation.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

use chrono::{DateTime, Datelike, Duration as ChronoDuration, NaiveDate, TimeZone, Timelike, Utc};
use serde_json::Value;
use sqlparser::ast::{
    BinaryOperator, DuplicateTreatment, Expr, Function, FunctionArg, FunctionArgExpr,
    FunctionArguments, InTarget, TrimWhereField, TypedString, UnaryOperator, Value as SqlValue,
};
use sqlparser::dialect::GenericDialect;
use sqlparser::parser::Parser;
use sqlparser::tokenizer::Token;

use crate::error::LakeError;
use crate::schema::{
    DataType, TableSchema, format_date_days, format_timestamp_micros, parse_date_days,
    parse_timestamp_micros, parse_timestamp_string,
};

/// Evaluate one SQL expression string against a schema and row.
///
/// Used by the pipelines crate for filter/derive/select nodes. Column lookup is
/// case-insensitive. Dates are returned as `YYYY-MM-DD`; timestamps as RFC 3339
/// UTC strings.
pub fn evaluate(expr: &str, schema: &TableSchema, row: &[Value]) -> Result<Value, LakeError> {
    let parsed = parse_expr(expr)?;
    eval_expr(&parsed, schema, row)
}

/// SQL-like truthiness used to keep rows after a filter.
///
/// `null` is false; numbers are true when non-zero; strings are true when
/// non-empty and not the literal `"false"`/`"0"` (case-insensitive).
pub fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0),
        Value::String(s) => {
            let t = s.trim();
            !t.is_empty() && !t.eq_ignore_ascii_case("false") && t != "0"
        }
        Value::Array(items) => !items.is_empty(),
        Value::Object(map) => !map.is_empty(),
    }
}

pub(crate) fn parse_expr(sql: &str) -> Result<Expr, LakeError> {
    let sql = sql.trim();
    if sql.is_empty() {
        return Err(LakeError::sql("empty expression"));
    }
    let mut parser = Parser::new(&GenericDialect {})
        .try_with_sql(sql)
        .map_err(|err| LakeError::sql(format!("cannot parse expression: {err}")))?;
    let expr = parser
        .parse_expr()
        .map_err(|err| LakeError::sql(format!("cannot parse expression '{sql}': {err}")))?;
    if !matches!(parser.peek_token().token, Token::EOF) {
        return Err(LakeError::sql(format!(
            "unexpected trailing input in expression '{sql}'"
        )));
    }
    Ok(expr)
}

// ---------------------------------------------------------------------------
// Scalar evaluation
// ---------------------------------------------------------------------------

pub(crate) fn eval_expr(
    expr: &Expr,
    schema: &TableSchema,
    row: &[Value],
) -> Result<Value, LakeError> {
    match expr {
        Expr::Identifier(ident) => lookup_column(&ident.value, schema, row),
        Expr::CompoundIdentifier(parts) => {
            let name = parts
                .last()
                .map(|ident| ident.value.as_str())
                .ok_or_else(|| LakeError::sql("empty compound identifier"))?;
            lookup_column(name, schema, row)
        }
        Expr::Nested(inner) => eval_expr(inner, schema, row),
        Expr::Value(literal) => literal_value(&literal.value),
        Expr::TypedString(typed) => typed_value(typed),
        Expr::BinaryOp { left, op, right } => {
            let left = eval_expr(left, schema, row)?;
            let right = eval_expr(right, schema, row)?;
            apply_binary(op, &left, &right)
        }
        Expr::UnaryOp { op, expr } => {
            let value = eval_expr(expr, schema, row)?;
            apply_unary(op, &value)
        }
        Expr::IsNull(inner) => Ok(Value::Bool(eval_expr(inner, schema, row)?.is_null())),
        Expr::IsNotNull(inner) => Ok(Value::Bool(!eval_expr(inner, schema, row)?.is_null())),
        Expr::IsTrue(inner) => match eval_expr(inner, schema, row)? {
            Value::Null => Ok(Value::Bool(false)),
            other => Ok(Value::Bool(truthy(&other))),
        },
        Expr::IsFalse(inner) => match eval_expr(inner, schema, row)? {
            Value::Null => Ok(Value::Bool(false)),
            other => Ok(Value::Bool(!truthy(&other))),
        },
        Expr::IsNotTrue(inner) => match eval_expr(inner, schema, row)? {
            Value::Null => Ok(Value::Bool(true)),
            other => Ok(Value::Bool(!truthy(&other))),
        },
        Expr::IsNotFalse(inner) => match eval_expr(inner, schema, row)? {
            Value::Null => Ok(Value::Bool(true)),
            other => Ok(Value::Bool(truthy(&other))),
        },
        Expr::IsDistinctFrom(left, right) => {
            let left = eval_expr(left, schema, row)?;
            let right = eval_expr(right, schema, row)?;
            Ok(Value::Bool(!values_equal(&left, &right)))
        }
        Expr::IsNotDistinctFrom(left, right) => {
            let left = eval_expr(left, schema, row)?;
            let right = eval_expr(right, schema, row)?;
            Ok(Value::Bool(values_equal(&left, &right)))
        }
        Expr::In {
            expr: inner,
            target,
            negated,
            ..
        } => {
            let value = eval_expr(inner, schema, row)?;
            let result = eval_in(&value, target, schema, row)?;
            Ok(invert_null_bool(result, *negated))
        }
        Expr::Between {
            expr: inner,
            negated,
            low,
            high,
        } => {
            let value = eval_expr(inner, schema, row)?;
            if value.is_null() {
                return Ok(Value::Null);
            }
            let low = eval_expr(low, schema, row)?;
            let high = eval_expr(high, schema, row)?;
            let ge = apply_binary(&BinaryOperator::GtEq, &value, &low)?;
            let le = apply_binary(&BinaryOperator::LtEq, &value, &high)?;
            Ok(invert_null_bool(and_values(&ge, &le), *negated))
        }
        Expr::Like {
            negated,
            expr: inner,
            pattern,
            escape_char,
            any,
        }
        | Expr::ILike {
            negated,
            expr: inner,
            pattern,
            escape_char,
            any,
        } => {
            if *any {
                return Err(LakeError::sql("LIKE ANY is not supported"));
            }
            let case_insensitive = matches!(expr, Expr::ILike { .. });
            let value = eval_expr(inner, schema, row)?;
            let pattern = eval_expr(pattern, schema, row)?;
            let escape = match escape_char {
                Some(escape) => {
                    let raw = eval_expr(escape, schema, row)?;
                    to_display_string(&raw).and_then(|s| s.chars().next())
                }
                None => None,
            };
            if value.is_null() || pattern.is_null() {
                return Ok(Value::Null);
            }
            let text = to_display_string(&value)
                .ok_or_else(|| LakeError::sql("LIKE requires a string value"))?;
            let pat = to_display_string(&pattern)
                .ok_or_else(|| LakeError::sql("LIKE requires a string pattern"))?;
            let matched = like_match(&text, &pat, escape, case_insensitive);
            Ok(Value::Bool(matched != *negated))
        }
        Expr::Cast {
            expr: inner,
            data_type,
            ..
        } => {
            let value = eval_expr(inner, schema, row)?;
            let target = DataType::from_sql(&data_type.to_string())
                .ok_or_else(|| LakeError::sql(format!("unsupported CAST target '{data_type}'")))?;
            cast_value(&value, target)
        }
        Expr::Function(function) => eval_scalar_function(function, schema, row),
        Expr::Case {
            operand,
            conditions,
            else_result,
            ..
        } => {
            let operand = match operand {
                Some(operand) => Some(eval_expr(operand, schema, row)?),
                None => None,
            };
            for when in conditions {
                let condition = eval_expr(&when.condition, schema, row)?;
                let matched = match &operand {
                    Some(operand) => values_equal(operand, &condition),
                    None => truthy(&condition),
                };
                if matched {
                    return eval_expr(&when.result, schema, row);
                }
            }
            match else_result {
                Some(expr) => eval_expr(expr, schema, row),
                None => Ok(Value::Null),
            }
        }
        Expr::Extract { field, expr, .. } => {
            let value = eval_expr(expr, schema, row)?;
            date_part(&field.to_string(), &value)
        }
        Expr::Ceil { expr, .. } => numeric_rounding(eval_expr(expr, schema, row)?, true),
        Expr::Floor { expr, .. } => numeric_rounding(eval_expr(expr, schema, row)?, false),
        Expr::Trim {
            trim_where,
            trim_what,
            expr,
            trim_characters,
        } => {
            let value = eval_expr(expr, schema, row)?;
            let what = match trim_what {
                Some(what) => Some(eval_expr(what, schema, row)?),
                None => None,
            };
            let characters = match trim_characters {
                Some(expressions) => {
                    let mut chars = String::new();
                    for expression in expressions {
                        let value = eval_expr(expression, schema, row)?;
                        chars.push_str(&to_display_string(&value).unwrap_or_default());
                    }
                    Some(chars)
                }
                None => None,
            };
            trim_value(&value, *trim_where, what.as_ref(), characters.as_deref())
        }
        other => Err(LakeError::sql(format!("unsupported expression '{other}'"))),
    }
}

fn lookup_column(name: &str, schema: &TableSchema, row: &[Value]) -> Result<Value, LakeError> {
    let (idx, column) = schema.column(name).ok_or_else(|| {
        LakeError::sql(format!(
            "column '{name}' does not exist (available: {})",
            schema.names().join(", ")
        ))
    })?;
    row.get(idx)
        .cloned()
        .ok_or_else(|| LakeError::sql(format!("row is missing value for column '{}'", column.name)))
}

fn literal_value(value: &SqlValue) -> Result<Value, LakeError> {
    match value {
        SqlValue::Number(raw, _) => {
            if let Ok(i) = raw.parse::<i64>() {
                return Ok(Value::Number(i.into()));
            }
            if let Ok(f) = raw.parse::<f64>() {
                return serde_json::Number::from_f64(f)
                    .map(Value::Number)
                    .ok_or_else(|| LakeError::sql(format!("invalid numeric literal '{raw}'")));
            }
            Err(LakeError::sql(format!("invalid numeric literal '{raw}'")))
        }
        SqlValue::Boolean(b) => Ok(Value::Bool(*b)),
        SqlValue::Null => Ok(Value::Null),
        SqlValue::DollarQuotedString(s) => Ok(Value::String(s.value.clone())),
        SqlValue::QuoteDelimitedStringLiteral(s) => Ok(Value::String(s.value.clone())),
        SqlValue::NationalQuoteDelimitedStringLiteral(s) => Ok(Value::String(s.value.clone())),
        other => match other.clone().into_string() {
            Some(s) => Ok(Value::String(s)),
            None => Err(LakeError::sql(format!("unsupported literal '{other}'"))),
        },
    }
}

fn typed_value(typed: &TypedString) -> Result<Value, LakeError> {
    let literal = literal_value(&typed.value.value)?;
    let target = DataType::from_sql(&typed.data_type.to_string())
        .ok_or_else(|| LakeError::sql(format!("unsupported literal type '{}'", typed.data_type)))?;
    cast_value(&literal, target)
}

fn eval_in(
    value: &Value,
    target: &InTarget,
    schema: &TableSchema,
    row: &[Value],
) -> Result<Value, LakeError> {
    let items = match target {
        InTarget::List(items) => items,
        _ => return Err(LakeError::sql("only IN (list) is supported")),
    };
    if value.is_null() {
        return Ok(Value::Null);
    }
    let mut saw_null = false;
    for item in items {
        let item = eval_expr(item, schema, row)?;
        if item.is_null() {
            saw_null = true;
        } else if values_equal(value, &item) {
            return Ok(Value::Bool(true));
        }
    }
    if saw_null {
        Ok(Value::Null)
    } else {
        Ok(Value::Bool(false))
    }
}

fn invert_null_bool(value: Value, negated: bool) -> Value {
    match value {
        Value::Null => Value::Null,
        Value::Bool(b) => Value::Bool(b != negated),
        other => Value::Bool(truthy(&other) != negated),
    }
}

fn and_values(left: &Value, right: &Value) -> Value {
    let left = bool3(left);
    let right = bool3(right);
    match (left, right) {
        (Some(false), _) | (_, Some(false)) => Value::Bool(false),
        (Some(true), Some(true)) => Value::Bool(true),
        _ => Value::Null,
    }
}

fn or_values(left: &Value, right: &Value) -> Value {
    let left = bool3(left);
    let right = bool3(right);
    match (left, right) {
        (Some(true), _) | (_, Some(true)) => Value::Bool(true),
        (Some(false), Some(false)) => Value::Bool(false),
        _ => Value::Null,
    }
}

fn bool3(value: &Value) -> Option<bool> {
    match value {
        Value::Null => None,
        other => Some(truthy(other)),
    }
}

pub(crate) fn apply_unary(op: &UnaryOperator, value: &Value) -> Result<Value, LakeError> {
    match op {
        UnaryOperator::Not | UnaryOperator::BangNot => match value {
            Value::Null => Ok(Value::Null),
            other => Ok(Value::Bool(!truthy(other))),
        },
        UnaryOperator::Plus => match value {
            Value::Null => Ok(Value::Null),
            other => numeric_value(other, "unary +"),
        },
        UnaryOperator::Minus => match value {
            Value::Null => Ok(Value::Null),
            Value::Number(n) => {
                if let Some(i) = n.as_i64() {
                    i.checked_neg()
                        .map(|v| Value::Number(v.into()))
                        .ok_or_else(|| LakeError::sql("integer overflow in unary minus"))
                } else if let Some(f) = n.as_f64() {
                    serde_json::Number::from_f64(-f)
                        .map(Value::Number)
                        .ok_or_else(|| LakeError::sql("invalid number in unary minus"))
                } else {
                    Err(LakeError::sql("unary minus requires a number"))
                }
            }
            other => {
                let number = numeric_value(other, "unary minus")?;
                match number {
                    Value::Number(n) => {
                        if let Some(i) = n.as_i64() {
                            Ok(Value::Number((-i).into()))
                        } else {
                            serde_json::Number::from_f64(-n.as_f64().unwrap_or(0.0))
                                .map(Value::Number)
                                .ok_or_else(|| LakeError::sql("invalid number in unary minus"))
                        }
                    }
                    other => Ok(other),
                }
            }
        },
        other => Err(LakeError::sql(format!(
            "unsupported unary operator '{other}'"
        ))),
    }
}

pub(crate) fn apply_binary(
    op: &BinaryOperator,
    left: &Value,
    right: &Value,
) -> Result<Value, LakeError> {
    match op {
        BinaryOperator::And => Ok(and_values(left, right)),
        BinaryOperator::Or => Ok(or_values(left, right)),
        BinaryOperator::Eq => compare_op(left, right, |ord| ord == Ordering::Equal),
        BinaryOperator::NotEq => compare_op(left, right, |ord| ord != Ordering::Equal),
        BinaryOperator::Lt => compare_op(left, right, |ord| ord == Ordering::Less),
        BinaryOperator::LtEq => compare_op(left, right, |ord| ord != Ordering::Greater),
        BinaryOperator::Gt => compare_op(left, right, |ord| ord == Ordering::Greater),
        BinaryOperator::GtEq => compare_op(left, right, |ord| ord != Ordering::Less),
        BinaryOperator::StringConcat => {
            if left.is_null() || right.is_null() {
                return Ok(Value::Null);
            }
            let a = to_display_string(left).unwrap_or_default();
            let b = to_display_string(right).unwrap_or_default();
            Ok(Value::String(a + &b))
        }
        BinaryOperator::Plus
        | BinaryOperator::Minus
        | BinaryOperator::Multiply
        | BinaryOperator::Divide
        | BinaryOperator::Modulo => arithmetic(op, left, right),
        other => Err(LakeError::sql(format!(
            "unsupported binary operator '{other}'"
        ))),
    }
}

fn compare_op(
    left: &Value,
    right: &Value,
    predicate: impl Fn(Ordering) -> bool,
) -> Result<Value, LakeError> {
    if left.is_null() || right.is_null() {
        return Ok(Value::Null);
    }
    Ok(Value::Bool(predicate(compare_values(left, right))))
}

fn arithmetic(op: &BinaryOperator, left: &Value, right: &Value) -> Result<Value, LakeError> {
    if left.is_null() || right.is_null() {
        return Ok(Value::Null);
    }
    let ints = integer_value(left).zip(integer_value(right));
    match op {
        BinaryOperator::Divide => {
            let a = number_value(left, "division")?;
            let b = number_value(right, "division")?;
            if b == 0.0 {
                return Err(LakeError::sql("division by zero"));
            }
            serde_json::Number::from_f64(a / b)
                .map(Value::Number)
                .ok_or_else(|| LakeError::sql("invalid result in division"))
        }
        BinaryOperator::Modulo => {
            if let Some((a, b)) = ints {
                if b == 0 {
                    return Err(LakeError::sql("modulo by zero"));
                }
                Ok(Value::Number((a % b).into()))
            } else {
                let a = number_value(left, "modulo")?;
                let b = number_value(right, "modulo")?;
                if b == 0.0 {
                    return Err(LakeError::sql("modulo by zero"));
                }
                serde_json::Number::from_f64(a % b)
                    .map(Value::Number)
                    .ok_or_else(|| LakeError::sql("invalid result in modulo"))
            }
        }
        BinaryOperator::Plus | BinaryOperator::Minus | BinaryOperator::Multiply => {
            if let Some((a, b)) = ints {
                let result = match op {
                    BinaryOperator::Plus => a.checked_add(b),
                    BinaryOperator::Minus => a.checked_sub(b),
                    BinaryOperator::Multiply => a.checked_mul(b),
                    _ => unreachable!(),
                };
                if let Some(v) = result {
                    return Ok(Value::Number(v.into()));
                }
            }
            let a = number_value(left, "arithmetic")?;
            let b = number_value(right, "arithmetic")?;
            let result = match op {
                BinaryOperator::Plus => a + b,
                BinaryOperator::Minus => a - b,
                BinaryOperator::Multiply => a * b,
                _ => unreachable!(),
            };
            serde_json::Number::from_f64(result)
                .map(Value::Number)
                .ok_or_else(|| LakeError::sql("invalid arithmetic result"))
        }
        _ => unreachable!(),
    }
}

fn numeric_value(value: &Value, context: &str) -> Result<Value, LakeError> {
    match value {
        Value::Number(n) => Ok(Value::Number(n.clone())),
        Value::Bool(b) => Ok(Value::Number(if *b { 1 } else { 0 }.into())),
        Value::String(s) => {
            if let Ok(i) = s.trim().parse::<i64>() {
                Ok(Value::Number(i.into()))
            } else if let Ok(f) = s.trim().parse::<f64>() {
                serde_json::Number::from_f64(f)
                    .map(Value::Number)
                    .ok_or_else(|| LakeError::sql(format!("{context} requires a finite number")))
            } else {
                Err(LakeError::sql(format!(
                    "{context} requires a number, got '{s}'"
                )))
            }
        }
        other => Err(LakeError::sql(format!(
            "{context} requires a number, got {other}"
        ))),
    }
}

fn number_value(value: &Value, context: &str) -> Result<f64, LakeError> {
    match numeric_value(value, context)? {
        Value::Number(n) => n
            .as_f64()
            .ok_or_else(|| LakeError::sql(format!("{context} requires a finite number"))),
        _ => Err(LakeError::sql(format!("{context} requires a number"))),
    }
}

fn integer_value(value: &Value) -> Option<i64> {
    match value {
        Value::Number(n) => n.as_i64(),
        Value::Bool(b) => Some(i64::from(*b)),
        Value::String(s) => s.trim().parse::<i64>().ok(),
        _ => None,
    }
}

/// Total ordering for non-null values (nulls are handled by callers).
fn compare_values(left: &Value, right: &Value) -> Ordering {
    match (left, right) {
        (Value::Number(a), Value::Number(b)) => a
            .as_f64()
            .unwrap_or(0.0)
            .partial_cmp(&b.as_f64().unwrap_or(0.0))
            .unwrap_or(Ordering::Equal),
        (Value::Bool(a), Value::Bool(b)) => a.cmp(b),
        (Value::String(a), Value::String(b)) => a.cmp(b),
        // A number compared with a numeric string compares numerically.
        (Value::Number(_), Value::String(_)) | (Value::String(_), Value::Number(_)) => {
            match (number_of(left), number_of(right)) {
                (Some(a), Some(b)) => a.partial_cmp(&b).unwrap_or(Ordering::Equal),
                _ => {
                    let a = to_display_string(left).unwrap_or_default();
                    let b = to_display_string(right).unwrap_or_default();
                    a.cmp(&b)
                }
            }
        }
        _ => {
            let rank = value_rank(left).cmp(&value_rank(right));
            if rank != Ordering::Equal {
                return rank;
            }
            let a = to_display_string(left).unwrap_or_default();
            let b = to_display_string(right).unwrap_or_default();
            a.cmp(&b)
        }
    }
}

fn value_rank(value: &Value) -> u8 {
    match value {
        Value::Null => 0,
        Value::Bool(_) => 1,
        Value::Number(_) => 2,
        Value::String(_) => 3,
        Value::Array(_) => 4,
        Value::Object(_) => 5,
    }
}

fn number_of(value: &Value) -> Option<f64> {
    match value {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse::<f64>().ok(),
        Value::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
        _ => None,
    }
}

/// Total ordering for two non-null values, shared with the SQL ORDER BY code.
pub(crate) fn compare_non_null(left: &Value, right: &Value) -> Ordering {
    compare_values(left, right)
}

pub(crate) fn values_equal(left: &Value, right: &Value) -> bool {
    match (left, right) {
        (Value::Null, Value::Null) => true,
        (Value::Null, _) | (_, Value::Null) => false,
        (Value::Number(_), Value::Number(_)) => compare_values(left, right) == Ordering::Equal,
        (Value::Bool(a), Value::Bool(b)) => a == b,
        (Value::String(a), Value::String(b)) => a == b,
        (Value::Array(a), Value::Array(b)) => a == b,
        (Value::Object(a), Value::Object(b)) => a == b,
        _ => false,
    }
}

fn to_display_string(value: &Value) -> Option<String> {
    match value {
        Value::Null => None,
        Value::String(s) => Some(s.clone()),
        Value::Bool(b) => Some(b.to_string()),
        Value::Number(n) => Some(n.to_string()),
        other => Some(other.to_string()),
    }
}

fn like_match(text: &str, pattern: &str, escape: Option<char>, ignore_case: bool) -> bool {
    let text = if ignore_case {
        text.to_lowercase()
    } else {
        text.to_string()
    };
    let pattern = if ignore_case {
        pattern.to_lowercase()
    } else {
        pattern.to_string()
    };
    let text: Vec<char> = text.chars().collect();
    let pattern: Vec<char> = pattern.chars().collect();
    let mut memo: HashMap<(usize, usize), bool> = HashMap::new();
    fn go(
        i: usize,
        j: usize,
        text: &[char],
        pattern: &[char],
        escape: Option<char>,
        memo: &mut HashMap<(usize, usize), bool>,
    ) -> bool {
        if let Some(result) = memo.get(&(i, j)) {
            return *result;
        }
        let result = if j == pattern.len() {
            i == text.len()
        } else if Some(pattern[j]) == escape && j + 1 < pattern.len() {
            i < text.len()
                && text[i] == pattern[j + 1]
                && go(i + 1, j + 2, text, pattern, escape, memo)
        } else {
            match pattern[j] {
                '%' => {
                    go(i, j + 1, text, pattern, escape, memo)
                        || (i < text.len() && go(i + 1, j, text, pattern, escape, memo))
                }
                '_' => i < text.len() && go(i + 1, j + 1, text, pattern, escape, memo),
                ch => {
                    i < text.len() && text[i] == ch && go(i + 1, j + 1, text, pattern, escape, memo)
                }
            }
        };
        memo.insert((i, j), result);
        result
    }
    go(0, 0, &text, &pattern, escape, &mut memo)
}

// ---------------------------------------------------------------------------
// CAST and scalar functions
// ---------------------------------------------------------------------------

pub(crate) fn cast_value(value: &Value, target: DataType) -> Result<Value, LakeError> {
    if value.is_null() {
        return Ok(Value::Null);
    }
    match target {
        DataType::Boolean => match value {
            Value::Bool(b) => Ok(Value::Bool(*b)),
            Value::Number(n) => match n.as_f64() {
                Some(0.0) => Ok(Value::Bool(false)),
                Some(1.0) => Ok(Value::Bool(true)),
                _ => Err(LakeError::sql(format!("cannot cast {value} to boolean"))),
            },
            Value::String(s) => match s.trim().to_ascii_lowercase().as_str() {
                "true" | "t" | "yes" | "1" => Ok(Value::Bool(true)),
                "false" | "f" | "no" | "0" => Ok(Value::Bool(false)),
                _ => Err(LakeError::sql(format!("cannot cast '{s}' to boolean"))),
            },
            _ => Err(LakeError::sql(format!("cannot cast {value} to boolean"))),
        },
        DataType::Int64 => match value {
            Value::Number(n) => {
                if let Some(i) = n.as_i64() {
                    Ok(Value::Number(i.into()))
                } else if let Some(f) = n.as_f64() {
                    // SQL CAST of a fractional number rounds half away from zero.
                    if f.is_finite() && f >= i64::MIN as f64 && f <= i64::MAX as f64 {
                        Ok(Value::Number((f.round() as i64).into()))
                    } else {
                        Err(LakeError::sql(format!("cannot cast {value} to int64")))
                    }
                } else {
                    Err(LakeError::sql(format!("cannot cast {value} to int64")))
                }
            }
            Value::Bool(b) => Ok(Value::Number(i64::from(*b).into())),
            Value::String(s) => {
                if let Ok(i) = s.trim().parse::<i64>() {
                    Ok(Value::Number(i.into()))
                } else if let Ok(f) = s.trim().parse::<f64>() {
                    if f.is_finite() && f >= i64::MIN as f64 && f <= i64::MAX as f64 {
                        Ok(Value::Number((f.round() as i64).into()))
                    } else {
                        Err(LakeError::sql(format!("cannot cast '{s}' to int64")))
                    }
                } else {
                    Err(LakeError::sql(format!("cannot cast '{s}' to int64")))
                }
            }
            _ => Err(LakeError::sql(format!("cannot cast {value} to int64"))),
        },
        DataType::Float64 => number_value(value, "CAST AS double").and_then(|f| {
            serde_json::Number::from_f64(f)
                .map(Value::Number)
                .ok_or_else(|| LakeError::sql("CAST produced a non-finite number"))
        }),
        DataType::String => Ok(Value::String(match value {
            Value::String(s) => s.clone(),
            other => other.to_string(),
        })),
        DataType::Date => Ok(Value::String(format_date_days(parse_date_days(value)?))),
        DataType::Timestamp => Ok(Value::String(format_timestamp_micros(
            parse_timestamp_micros(value)?,
        ))),
        DataType::Json => match value {
            Value::String(s) => match serde_json::from_str::<Value>(s) {
                Ok(parsed) => Ok(parsed),
                Err(_) => Ok(Value::String(s.clone())),
            },
            other => Ok(other.clone()),
        },
    }
}

fn numeric_rounding(value: Value, up: bool) -> Result<Value, LakeError> {
    match value {
        Value::Null => Ok(Value::Null),
        other => {
            let f = number_value(&other, if up { "CEIL" } else { "FLOOR" })?;
            let rounded = if up { f.ceil() } else { f.floor() };
            serde_json::Number::from_f64(rounded)
                .map(Value::Number)
                .ok_or_else(|| LakeError::sql("invalid rounding result"))
        }
    }
}

fn eval_scalar_function(
    function: &Function,
    schema: &TableSchema,
    row: &[Value],
) -> Result<Value, LakeError> {
    let name = function_name(function);
    if is_aggregate_name(&name) {
        return Err(LakeError::sql(format!(
            "aggregate function '{name}' is not allowed in this expression"
        )));
    }
    let (args, _distinct) = function_args(function)?;
    let mut values = Vec::with_capacity(args.len());
    for arg in &args {
        match arg {
            FunctionArgExpr::Expr(expr) => values.push(eval_expr(expr, schema, row)?),
            FunctionArgExpr::Wildcard
            | FunctionArgExpr::WildcardWithOptions(_)
            | FunctionArgExpr::QualifiedWildcard(_) => {
                return Err(LakeError::sql(format!(
                    "function '{name}' does not accept '*'"
                )));
            }
        }
    }
    apply_function(&name, &values)
}

pub(crate) fn apply_function(name: &str, args: &[Value]) -> Result<Value, LakeError> {
    let lower = name.to_ascii_lowercase();
    match lower.as_str() {
        "lower" => unary_string(args, "lower", |s| s.to_lowercase()),
        "upper" => unary_string(args, "upper", |s| s.to_uppercase()),
        "trim" => unary_string(args, "trim", |s| s.trim().to_string()),
        "length" | "char_length" | "character_length" => {
            let value = one_arg(args, "length")?;
            if value.is_null() {
                return Ok(Value::Null);
            }
            let s = to_display_string(value)
                .ok_or_else(|| LakeError::sql("length requires a string"))?;
            Ok(Value::Number((s.chars().count() as i64).into()))
        }
        "abs" => {
            let value = one_arg(args, "abs")?;
            match value {
                Value::Null => Ok(Value::Null),
                Value::Number(n) => {
                    if let Some(i) = n.as_i64() {
                        i.checked_abs()
                            .map(|v| Value::Number(v.into()))
                            .ok_or_else(|| LakeError::sql("integer overflow in abs"))
                    } else if let Some(f) = n.as_f64() {
                        serde_json::Number::from_f64(f.abs())
                            .map(Value::Number)
                            .ok_or_else(|| LakeError::sql("invalid abs result"))
                    } else {
                        Err(LakeError::sql("abs requires a number"))
                    }
                }
                other => {
                    let f = number_value(other, "abs")?.abs();
                    serde_json::Number::from_f64(f)
                        .map(Value::Number)
                        .ok_or_else(|| LakeError::sql("invalid abs result"))
                }
            }
        }
        "round" => {
            if args.is_empty() || args.len() > 2 {
                return Err(LakeError::sql(
                    "round expects a number and an optional digit count",
                ));
            }
            if args[0].is_null() {
                return Ok(Value::Null);
            }
            let value = number_value(&args[0], "round")?;
            let digits = if args.len() == 2 {
                if args[1].is_null() {
                    return Ok(Value::Null);
                }
                number_value(&args[1], "round")? as i32
            } else {
                0
            };
            if !(-15..=15).contains(&digits) {
                return Err(LakeError::sql("round digits must be between -15 and 15"));
            }
            let factor = 10f64.powi(digits);
            let rounded = (value * factor).round() / factor;
            if digits <= 0 && integer_value(&args[0]).is_some() {
                Ok(Value::Number((rounded as i64).into()))
            } else {
                serde_json::Number::from_f64(rounded)
                    .map(Value::Number)
                    .ok_or_else(|| LakeError::sql("invalid round result"))
            }
        }
        "coalesce" => {
            if args.is_empty() {
                return Err(LakeError::sql("coalesce expects at least one argument"));
            }
            Ok(args
                .iter()
                .find(|value| !value.is_null())
                .cloned()
                .unwrap_or(Value::Null))
        }
        "concat" => {
            let mut out = String::new();
            let mut saw_value = false;
            for value in args {
                if value.is_null() {
                    continue;
                }
                saw_value = true;
                out.push_str(&to_display_string(value).unwrap_or_default());
            }
            if saw_value {
                Ok(Value::String(out))
            } else {
                Ok(Value::Null)
            }
        }
        "date_trunc" => {
            if args.len() != 2 {
                return Err(LakeError::sql(
                    "date_trunc expects (unit, date_or_timestamp)",
                ));
            }
            if args[0].is_null() || args[1].is_null() {
                return Ok(Value::Null);
            }
            let unit = to_display_string(&args[0])
                .ok_or_else(|| LakeError::sql("date_trunc unit must be a string"))?;
            date_trunc(&unit, &args[1])
        }
        "year" | "month" | "day" | "dayofmonth" => {
            let value = one_arg(args, &lower)?;
            date_part(&lower, value)
        }
        other => Err(LakeError::sql(format!(
            "function '{other}' is not supported"
        ))),
    }
}

fn one_arg<'a>(args: &'a [Value], name: &str) -> Result<&'a Value, LakeError> {
    if args.len() != 1 {
        return Err(LakeError::sql(format!(
            "{name} expects exactly one argument"
        )));
    }
    Ok(&args[0])
}

fn unary_string(
    args: &[Value],
    name: &str,
    f: impl Fn(&str) -> String,
) -> Result<Value, LakeError> {
    let value = one_arg(args, name)?;
    match value {
        Value::Null => Ok(Value::Null),
        other => {
            let s = to_display_string(other)
                .ok_or_else(|| LakeError::sql(format!("{name} requires a string")))?;
            Ok(Value::String(f(&s)))
        }
    }
}

fn trim_value(
    value: &Value,
    trim_where: Option<TrimWhereField>,
    trim_what: Option<&Value>,
    characters: Option<&str>,
) -> Result<Value, LakeError> {
    if value.is_null() || trim_what.is_some_and(Value::is_null) {
        return Ok(Value::Null);
    }
    let text = to_display_string(value).ok_or_else(|| LakeError::sql("trim requires a string"))?;
    let cut: String = match (trim_what, characters) {
        (Some(what), _) => to_display_string(what).unwrap_or_default(),
        (None, Some(chars)) => chars.to_string(),
        (None, None) => return Ok(Value::String(trim_whitespace(&text, trim_where))),
    };
    let is_cut = |c: char| cut.contains(c);
    let trimmed = match trim_where {
        Some(TrimWhereField::Leading) => text.trim_start_matches(is_cut).to_string(),
        Some(TrimWhereField::Trailing) => text.trim_end_matches(is_cut).to_string(),
        _ => text.trim_matches(is_cut).to_string(),
    };
    Ok(Value::String(trimmed))
}

fn trim_whitespace(text: &str, trim_where: Option<TrimWhereField>) -> String {
    match trim_where {
        Some(TrimWhereField::Leading) => text.trim_start().to_string(),
        Some(TrimWhereField::Trailing) => text.trim_end().to_string(),
        _ => text.trim().to_string(),
    }
}

pub(crate) fn date_part(part: &str, value: &Value) -> Result<Value, LakeError> {
    if value.is_null() {
        return Ok(Value::Null);
    }
    let temporal = parse_temporal(value)?;
    let part = part.trim().to_ascii_lowercase();
    let part = part.strip_suffix('s').unwrap_or(&part);
    let result = match part {
        "year" => temporal.dt.year() as i64,
        "month" => temporal.dt.month() as i64,
        "day" | "dayofmonth" | "date" => temporal.dt.day() as i64,
        "hour" => temporal.dt.hour() as i64,
        "minute" => temporal.dt.minute() as i64,
        "second" => temporal.dt.second() as i64,
        "dayofweek" | "dow" => temporal.dt.weekday().num_days_from_sunday() as i64,
        "dayofyear" | "doy" => temporal.dt.ordinal() as i64,
        "quarter" => (((temporal.dt.month() - 1) / 3) + 1) as i64,
        "week" => temporal.dt.iso_week().week() as i64,
        other => return Err(LakeError::sql(format!("unsupported date part '{other}'"))),
    };
    Ok(Value::Number(result.into()))
}

struct Temporal {
    dt: DateTime<Utc>,
    date_only: bool,
}

fn parse_temporal(value: &Value) -> Result<Temporal, LakeError> {
    match value {
        Value::String(s) => {
            let s = s.trim();
            if let Ok(dt) = DateTime::parse_from_rfc3339(s) {
                return Ok(Temporal {
                    dt: dt.with_timezone(&Utc),
                    date_only: false,
                });
            }
            if let Ok(date) = NaiveDate::parse_from_str(s, "%Y-%m-%d") {
                let dt = Utc
                    .from_local_datetime(&date.and_hms_opt(0, 0, 0).unwrap())
                    .single()
                    .ok_or_else(|| LakeError::sql(format!("cannot read date '{s}'")))?;
                return Ok(Temporal {
                    dt,
                    date_only: true,
                });
            }
            let micros = parse_timestamp_string(s)?;
            let dt = DateTime::from_timestamp_micros(micros)
                .ok_or_else(|| LakeError::sql(format!("timestamp out of range: '{s}'")))?;
            Ok(Temporal {
                dt,
                date_only: false,
            })
        }
        Value::Number(_) => {
            let micros = parse_timestamp_micros(value)?;
            let dt = DateTime::from_timestamp_micros(micros)
                .ok_or_else(|| LakeError::sql("timestamp out of range"))?;
            Ok(Temporal {
                dt,
                date_only: false,
            })
        }
        other => Err(LakeError::sql(format!(
            "expected a date or timestamp, got {other}"
        ))),
    }
}

pub(crate) fn date_trunc(unit: &str, value: &Value) -> Result<Value, LakeError> {
    if value.is_null() {
        return Ok(Value::Null);
    }
    let temporal = parse_temporal(value)?;
    let unit = unit.trim().trim_end_matches('s').to_ascii_lowercase();
    let dt = temporal.dt;
    let trunc = match unit.as_str() {
        "year" => Utc.with_ymd_and_hms(dt.year(), 1, 1, 0, 0, 0).single(),
        "quarter" => {
            let month = ((dt.month() - 1) / 3) * 3 + 1;
            Utc.with_ymd_and_hms(dt.year(), month, 1, 0, 0, 0).single()
        }
        "month" => Utc
            .with_ymd_and_hms(dt.year(), dt.month(), 1, 0, 0, 0)
            .single(),
        "week" => {
            let start =
                dt.date_naive() - ChronoDuration::days(dt.weekday().num_days_from_monday() as i64);
            Utc.with_ymd_and_hms(start.year(), start.month(), start.day(), 0, 0, 0)
                .single()
        }
        "day" => Utc
            .with_ymd_and_hms(dt.year(), dt.month(), dt.day(), 0, 0, 0)
            .single(),
        "hour" => Utc
            .with_ymd_and_hms(dt.year(), dt.month(), dt.day(), dt.hour(), 0, 0)
            .single(),
        "minute" => Utc
            .with_ymd_and_hms(dt.year(), dt.month(), dt.day(), dt.hour(), dt.minute(), 0)
            .single(),
        "second" => Utc
            .with_ymd_and_hms(
                dt.year(),
                dt.month(),
                dt.day(),
                dt.hour(),
                dt.minute(),
                dt.second(),
            )
            .single(),
        other => {
            return Err(LakeError::sql(format!(
                "date_trunc unit '{other}' is not supported"
            )));
        }
    }
    .ok_or_else(|| LakeError::sql("date_trunc produced an invalid date"))?;

    if temporal.date_only && matches!(unit.as_str(), "year" | "quarter" | "month" | "week" | "day")
    {
        let date = trunc.date_naive();
        Ok(Value::String(format_date_days(
            (date - NaiveDate::from_ymd_opt(1970, 1, 1).unwrap()).num_days() as i32,
        )))
    } else {
        Ok(Value::String(format_timestamp_micros(
            trunc.timestamp_micros(),
        )))
    }
}

// ---------------------------------------------------------------------------
// Aggregate evaluation
// ---------------------------------------------------------------------------

pub(crate) fn is_aggregate_name(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "count" | "sum" | "avg" | "mean" | "min" | "max"
    )
}

pub(crate) fn function_name(function: &Function) -> String {
    function
        .name
        .0
        .last()
        .and_then(|part| part.as_ident())
        .map(|ident| ident.value.to_ascii_lowercase())
        .unwrap_or_else(|| function.name.to_string().to_ascii_lowercase())
}

/// Extract a function's positional arguments and DISTINCT flag.
pub(crate) fn function_args(
    function: &Function,
) -> Result<(Vec<FunctionArgExpr>, bool), LakeError> {
    match &function.args {
        FunctionArguments::None => Ok((Vec::new(), false)),
        FunctionArguments::Subquery(_) => Err(LakeError::sql(
            "subqueries as function arguments are not supported",
        )),
        FunctionArguments::List(list) => {
            let distinct = matches!(list.duplicate_treatment, Some(DuplicateTreatment::Distinct));
            if !list.clauses.is_empty() {
                return Err(LakeError::sql(
                    "ORDER BY / FILTER inside function arguments is not supported",
                ));
            }
            let mut args = Vec::with_capacity(list.args.len());
            for arg in &list.args {
                match arg {
                    FunctionArg::Unnamed(arg) => args.push(arg.clone()),
                    FunctionArg::Named { arg, .. } | FunctionArg::ExprNamed { arg, .. } => {
                        args.push(arg.clone())
                    }
                }
            }
            Ok((args, distinct))
        }
    }
}

/// Evaluate an expression that may contain aggregate calls over a group.
///
/// `representative` is the first row of the group (or an all-null row for an
/// empty global aggregate), used for the non-aggregate parts such as `region`
/// in `SELECT region, sum(x) GROUP BY region`.
pub(crate) fn eval_aggregate_expr(
    expr: &Expr,
    schema: &TableSchema,
    rows: &[Vec<Value>],
    representative: &[Value],
) -> Result<Value, LakeError> {
    match expr {
        Expr::Function(function) => {
            let name = function_name(function);
            if is_aggregate_name(&name) {
                let (args, distinct) = function_args(function)?;
                return compute_aggregate(&name, &args, distinct, schema, rows);
            }
            let (args, _distinct) = function_args(function)?;
            let mut values = Vec::with_capacity(args.len());
            for arg in &args {
                match arg {
                    FunctionArgExpr::Expr(inner) => {
                        values.push(eval_aggregate_expr(inner, schema, rows, representative)?)
                    }
                    _ => {
                        return Err(LakeError::sql(format!(
                            "function '{name}' does not accept '*'"
                        )));
                    }
                }
            }
            apply_function(&name, &values)
        }
        Expr::BinaryOp { left, op, right } => {
            let left = eval_aggregate_expr(left, schema, rows, representative)?;
            let right = eval_aggregate_expr(right, schema, rows, representative)?;
            apply_binary(op, &left, &right)
        }
        Expr::UnaryOp { op, expr } => {
            let value = eval_aggregate_expr(expr, schema, rows, representative)?;
            apply_unary(op, &value)
        }
        Expr::Nested(inner) => eval_aggregate_expr(inner, schema, rows, representative),
        Expr::Cast {
            expr, data_type, ..
        } => {
            let value = eval_aggregate_expr(expr, schema, rows, representative)?;
            let target = DataType::from_sql(&data_type.to_string())
                .ok_or_else(|| LakeError::sql(format!("unsupported CAST target '{data_type}'")))?;
            cast_value(&value, target)
        }
        Expr::IsNull(inner) => Ok(Value::Bool(
            eval_aggregate_expr(inner, schema, rows, representative)?.is_null(),
        )),
        Expr::IsNotNull(inner) => Ok(Value::Bool(
            !eval_aggregate_expr(inner, schema, rows, representative)?.is_null(),
        )),
        Expr::IsTrue(inner) => match eval_aggregate_expr(inner, schema, rows, representative)? {
            Value::Null => Ok(Value::Bool(false)),
            other => Ok(Value::Bool(truthy(&other))),
        },
        Expr::IsFalse(inner) => match eval_aggregate_expr(inner, schema, rows, representative)? {
            Value::Null => Ok(Value::Bool(false)),
            other => Ok(Value::Bool(!truthy(&other))),
        },
        Expr::Like {
            negated,
            expr: inner,
            pattern,
            escape_char,
            any,
        }
        | Expr::ILike {
            negated,
            expr: inner,
            pattern,
            escape_char,
            any,
        } => {
            if *any {
                return Err(LakeError::sql("LIKE ANY is not supported"));
            }
            let case_insensitive = matches!(expr, Expr::ILike { .. });
            let value = eval_aggregate_expr(inner, schema, rows, representative)?;
            let pattern = eval_aggregate_expr(pattern, schema, rows, representative)?;
            let escape = match escape_char {
                Some(escape) => {
                    let raw = eval_aggregate_expr(escape, schema, rows, representative)?;
                    to_display_string(&raw).and_then(|s| s.chars().next())
                }
                None => None,
            };
            if value.is_null() || pattern.is_null() {
                return Ok(Value::Null);
            }
            let text = to_display_string(&value)
                .ok_or_else(|| LakeError::sql("LIKE requires a string value"))?;
            let pat = to_display_string(&pattern)
                .ok_or_else(|| LakeError::sql("LIKE requires a string pattern"))?;
            Ok(Value::Bool(
                like_match(&text, &pat, escape, case_insensitive) != *negated,
            ))
        }
        Expr::In {
            expr: inner,
            target,
            negated,
            ..
        } => {
            let value = eval_aggregate_expr(inner, schema, rows, representative)?;
            let result = match target {
                InTarget::List(items) => {
                    if value.is_null() {
                        Value::Null
                    } else {
                        let mut saw_null = false;
                        let mut found = false;
                        for item in items {
                            let item = eval_aggregate_expr(item, schema, rows, representative)?;
                            if item.is_null() {
                                saw_null = true;
                            } else if values_equal(&value, &item) {
                                found = true;
                                break;
                            }
                        }
                        if found {
                            Value::Bool(true)
                        } else if saw_null {
                            Value::Null
                        } else {
                            Value::Bool(false)
                        }
                    }
                }
                _ => return Err(LakeError::sql("only IN (list) is supported")),
            };
            Ok(invert_null_bool(result, *negated))
        }
        Expr::Between {
            expr: inner,
            negated,
            low,
            high,
        } => {
            let value = eval_aggregate_expr(inner, schema, rows, representative)?;
            let low = eval_aggregate_expr(low, schema, rows, representative)?;
            let high = eval_aggregate_expr(high, schema, rows, representative)?;
            let result = and_values(
                &apply_binary(&BinaryOperator::GtEq, &value, &low)?,
                &apply_binary(&BinaryOperator::LtEq, &value, &high)?,
            );
            Ok(invert_null_bool(result, *negated))
        }
        Expr::Trim {
            trim_where,
            trim_what,
            expr,
            trim_characters,
        } => {
            let value = eval_aggregate_expr(expr, schema, rows, representative)?;
            let what = match trim_what {
                Some(what) => Some(eval_aggregate_expr(what, schema, rows, representative)?),
                None => None,
            };
            let characters = match trim_characters {
                Some(expressions) => {
                    let mut chars = String::new();
                    for expression in expressions {
                        let value = eval_aggregate_expr(expression, schema, rows, representative)?;
                        chars.push_str(&to_display_string(&value).unwrap_or_default());
                    }
                    Some(chars)
                }
                None => None,
            };
            trim_value(&value, *trim_where, what.as_ref(), characters.as_deref())
        }
        other => eval_expr(other, schema, representative),
    }
}

fn compute_aggregate(
    name: &str,
    args: &[FunctionArgExpr],
    distinct: bool,
    schema: &TableSchema,
    rows: &[Vec<Value>],
) -> Result<Value, LakeError> {
    let name = name.to_ascii_lowercase();
    if name == "count"
        && (args.is_empty()
            || matches!(
                args[0],
                FunctionArgExpr::Wildcard | FunctionArgExpr::WildcardWithOptions(_)
            ))
    {
        return Ok(Value::Number((rows.len() as i64).into()));
    }
    if args.len() != 1 {
        return Err(LakeError::sql(format!(
            "aggregate '{name}' expects exactly one expression"
        )));
    }
    let expr = match &args[0] {
        FunctionArgExpr::Expr(expr) => expr,
        _ => {
            return Err(LakeError::sql(format!(
                "aggregate '{name}' does not accept '*'"
            )));
        }
    };

    let mut values = Vec::new();
    let mut seen = HashSet::new();
    for row in rows {
        let value = eval_expr(expr, schema, row)?;
        if value.is_null() {
            continue;
        }
        if distinct && !seen.insert(value_key(&value)) {
            continue;
        }
        values.push(value);
    }

    match name.as_str() {
        "count" => Ok(Value::Number((values.len() as i64).into())),
        "sum" => {
            if values.is_empty() {
                return Ok(Value::Null);
            }
            let mut integer_sum: Option<i64> = Some(0);
            let mut float_sum = 0.0;
            let mut all_integer = true;
            for value in &values {
                match value {
                    Value::Number(n) => {
                        if let Some(i) = n.as_i64() {
                            integer_sum = integer_sum.and_then(|sum| sum.checked_add(i));
                            float_sum += i as f64;
                        } else if let Some(f) = n.as_f64() {
                            all_integer = false;
                            float_sum += f;
                        }
                    }
                    other => {
                        return Err(LakeError::sql(format!(
                            "sum requires numeric values, got {other}"
                        )));
                    }
                }
            }
            if all_integer && let Some(sum) = integer_sum {
                return Ok(Value::Number(sum.into()));
            }
            serde_json::Number::from_f64(float_sum)
                .map(Value::Number)
                .ok_or_else(|| LakeError::sql("sum produced a non-finite number"))
        }
        "avg" | "mean" => {
            if values.is_empty() {
                return Ok(Value::Null);
            }
            let mut total = 0.0;
            for value in &values {
                total += number_value(value, "avg")?;
            }
            serde_json::Number::from_f64(total / values.len() as f64)
                .map(Value::Number)
                .ok_or_else(|| LakeError::sql("avg produced a non-finite number"))
        }
        "min" | "max" => {
            let mut iter = values.into_iter();
            let Some(mut best) = iter.next() else {
                return Ok(Value::Null);
            };
            for value in iter {
                let ord = compare_values(&value, &best);
                let replace = if name == "min" {
                    ord == Ordering::Less
                } else {
                    ord == Ordering::Greater
                };
                if replace {
                    best = value;
                }
            }
            Ok(best)
        }
        other => Err(LakeError::sql(format!(
            "aggregate '{other}' is not supported"
        ))),
    }
}

fn value_key(value: &Value) -> String {
    match value {
        Value::Null => "n".to_string(),
        Value::Bool(b) => format!("b:{b}"),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                format!("i:{i}")
            } else if let Some(u) = n.as_u64() {
                format!("u:{u}")
            } else {
                format!("f:{:?}", n.as_f64())
            }
        }
        Value::String(s) => format!("s:{s}"),
        other => format!("j:{other}"),
    }
}

/// True if the expression contains an aggregate function anywhere.
pub(crate) fn contains_aggregate(expr: &Expr) -> bool {
    match expr {
        Expr::Function(function) => {
            if is_aggregate_name(&function_name(function)) {
                return true;
            }
            function_args(function)
                .map(|(args, _)| {
                    args.iter().any(|arg| match arg {
                        FunctionArgExpr::Expr(expr) => contains_aggregate(expr),
                        _ => false,
                    })
                })
                .unwrap_or(false)
        }
        Expr::BinaryOp { left, right, .. } => contains_aggregate(left) || contains_aggregate(right),
        Expr::UnaryOp { expr, .. } => contains_aggregate(expr),
        Expr::Nested(inner)
        | Expr::IsNull(inner)
        | Expr::IsNotNull(inner)
        | Expr::IsTrue(inner)
        | Expr::IsFalse(inner)
        | Expr::IsNotTrue(inner)
        | Expr::IsNotFalse(inner)
        | Expr::Cast { expr: inner, .. }
        | Expr::Extract { expr: inner, .. }
        | Expr::Ceil { expr: inner, .. }
        | Expr::Floor { expr: inner, .. } => contains_aggregate(inner),
        Expr::IsDistinctFrom(left, right) | Expr::IsNotDistinctFrom(left, right) => {
            contains_aggregate(left) || contains_aggregate(right)
        }
        Expr::Trim {
            expr,
            trim_what,
            trim_characters,
            ..
        } => {
            contains_aggregate(expr)
                || trim_what.as_deref().is_some_and(contains_aggregate)
                || trim_characters
                    .as_ref()
                    .is_some_and(|items| items.iter().any(contains_aggregate))
        }
        Expr::Like {
            expr: inner,
            pattern,
            ..
        }
        | Expr::ILike {
            expr: inner,
            pattern,
            ..
        } => contains_aggregate(inner) || contains_aggregate(pattern),
        Expr::In {
            expr: inner,
            target,
            ..
        } => {
            let target_has = match target {
                InTarget::List(items) => items.iter().any(contains_aggregate),
                _ => false,
            };
            contains_aggregate(inner) || target_has
        }
        Expr::Between {
            expr: inner,
            low,
            high,
            ..
        } => contains_aggregate(inner) || contains_aggregate(low) || contains_aggregate(high),
        Expr::Case {
            operand,
            conditions,
            else_result,
            ..
        } => {
            operand.as_deref().is_some_and(contains_aggregate)
                || conditions.iter().any(|when| {
                    contains_aggregate(&when.condition) || contains_aggregate(&when.result)
                })
                || else_result.as_deref().is_some_and(contains_aggregate)
        }
        _ => false,
    }
}

/// Collect identifiers used outside aggregate subtrees, lowercased.
pub(crate) fn bare_columns(expr: &Expr, out: &mut Vec<String>) {
    match expr {
        Expr::Identifier(ident) => out.push(ident.value.to_ascii_lowercase()),
        Expr::CompoundIdentifier(parts) => {
            if let Some(ident) = parts.last() {
                out.push(ident.value.to_ascii_lowercase());
            }
        }
        Expr::Function(function) if is_aggregate_name(&function_name(function)) => {}
        Expr::Function(function) => {
            if let Ok((args, _)) = function_args(function) {
                for arg in &args {
                    if let FunctionArgExpr::Expr(expr) = arg {
                        bare_columns(expr, out);
                    }
                }
            }
        }
        Expr::BinaryOp { left, right, .. } => {
            bare_columns(left, out);
            bare_columns(right, out);
        }
        Expr::UnaryOp { expr, .. } => bare_columns(expr, out),
        Expr::Nested(inner)
        | Expr::IsNull(inner)
        | Expr::IsNotNull(inner)
        | Expr::IsTrue(inner)
        | Expr::IsFalse(inner)
        | Expr::IsNotTrue(inner)
        | Expr::IsNotFalse(inner)
        | Expr::Cast { expr: inner, .. }
        | Expr::Extract { expr: inner, .. }
        | Expr::Ceil { expr: inner, .. }
        | Expr::Floor { expr: inner, .. } => bare_columns(inner, out),
        Expr::IsDistinctFrom(left, right) | Expr::IsNotDistinctFrom(left, right) => {
            bare_columns(left, out);
            bare_columns(right, out);
        }
        Expr::Trim {
            expr,
            trim_what,
            trim_characters,
            ..
        } => {
            bare_columns(expr, out);
            if let Some(what) = trim_what {
                bare_columns(what, out);
            }
            if let Some(items) = trim_characters {
                for item in items {
                    bare_columns(item, out);
                }
            }
        }
        Expr::Like {
            expr: inner,
            pattern,
            ..
        }
        | Expr::ILike {
            expr: inner,
            pattern,
            ..
        } => {
            bare_columns(inner, out);
            bare_columns(pattern, out);
        }
        Expr::In {
            expr: inner,
            target,
            ..
        } => {
            bare_columns(inner, out);
            if let InTarget::List(items) = target {
                for item in items {
                    bare_columns(item, out);
                }
            }
        }
        Expr::Between {
            expr: inner,
            low,
            high,
            ..
        } => {
            bare_columns(inner, out);
            bare_columns(low, out);
            bare_columns(high, out);
        }
        Expr::Case {
            operand,
            conditions,
            else_result,
            ..
        } => {
            if let Some(operand) = operand {
                bare_columns(operand, out);
            }
            for when in conditions {
                bare_columns(&when.condition, out);
                bare_columns(&when.result, out);
            }
            if let Some(expr) = else_result {
                bare_columns(expr, out);
            }
        }
        _ => {}
    }
}
