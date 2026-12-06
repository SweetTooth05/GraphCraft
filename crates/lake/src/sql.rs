//! A deliberately small SQL engine over the lake.
//!
//! Supported shape (matching the build contract):
//!
//! ```sql
//! SELECT <expr> [AS alias], ...
//! FROM [db.]table
//! [WHERE <expr>]
//! [GROUP BY <expr>, ...]
//! [HAVING <expr>]
//! [ORDER BY <expr> [ASC|DESC] [NULLS FIRST|LAST], ...]
//! [LIMIT n [OFFSET m]]
//! ```
//!
//! Plus `SHOW TABLES` and `DESCRIBE [db.]table`. Aggregates are
//! `count/sum/avg/min/max` and `count(DISTINCT ...)`. This is implemented over
//! materialised table snapshots: correctness and clear errors matter more than
//! query planning at local-warehouse scale.
//!
//! `max_rows` is a hard output cap; zero means unlimited. `QueryResult.row_count`
//! is the number of rows returned and `truncated` says whether more existed.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::time::Instant;

use serde_json::Value;
use sqlparser::ast::{
    Expr, FunctionArgExpr, GroupByExpr, LimitClause, ObjectName, OrderByKind, OrderBySort, Select,
    SelectItem, SetExpr, Statement, TableFactor,
};
use sqlparser::dialect::GenericDialect;
use sqlparser::parser::Parser;

use crate::catalog::Lake;
use crate::error::LakeError;
use crate::expr::{
    bare_columns, compare_non_null, contains_aggregate, eval_aggregate_expr, eval_expr,
    function_args, function_name, is_aggregate_name, truthy,
};
use crate::schema::{ColumnInfo, DataType, QueryResult, TableSchema};

pub(crate) fn execute(lake: &Lake, sql: &str, max_rows: usize) -> Result<QueryResult, LakeError> {
    let started = Instant::now();
    let statements = Parser::parse_sql(&GenericDialect {}, sql)
        .map_err(|err| LakeError::sql(format!("cannot parse SQL: {err}")))?;
    if statements.is_empty() {
        return Err(LakeError::sql("no SQL statement supplied"));
    }
    if statements.len() > 1 {
        return Err(LakeError::sql(
            "the lake query endpoint accepts exactly one SQL statement",
        ));
    }
    match statements.into_iter().next().expect("checked non-empty") {
        Statement::Query(query) => execute_query(lake, &query, max_rows, started),
        Statement::ShowTables { .. } => show_tables(lake, max_rows, started),
        Statement::ExplainTable { table_name, .. } => {
            describe_table(lake, &table_name, max_rows, started)
        }
        other => Err(LakeError::sql(format!(
            "unsupported SQL statement '{}' (only SELECT, SHOW TABLES and DESCRIBE are supported)",
            first_words(&other.to_string())
        ))),
    }
}

fn first_words(sql: &str) -> String {
    sql.split_whitespace().take(4).collect::<Vec<_>>().join(" ")
}

fn result_from(
    columns: Vec<ColumnInfo>,
    rows: Vec<Vec<Value>>,
    max_rows: usize,
    started: Instant,
) -> QueryResult {
    let total = rows.len();
    let (rows, truncated) = if max_rows > 0 && total > max_rows {
        (rows.into_iter().take(max_rows).collect(), true)
    } else {
        (rows, false)
    };
    let row_count = rows.len();
    QueryResult {
        columns,
        rows,
        row_count,
        truncated,
        took_ms: started.elapsed().as_millis() as u64,
    }
}

// ---------------------------------------------------------------------------
// SELECT
// ---------------------------------------------------------------------------

fn execute_query(
    lake: &Lake,
    query: &sqlparser::ast::Query,
    max_rows: usize,
    started: Instant,
) -> Result<QueryResult, LakeError> {
    if query.with.is_some() {
        return Err(LakeError::sql(
            "WITH / common table expressions are not supported",
        ));
    }
    if !query.pipe_operators.is_empty() {
        return Err(LakeError::sql("pipe operators are not supported"));
    }
    let select = match query.body.as_ref() {
        SetExpr::Select(select) => select,
        other => {
            return Err(LakeError::sql(format!(
                "only a plain SELECT is supported, got '{}'",
                first_words(&other.to_string())
            )));
        }
    };
    if select.from.len() != 1 {
        return Err(LakeError::sql(
            "SELECT requires exactly one FROM table (joins are not supported)",
        ));
    }
    let with_joins = &select.from[0];
    if !with_joins.joins.is_empty() {
        return Err(LakeError::sql(
            "joins are not supported by the lake SQL engine",
        ));
    }
    let (table_name, _alias) = match &with_joins.relation {
        TableFactor::Table {
            name, args, alias, ..
        } => {
            if args.is_some() {
                return Err(LakeError::sql("table-valued functions are not supported"));
            }
            (name, alias.as_ref().map(|a| &a.name))
        }
        other => {
            return Err(LakeError::sql(format!(
                "unsupported FROM item '{}'",
                first_words(&other.to_string())
            )));
        }
    };
    let (db, table) = resolve_table(lake, table_name)?;
    let data = lake.read(&db, &table)?;
    let schema = data.schema;
    let mut rows = data.rows;

    if let Some(selection) = &select.selection {
        if contains_aggregate(selection) {
            return Err(LakeError::sql(
                "aggregate functions are not allowed in WHERE",
            ));
        }
        let mut kept = Vec::with_capacity(rows.len());
        for row in rows.into_iter() {
            let value = eval_expr(selection, &schema, &row)?;
            if truthy(&value) {
                kept.push(row);
            }
        }
        rows = kept;
    }

    let group_exprs = match &select.group_by {
        GroupByExpr::Expressions(exprs, modifiers) => {
            if !modifiers.is_empty() {
                return Err(LakeError::sql("GROUP BY modifiers are not supported"));
            }
            exprs.clone()
        }
        GroupByExpr::All(_) => {
            return Err(LakeError::sql("GROUP BY ALL is not supported"));
        }
    };

    let projections = build_projections(select, &schema)?;
    let order_has_aggregate = query
        .order_by
        .as_ref()
        .map(|order_by| match &order_by.kind {
            OrderByKind::Expressions(exprs) => {
                exprs.iter().any(|item| contains_aggregate(&item.expr))
            }
            OrderByKind::All(_) => false,
        })
        .unwrap_or(false);
    let has_aggregate = projections.iter().any(|p| match &p.kind {
        ProjectionKind::Expr(expr) => contains_aggregate(expr),
        ProjectionKind::StarColumn(_) => false,
    }) || select.having.as_ref().is_some_and(contains_aggregate)
        || order_has_aggregate;
    let grouped = !group_exprs.is_empty() || has_aggregate;

    if grouped {
        if select.having.is_some() && !has_aggregate && group_exprs.is_empty() {
            return Err(LakeError::sql(
                "HAVING requires GROUP BY or an aggregate expression",
            ));
        }
        validate_grouped(&projections, select.having.as_ref(), &group_exprs, &schema)?;
    } else if select.having.is_some() {
        return Err(LakeError::sql(
            "HAVING requires GROUP BY or an aggregate expression",
        ));
    }

    let mut produced: Vec<ProducedRow> = Vec::new();
    if grouped {
        let groups = group_rows(&rows, &group_exprs, &schema)?;
        for (group_idx, group) in groups.iter().enumerate() {
            let group_values: Vec<Vec<Value>> =
                group.indices.iter().map(|&idx| rows[idx].clone()).collect();
            if let Some(having) = &select.having {
                let value =
                    eval_aggregate_expr(having, &schema, &group_values, &group.representative)?;
                if !truthy(&value) {
                    continue;
                }
            }
            let mut values = Vec::with_capacity(projections.len());
            for projection in &projections {
                let value = match &projection.kind {
                    ProjectionKind::StarColumn(idx) => group
                        .representative
                        .get(*idx)
                        .cloned()
                        .unwrap_or(Value::Null),
                    ProjectionKind::Expr(expr) => {
                        eval_aggregate_expr(expr, &schema, &group_values, &group.representative)?
                    }
                };
                values.push(value);
            }
            produced.push(ProducedRow {
                values,
                source: None,
                group: Some(group_idx),
            });
        }
    } else {
        for (row_idx, row) in rows.iter().enumerate() {
            let mut values = Vec::with_capacity(projections.len());
            for projection in &projections {
                let value = match &projection.kind {
                    ProjectionKind::StarColumn(idx) => {
                        row.get(*idx).cloned().unwrap_or(Value::Null)
                    }
                    ProjectionKind::Expr(expr) => eval_expr(expr, &schema, row)?,
                };
                values.push(value);
            }
            produced.push(ProducedRow {
                values,
                source: Some(row_idx),
                group: None,
            });
        }
    }

    if select.distinct.is_some() {
        let mut seen = HashSet::new();
        produced.retain(|row| {
            let key = serde_json::to_string(&row.values).unwrap_or_default();
            seen.insert(key)
        });
    }

    let names: Vec<String> = projections.iter().map(|p| p.name.clone()).collect();
    let explicit_types: Vec<Option<DataType>> = projections.iter().map(|p| p.data_type).collect();
    let nullables: Vec<bool> = projections.iter().map(|p| p.nullable).collect();

    if let Some(order_by) = &query.order_by {
        let exprs = match &order_by.kind {
            OrderByKind::Expressions(exprs) => exprs,
            OrderByKind::All(_) => {
                return Err(LakeError::sql("ORDER BY ALL is not supported"));
            }
        };
        if !exprs.is_empty() {
            let order_keys = build_order_keys(exprs, &names, grouped, &group_exprs, &schema)?;
            produced = sort_produced(
                produced,
                &order_keys,
                exprs,
                &rows,
                &groups_for_sort(grouped, &rows, &group_exprs, &schema)?,
                &schema,
            )?;
        }
    }

    let (offset, limit) = query_limit(query)?;
    let mut values: Vec<Vec<Value>> = produced.into_iter().map(|row| row.values).collect();
    if offset > 0 {
        values = values.into_iter().skip(offset).collect();
    }
    if let Some(limit) = limit {
        values.truncate(limit);
    }

    let columns = make_columns(&names, &explicit_types, &nullables, &values);
    Ok(result_from(columns, values, max_rows, started))
}

struct Projection {
    name: String,
    kind: ProjectionKind,
    data_type: Option<DataType>,
    nullable: bool,
}

enum ProjectionKind {
    StarColumn(usize),
    Expr(Box<Expr>),
}

fn build_projections(select: &Select, schema: &TableSchema) -> Result<Vec<Projection>, LakeError> {
    let mut projections = Vec::new();
    for item in &select.projection {
        match item {
            SelectItem::Wildcard(_) | SelectItem::QualifiedWildcard(_, _) => {
                for (idx, column) in schema.columns.iter().enumerate() {
                    projections.push(Projection {
                        name: column.name.clone(),
                        kind: ProjectionKind::StarColumn(idx),
                        data_type: Some(column.data_type),
                        nullable: column.nullable,
                    });
                }
            }
            SelectItem::UnnamedExpr(expr) => {
                let name = expression_name(expr);
                let data_type = expr_type(expr, schema);
                projections.push(Projection {
                    name,
                    kind: ProjectionKind::Expr(Box::new(expr.clone())),
                    data_type,
                    nullable: expr_nullable(expr, schema),
                });
            }
            SelectItem::ExprWithAlias { expr, alias } => {
                projections.push(Projection {
                    name: alias.value.clone(),
                    kind: ProjectionKind::Expr(Box::new(expr.clone())),
                    data_type: expr_type(expr, schema),
                    nullable: expr_nullable(expr, schema),
                });
            }
            other => {
                return Err(LakeError::sql(format!(
                    "unsupported SELECT item '{}'",
                    first_words(&other.to_string())
                )));
            }
        }
    }
    if projections.is_empty() {
        return Err(LakeError::sql("SELECT needs at least one column"));
    }
    Ok(projections)
}

fn expression_name(expr: &Expr) -> String {
    match expr {
        Expr::Identifier(ident) => ident.value.clone(),
        Expr::CompoundIdentifier(parts) => parts
            .last()
            .map(|ident| ident.value.clone())
            .unwrap_or_else(|| expr.to_string()),
        Expr::Function(function) if function_name(function) == "count" => {
            // COUNT(*) is a conventional, readable grid header.
            "count".to_string()
        }
        _ => expr.to_string(),
    }
}

fn expr_type(expr: &Expr, schema: &TableSchema) -> Option<DataType> {
    match expr {
        Expr::Identifier(ident) => schema.column(&ident.value).map(|(_, c)| c.data_type),
        Expr::CompoundIdentifier(parts) => parts
            .last()
            .and_then(|ident| schema.column(&ident.value))
            .map(|(_, c)| c.data_type),
        Expr::Nested(inner) => expr_type(inner, schema),
        Expr::Cast { data_type, .. } => DataType::from_sql(&data_type.to_string()),
        Expr::IsNull(_)
        | Expr::IsNotNull(_)
        | Expr::IsTrue(_)
        | Expr::IsFalse(_)
        | Expr::IsNotTrue(_)
        | Expr::IsNotFalse(_)
        | Expr::Like { .. }
        | Expr::ILike { .. }
        | Expr::In { .. }
        | Expr::Between { .. }
        | Expr::BinaryOp {
            op:
                sqlparser::ast::BinaryOperator::Eq
                | sqlparser::ast::BinaryOperator::NotEq
                | sqlparser::ast::BinaryOperator::Lt
                | sqlparser::ast::BinaryOperator::LtEq
                | sqlparser::ast::BinaryOperator::Gt
                | sqlparser::ast::BinaryOperator::GtEq
                | sqlparser::ast::BinaryOperator::And
                | sqlparser::ast::BinaryOperator::Or,
            ..
        } => Some(DataType::Boolean),
        Expr::Trim { .. } => Some(DataType::String),
        Expr::BinaryOp { left, op, right } => match op {
            sqlparser::ast::BinaryOperator::StringConcat => Some(DataType::String),
            sqlparser::ast::BinaryOperator::Plus
            | sqlparser::ast::BinaryOperator::Minus
            | sqlparser::ast::BinaryOperator::Multiply => {
                let left = expr_type(left, schema);
                let right = expr_type(right, schema);
                if left == Some(DataType::Int64) && right == Some(DataType::Int64) {
                    Some(DataType::Int64)
                } else {
                    Some(DataType::Float64)
                }
            }
            _ => Some(DataType::Float64),
        },
        Expr::UnaryOp { expr, .. } => expr_type(expr, schema),
        Expr::Extract { .. } | Expr::Ceil { .. } | Expr::Floor { .. } => Some(DataType::Int64),
        Expr::Value(literal) => literal_type(&literal.value),
        Expr::TypedString(typed) => DataType::from_sql(&typed.data_type.to_string()),
        Expr::Function(function) => {
            let name = function_name(function);
            match name.as_str() {
                "count" | "length" | "char_length" | "character_length" | "year" | "month"
                | "day" | "dayofmonth" => Some(DataType::Int64),
                "sum" => function_args(function)
                    .ok()
                    .and_then(|(args, _)| args.first().cloned())
                    .and_then(|arg| match arg {
                        FunctionArgExpr::Expr(expr) => expr_type(&expr, schema),
                        _ => None,
                    }),
                "avg" | "mean" => Some(DataType::Float64),
                "min" | "max" => function_args(function)
                    .ok()
                    .and_then(|(args, _)| args.first().cloned())
                    .and_then(|arg| match arg {
                        FunctionArgExpr::Expr(expr) => expr_type(&expr, schema),
                        _ => None,
                    }),
                "lower" | "upper" | "trim" | "concat" => Some(DataType::String),
                "abs" | "round" => function_args(function)
                    .ok()
                    .and_then(|(args, _)| args.first().cloned())
                    .and_then(|arg| match arg {
                        FunctionArgExpr::Expr(expr) => expr_type(&expr, schema),
                        _ => None,
                    })
                    .or(Some(DataType::Float64)),
                "coalesce" => function_args(function)
                    .ok()
                    .and_then(|(args, _)| args.first().cloned())
                    .and_then(|arg| match arg {
                        FunctionArgExpr::Expr(expr) => expr_type(&expr, schema),
                        _ => None,
                    }),
                "date_trunc" => function_args(function)
                    .ok()
                    .and_then(|(args, _)| args.get(1).cloned())
                    .and_then(|arg| match arg {
                        FunctionArgExpr::Expr(expr) => match expr_type(&expr, schema) {
                            Some(DataType::Date) => Some(DataType::Date),
                            _ => Some(DataType::Timestamp),
                        },
                        _ => None,
                    }),
                other if is_aggregate_name(other) => Some(DataType::Float64),
                _ => None,
            }
        }
        Expr::Case { conditions, .. } => conditions
            .first()
            .and_then(|when| expr_type(&when.result, schema)),
        _ => None,
    }
}

fn expr_nullable(expr: &Expr, schema: &TableSchema) -> bool {
    match expr {
        Expr::Identifier(ident) => schema
            .column(&ident.value)
            .map(|(_, column)| column.nullable)
            .unwrap_or(true),
        Expr::CompoundIdentifier(parts) => parts
            .last()
            .and_then(|ident| schema.column(&ident.value))
            .map(|(_, column)| column.nullable)
            .unwrap_or(true),
        Expr::Nested(inner) => expr_nullable(inner, schema),
        Expr::Cast { expr, .. } => expr_nullable(expr, schema),
        Expr::IsNull(_) | Expr::IsNotNull(_) | Expr::IsTrue(_) | Expr::IsFalse(_) => false,
        Expr::Value(literal) => !matches!(literal.value, sqlparser::ast::Value::Null),
        Expr::Function(function) => function_name(function) != "count",
        _ => true,
    }
}

fn literal_type(value: &sqlparser::ast::Value) -> Option<DataType> {
    match value {
        sqlparser::ast::Value::Number(raw, _) => {
            if raw.contains(['.', 'e', 'E']) {
                Some(DataType::Float64)
            } else {
                Some(DataType::Int64)
            }
        }
        sqlparser::ast::Value::Boolean(_) => Some(DataType::Boolean),
        sqlparser::ast::Value::Null => None,
        _ => Some(DataType::String),
    }
}

fn make_columns(
    names: &[String],
    types: &[Option<DataType>],
    nullables: &[bool],
    rows: &[Vec<Value>],
) -> Vec<ColumnInfo> {
    names
        .iter()
        .enumerate()
        .map(|(idx, name)| {
            let data_type = types
                .get(idx)
                .and_then(|t| *t)
                .or_else(|| infer_column_type(rows, idx))
                .unwrap_or(DataType::String);
            ColumnInfo {
                name: name.clone(),
                data_type,
                nullable: nullables.get(idx).copied().unwrap_or(true),
            }
        })
        .collect()
}

fn infer_column_type(rows: &[Vec<Value>], idx: usize) -> Option<DataType> {
    let mut numeric_float = false;
    let mut saw = None;
    for row in rows {
        let Some(value) = row.get(idx) else { continue };
        let Some(kind) = value_type(value) else {
            continue;
        };
        match (&saw, kind) {
            (None, kind) => saw = Some(kind),
            (Some(DataType::Int64), DataType::Float64) => {
                numeric_float = true;
                saw = Some(DataType::Float64);
            }
            (Some(DataType::Float64), DataType::Int64) => numeric_float = true,
            (Some(existing), kind) if *existing != kind => {
                if *existing == DataType::Float64 && kind == DataType::Int64 {
                    continue;
                }
                saw = Some(DataType::String);
                break;
            }
            _ => {}
        }
    }
    if numeric_float {
        Some(DataType::Float64)
    } else {
        saw
    }
}

fn value_type(value: &Value) -> Option<DataType> {
    match value {
        Value::Null => None,
        Value::Bool(_) => Some(DataType::Boolean),
        Value::Number(n) => {
            if n.as_i64().is_some() || n.as_u64().is_some() {
                Some(DataType::Int64)
            } else {
                Some(DataType::Float64)
            }
        }
        Value::String(_) => Some(DataType::String),
        Value::Array(_) | Value::Object(_) => Some(DataType::Json),
    }
}

struct Group {
    indices: Vec<usize>,
    representative: Vec<Value>,
}

fn group_rows(
    rows: &[Vec<Value>],
    group_exprs: &[Expr],
    schema: &TableSchema,
) -> Result<Vec<Group>, LakeError> {
    if group_exprs.is_empty() {
        let indices: Vec<usize> = (0..rows.len()).collect();
        let representative = rows
            .first()
            .cloned()
            .unwrap_or_else(|| vec![Value::Null; schema.columns.len()]);
        return Ok(vec![Group {
            indices,
            representative,
        }]);
    }
    let mut order: Vec<String> = Vec::new();
    let mut groups: HashMap<String, Group> = HashMap::new();
    for (row_idx, row) in rows.iter().enumerate() {
        let mut key_values = Vec::with_capacity(group_exprs.len());
        for expr in group_exprs {
            key_values.push(eval_expr(expr, schema, row)?);
        }
        let key = serde_json::to_string(&key_values).unwrap_or_default();
        match groups.get_mut(&key) {
            Some(group) => group.indices.push(row_idx),
            None => {
                order.push(key.clone());
                groups.insert(
                    key,
                    Group {
                        indices: vec![row_idx],
                        representative: row.clone(),
                    },
                );
            }
        }
    }
    Ok(order
        .into_iter()
        .filter_map(|key| groups.remove(&key))
        .collect())
}

fn validate_grouped(
    projections: &[Projection],
    having: Option<&Expr>,
    group_exprs: &[Expr],
    schema: &TableSchema,
) -> Result<(), LakeError> {
    let mut allowed = HashSet::new();
    for expr in group_exprs {
        let mut columns = Vec::new();
        bare_columns(expr, &mut columns);
        for column in columns {
            allowed.insert(column.to_ascii_lowercase());
        }
    }
    for projection in projections {
        match &projection.kind {
            ProjectionKind::StarColumn(idx) => {
                let column = &schema.columns[*idx];
                if !allowed.contains(&column.name.to_ascii_lowercase()) {
                    return Err(LakeError::sql(format!(
                        "column '{}' must appear in GROUP BY or be used in an aggregate",
                        column.name
                    )));
                }
            }
            ProjectionKind::Expr(expr) => check_group_columns(expr, &allowed, schema, "SELECT")?,
        }
    }
    if let Some(having) = having {
        check_group_columns(having, &allowed, schema, "HAVING")?;
    }
    Ok(())
}

fn check_group_columns(
    expr: &Expr,
    allowed: &HashSet<String>,
    schema: &TableSchema,
    context: &str,
) -> Result<(), LakeError> {
    let mut columns = Vec::new();
    bare_columns(expr, &mut columns);
    for column in columns {
        if schema.column(&column).is_none() {
            return Err(LakeError::sql(format!(
                "column '{column}' does not exist (available: {})",
                schema.names().join(", ")
            )));
        }
        if !allowed.contains(&column.to_ascii_lowercase()) {
            return Err(LakeError::sql(format!(
                "column '{column}' in {context} must appear in GROUP BY or be used in an aggregate"
            )));
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// ORDER BY
// ---------------------------------------------------------------------------

struct ProducedRow {
    values: Vec<Value>,
    source: Option<usize>,
    group: Option<usize>,
}

enum OrderKey {
    Output(usize),
    Source(Expr),
    Grouped(Expr),
}

fn build_order_keys(
    order_by: &[sqlparser::ast::OrderByExpr],
    output_names: &[String],
    grouped: bool,
    group_exprs: &[Expr],
    schema: &TableSchema,
) -> Result<Vec<OrderKey>, LakeError> {
    let mut keys = Vec::with_capacity(order_by.len());
    for item in order_by {
        // SQL ordinals: ORDER BY 1.
        if let Expr::Value(literal) = &item.expr
            && let sqlparser::ast::Value::Number(raw, _) = &literal.value
            && let Ok(ordinal) = raw.parse::<usize>()
        {
            if ordinal >= 1 && ordinal <= output_names.len() {
                keys.push(OrderKey::Output(ordinal - 1));
                continue;
            }
            return Err(LakeError::sql(format!(
                "ORDER BY position {ordinal} is out of range (result has {} columns)",
                output_names.len()
            )));
        }
        if let Expr::Identifier(ident) = &item.expr
            && let Some(idx) = output_names
                .iter()
                .position(|name| name.eq_ignore_ascii_case(&ident.value))
        {
            keys.push(OrderKey::Output(idx));
            continue;
        }
        if grouped {
            let mut allowed = HashSet::new();
            for expr in group_exprs {
                let mut columns = Vec::new();
                bare_columns(expr, &mut columns);
                for column in columns {
                    allowed.insert(column.to_ascii_lowercase());
                }
            }
            check_group_columns(&item.expr, &allowed, schema, "ORDER BY")?;
            keys.push(OrderKey::Grouped(item.expr.clone()));
        } else {
            keys.push(OrderKey::Source(item.expr.clone()));
        }
    }
    Ok(keys)
}

fn sort_produced(
    produced: Vec<ProducedRow>,
    keys: &[OrderKey],
    order_by: &[sqlparser::ast::OrderByExpr],
    rows: &[Vec<Value>],
    groups: &[Group],
    schema: &TableSchema,
) -> Result<Vec<ProducedRow>, LakeError> {
    // Precompute sort keys once, then stable sort by them. This also validates
    // ORDER BY expressions against the source schema.
    let mut keyed: Vec<(Vec<Value>, usize)> = Vec::with_capacity(produced.len());
    for (idx, row) in produced.iter().enumerate() {
        let mut values = Vec::with_capacity(keys.len());
        for key in keys {
            let value = match key {
                OrderKey::Output(col) => row.values.get(*col).cloned().unwrap_or(Value::Null),
                OrderKey::Source(expr) => {
                    let source = row
                        .source
                        .and_then(|source| rows.get(source))
                        .ok_or_else(|| LakeError::sql("internal: row missing for ORDER BY"))?;
                    eval_expr(expr, schema, source)?
                }
                OrderKey::Grouped(expr) => {
                    let group = row
                        .group
                        .and_then(|group| groups.get(group))
                        .ok_or_else(|| LakeError::sql("internal: group missing for ORDER BY"))?;
                    let group_rows: Vec<Vec<Value>> = group
                        .indices
                        .iter()
                        .map(|&source| rows[source].clone())
                        .collect();
                    eval_aggregate_expr(expr, schema, &group_rows, &group.representative)?
                }
            };
            values.push(value);
        }
        keyed.push((values, idx));
    }

    let directions: Vec<(bool, bool)> = order_by
        .iter()
        .map(|item| {
            let desc = matches!(item.options.sort, Some(OrderBySort::Desc));
            let nulls_first = item.options.nulls_first.unwrap_or(desc);
            (desc, nulls_first)
        })
        .collect();

    keyed.sort_by(|(left_keys, left_idx), (right_keys, right_idx)| {
        for ((left, right), (desc, nulls_first)) in
            left_keys.iter().zip(right_keys).zip(directions.iter())
        {
            let ordering = compare_sort_values(left, right, *nulls_first);
            let ordering = if *desc { ordering.reverse() } else { ordering };
            if ordering != Ordering::Equal {
                return ordering;
            }
        }
        left_idx.cmp(right_idx)
    });

    let mut slots: Vec<Option<ProducedRow>> = produced.into_iter().map(Some).collect();
    let mut out = Vec::with_capacity(slots.len());
    for (_, idx) in keyed {
        if let Some(row) = slots.get_mut(idx).and_then(Option::take) {
            out.push(row);
        }
    }
    Ok(out)
}

fn compare_sort_values(left: &Value, right: &Value, nulls_first: bool) -> Ordering {
    match (left.is_null(), right.is_null()) {
        (true, true) => Ordering::Equal,
        (true, false) => {
            if nulls_first {
                Ordering::Less
            } else {
                Ordering::Greater
            }
        }
        (false, true) => {
            if nulls_first {
                Ordering::Greater
            } else {
                Ordering::Less
            }
        }
        (false, false) => compare_non_null(left, right),
    }
}

fn groups_for_sort(
    grouped: bool,
    rows: &[Vec<Value>],
    group_exprs: &[Expr],
    schema: &TableSchema,
) -> Result<Vec<Group>, LakeError> {
    if grouped {
        group_rows(rows, group_exprs, schema)
    } else {
        Ok(Vec::new())
    }
}

fn query_limit(query: &sqlparser::ast::Query) -> Result<(usize, Option<usize>), LakeError> {
    if query.fetch.is_some() {
        return Err(LakeError::sql("FETCH is not supported"));
    }
    let Some(clause) = &query.limit_clause else {
        return Ok((0, None));
    };
    match clause {
        LimitClause::LimitOffset {
            limit,
            offset,
            limit_by,
        } => {
            if !limit_by.is_empty() {
                return Err(LakeError::sql("LIMIT BY is not supported"));
            }
            let limit = match limit {
                Some(expr) => Some(const_count(expr, "LIMIT")?),
                None => None,
            };
            let offset = match offset {
                Some(offset) => const_count(&offset.value, "OFFSET")?,
                None => 0,
            };
            Ok((offset, limit))
        }
        LimitClause::OffsetCommaLimit { offset, limit } => Ok((
            const_count(offset, "OFFSET")?,
            Some(const_count(limit, "LIMIT")?),
        )),
    }
}

fn const_count(expr: &Expr, what: &str) -> Result<usize, LakeError> {
    match expr {
        Expr::Value(literal) => match &literal.value {
            sqlparser::ast::Value::Number(raw, _) => raw
                .parse::<usize>()
                .map_err(|_| LakeError::sql(format!("{what} must be a non-negative integer"))),
            _ => Err(LakeError::sql(format!(
                "{what} must be a non-negative integer"
            ))),
        },
        _ => Err(LakeError::sql(format!(
            "{what} must be a non-negative integer literal"
        ))),
    }
}

// ---------------------------------------------------------------------------
// SHOW TABLES / DESCRIBE
// ---------------------------------------------------------------------------

fn show_tables(lake: &Lake, max_rows: usize, started: Instant) -> Result<QueryResult, LakeError> {
    let mut rows = Vec::new();
    for db in lake.databases()? {
        for table in lake.tables(&db)? {
            rows.push(vec![
                Value::String(table.database),
                Value::String(table.name),
                Value::Number((table.row_count as i64).into()),
                Value::Number((table.version as i64).into()),
                Value::Number((table.size_bytes as i64).into()),
            ]);
        }
    }
    let columns = vec![
        ColumnInfo {
            name: "database".into(),
            data_type: DataType::String,
            nullable: false,
        },
        ColumnInfo {
            name: "table".into(),
            data_type: DataType::String,
            nullable: false,
        },
        ColumnInfo {
            name: "rows".into(),
            data_type: DataType::Int64,
            nullable: false,
        },
        ColumnInfo {
            name: "version".into(),
            data_type: DataType::Int64,
            nullable: false,
        },
        ColumnInfo {
            name: "size_bytes".into(),
            data_type: DataType::Int64,
            nullable: false,
        },
    ];
    Ok(result_from(columns, rows, max_rows, started))
}

fn describe_table(
    lake: &Lake,
    name: &ObjectName,
    max_rows: usize,
    started: Instant,
) -> Result<QueryResult, LakeError> {
    let (db, table) = resolve_table(lake, name)?;
    let schema = lake.describe(&db, &table)?;
    let rows = schema
        .columns
        .iter()
        .map(|column| {
            vec![
                Value::String(column.name.clone()),
                Value::String(column.data_type.label().to_string()),
                Value::Bool(column.nullable),
            ]
        })
        .collect();
    let columns = vec![
        ColumnInfo {
            name: "column".into(),
            data_type: DataType::String,
            nullable: false,
        },
        ColumnInfo {
            name: "type".into(),
            data_type: DataType::String,
            nullable: false,
        },
        ColumnInfo {
            name: "nullable".into(),
            data_type: DataType::Boolean,
            nullable: false,
        },
    ];
    Ok(result_from(columns, rows, max_rows, started))
}

// ---------------------------------------------------------------------------
// Table resolution
// ---------------------------------------------------------------------------

fn resolve_table(lake: &Lake, name: &ObjectName) -> Result<(String, String), LakeError> {
    let mut parts = Vec::new();
    for part in &name.0 {
        match part.as_ident() {
            Some(ident) => parts.push(ident.value.clone()),
            None => {
                return Err(LakeError::sql(format!(
                    "table name '{}' is not a plain identifier",
                    name
                )));
            }
        }
    }
    match parts.len() {
        1 => {
            let wanted = &parts[0];
            let databases = lake.databases()?;
            let mut found = Vec::new();
            for db in &databases {
                for info in lake.tables(db)? {
                    if info.name.eq_ignore_ascii_case(wanted) {
                        found.push((db.clone(), info.name));
                    }
                }
            }
            match found.len() {
                0 => Err(LakeError::sql(format!("table '{wanted}' does not exist"))),
                1 => Ok(found.remove(0)),
                _ => {
                    let names: Vec<String> = found
                        .iter()
                        .map(|(db, table)| format!("{db}.{table}"))
                        .collect();
                    Err(LakeError::sql(format!(
                        "table '{wanted}' is ambiguous; qualify it as one of: {}",
                        names.join(", ")
                    )))
                }
            }
        }
        2 => {
            let db = resolve_database(lake, &parts[0])?;
            let table = if lake.table_exists(&db, &parts[1]) {
                parts[1].clone()
            } else {
                lake.tables(&db)?
                    .into_iter()
                    .find(|info| info.name.eq_ignore_ascii_case(&parts[1]))
                    .map(|info| info.name)
                    .ok_or_else(|| {
                        LakeError::sql(format!("table '{}.{}' does not exist", db, parts[1]))
                    })?
            };
            Ok((db, table))
        }
        _ => Err(LakeError::sql(format!(
            "expected table or database.table, got '{name}'"
        ))),
    }
}

fn resolve_database(lake: &Lake, wanted: &str) -> Result<String, LakeError> {
    let databases = lake.databases()?;
    if let Some(db) = databases.iter().find(|db| db.as_str() == wanted) {
        return Ok(db.clone());
    }
    if let Some(db) = databases.iter().find(|db| db.eq_ignore_ascii_case(wanted)) {
        return Ok(db.clone());
    }
    Err(LakeError::sql(format!(
        "database '{wanted}' does not exist"
    )))
}
