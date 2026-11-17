//! Power Query: applied steps, calculated columns, date tables, relationships.
//!
//! Power BI keeps each query's source and an ordered list of *applied steps*
//! (M expressions such as `Table.RenameColumns`, `Table.SelectRows`,
//! `Table.TransformColumnTypes`). Refreshing replays the steps over the
//! source; deleting a step replays the rest. GraphCraft stores the same
//! shape on each `Table` (`source` + `steps`), so every transformation is
//! inspectable, reorderable and reversible by agents and humans alike.
//! Calculated columns (DAX) are evaluated after the steps, like in Power BI.

use crate::dataset::{Column, CrossFilter, Dataset, FieldRef, Relationship, Table, TableSource};
use crate::query::Agg;
use crate::value::{DataType, VKey, Value, parse_date};
use rustc_hash::{FxHashMap, FxHashSet};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum CondOp {
    Eq,
    Ne,
    Gt,
    Ge,
    Lt,
    Le,
    Contains,
    StartsWith,
    EndsWith,
    NotNull,
    IsNull,
    In,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GroupAgg {
    pub name: String,
    pub op: Agg,
    #[serde(default)]
    pub column: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Step {
    RenameColumn { column: String, to: String },
    RemoveColumns { columns: Vec<String> },
    KeepColumns { columns: Vec<String> },
    ChangeType { column: String, to: DataType },
    FilterRows {
        column: String,
        condition: CondOp,
        #[serde(default)]
        value: Option<Value>,
        #[serde(default)]
        values: Vec<Value>,
    },
    ReplaceValues { column: String, find: Value, replace: Value },
    FillDown { column: String },
    RemoveDuplicates {
        #[serde(default)]
        columns: Vec<String>,
    },
    RemoveBlankRows,
    SortRows {
        column: String,
        #[serde(default)]
        descending: bool,
    },
    KeepTopRows { count: usize },
    SplitColumn {
        column: String,
        delimiter: String,
        #[serde(default)]
        into: Vec<String>,
    },
    MergeColumns {
        columns: Vec<String>,
        #[serde(default)]
        separator: String,
        name: String,
    },
    TextTransform { column: String, transform: String },
    AddColumn { name: String, expression: String },
    AddIndex {
        name: String,
        #[serde(default)]
        start: i64,
    },
    /// "Merge queries" + "Expand": left/inner join another table's columns.
    Merge {
        table: String,
        left_key: String,
        right_key: String,
        columns: Vec<String>,
        #[serde(default)]
        inner: bool,
    },
    GroupBy { keys: Vec<String>, aggregations: Vec<GroupAgg> },
    Unpivot {
        columns: Vec<String>,
        #[serde(default = "attr")]
        attribute: String,
        #[serde(default = "val")]
        value: String,
    },
}

fn attr() -> String {
    "Attribute".into()
}
fn val() -> String {
    "Value".into()
}

impl Step {
    /// The Power Query (M) function this step corresponds to.
    pub fn m_function(&self) -> &'static str {
        match self {
            Step::RenameColumn { .. } => "Table.RenameColumns",
            Step::RemoveColumns { .. } => "Table.RemoveColumns",
            Step::KeepColumns { .. } => "Table.SelectColumns",
            Step::ChangeType { .. } => "Table.TransformColumnTypes",
            Step::FilterRows { .. } => "Table.SelectRows",
            Step::ReplaceValues { .. } => "Table.ReplaceValue",
            Step::FillDown { .. } => "Table.FillDown",
            Step::RemoveDuplicates { .. } => "Table.Distinct",
            Step::RemoveBlankRows => "Table.SelectRows (non-blank)",
            Step::SortRows { .. } => "Table.Sort",
            Step::KeepTopRows { .. } => "Table.FirstN",
            Step::SplitColumn { .. } => "Table.SplitColumn",
            Step::MergeColumns { .. } => "Table.CombineColumns",
            Step::TextTransform { .. } => "Table.TransformColumns",
            Step::AddColumn { .. } => "Table.AddColumn",
            Step::AddIndex { .. } => "Table.AddIndexColumn",
            Step::Merge { .. } => "Table.NestedJoin + ExpandTableColumn",
            Step::GroupBy { .. } => "Table.Group",
            Step::Unpivot { .. } => "Table.Unpivot",
        }
    }

    pub fn describe(&self) -> String {
        match self {
            Step::RenameColumn { column, to } => format!("Renamed {column} to {to}"),
            Step::RemoveColumns { columns } => format!("Removed {}", columns.join(", ")),
            Step::KeepColumns { columns } => format!("Kept {}", columns.join(", ")),
            Step::ChangeType { column, to } => format!("Changed {column} to {}", to.label()),
            Step::FilterRows { column, condition, value, values } => {
                let v = value
                    .as_ref()
                    .map(|v| v.as_text())
                    .unwrap_or_else(|| values.iter().map(|v| v.as_text()).collect::<Vec<_>>().join(", "));
                let op = match condition {
                    CondOp::Eq => "=",
                    CondOp::Ne => "≠",
                    CondOp::Gt => ">",
                    CondOp::Ge => "≥",
                    CondOp::Lt => "<",
                    CondOp::Le => "≤",
                    CondOp::Contains => "contains",
                    CondOp::StartsWith => "starts with",
                    CondOp::EndsWith => "ends with",
                    CondOp::NotNull => "is not blank",
                    CondOp::IsNull => "is blank",
                    CondOp::In => "in",
                };
                format!("Filtered rows: {column} {op} {v}").trim_end().to_string()
            }
            Step::ReplaceValues { column, find, replace } => {
                format!("Replaced {} with {} in {column}", find.as_text(), replace.as_text())
            }
            Step::FillDown { column } => format!("Filled down {column}"),
            Step::RemoveDuplicates { columns } if columns.is_empty() => "Removed duplicate rows".into(),
            Step::RemoveDuplicates { columns } => format!("Removed duplicates of {}", columns.join(", ")),
            Step::RemoveBlankRows => "Removed blank rows".into(),
            Step::SortRows { column, descending } => {
                format!("Sorted by {column} {}", if *descending { "desc" } else { "asc" })
            }
            Step::KeepTopRows { count } => format!("Kept first {count} rows"),
            Step::SplitColumn { column, delimiter, .. } => format!("Split {column} by {delimiter:?}"),
            Step::MergeColumns { columns, name, .. } => format!("Merged {} into {name}", columns.join(", ")),
            Step::TextTransform { column, transform } => {
                let verb = match transform.to_lowercase().as_str() {
                    "upper" | "uppercase" => "Uppercased",
                    "lower" | "lowercase" => "Lowercased",
                    "trim" => "Trimmed",
                    "clean" => "Cleaned",
                    "proper" | "capitalize" => "Capitalized",
                    _ => "Transformed",
                };
                format!("{verb} {column}")
            }
            Step::AddColumn { name, expression } => format!("Added {name} = {expression}"),
            Step::AddIndex { name, .. } => format!("Added index {name}"),
            Step::Merge { table, columns, .. } => format!("Merged {} from {table}", columns.join(", ")),
            Step::GroupBy { keys, .. } => format!("Grouped by {}", keys.join(", ")),
            Step::Unpivot { columns, .. } => format!("Unpivoted {}", columns.join(", ")),
        }
    }
}

struct Work {
    columns: Vec<Column>,
    rows: Vec<Vec<Value>>,
}

impl Work {
    fn col(&self, name: &str) -> Result<usize, String> {
        self.columns
            .iter()
            .position(|c| c.name.eq_ignore_ascii_case(name))
            .ok_or_else(|| {
                format!(
                    "column {name:?} not found (available: {})",
                    self.columns.iter().map(|c| c.name.as_str()).collect::<Vec<_>>().join(", ")
                )
            })
    }

    fn ensure_new(&self, name: &str) -> Result<(), String> {
        if self.columns.iter().any(|c| c.name.eq_ignore_ascii_case(name)) {
            Err(format!("a column named {name:?} already exists"))
        } else {
            Ok(())
        }
    }

    fn drop_cols(&mut self, keep: &[bool]) {
        let mut it = keep.iter();
        self.columns.retain(|_| *it.next().unwrap());
        for row in &mut self.rows {
            let mut it = keep.iter();
            row.retain(|_| *it.next().unwrap_or(&true));
        }
    }
}

pub fn convert(v: &Value, to: DataType) -> Value {
    if v.is_null() {
        return Value::Null;
    }
    match to {
        DataType::Text => Value::Text(v.as_text()),
        DataType::Integer | DataType::Decimal => {
            let n = v
                .as_f64()
                .or_else(|| match v {
                    Value::Date(ms) => Some(*ms as f64),
                    _ => v.as_text().trim().replace(',', "").parse().ok(),
                })
                .map(|n| if to == DataType::Integer { n.round() } else { n });
            n.map(Value::Number).unwrap_or(Value::Null)
        }
        DataType::Boolean => match v {
            Value::Bool(b) => Value::Bool(*b),
            Value::Number(n) => Value::Bool(*n != 0.0),
            _ => match v.as_text().to_lowercase().as_str() {
                "true" | "yes" | "1" => Value::Bool(true),
                "false" | "no" | "0" => Value::Bool(false),
                _ => Value::Null,
            },
        },
        DataType::Date | DataType::DateTime => match v {
            Value::Date(ms) => Value::Date(*ms),
            _ => parse_date(&v.as_text()).map(|(ms, _)| Value::Date(ms)).unwrap_or(Value::Null),
        },
    }
}

/// Infer a column type from values (used for added and calculated columns).
pub fn infer_type(values: &[Value]) -> DataType {
    let mut kind: Option<DataType> = None;
    for v in values.iter().filter(|v| !v.is_null()) {
        let t = match v {
            Value::Number(n) if n.fract() == 0.0 => DataType::Integer,
            Value::Number(_) => DataType::Decimal,
            Value::Bool(_) => DataType::Boolean,
            Value::Date(_) => DataType::Date,
            _ => DataType::Text,
        };
        kind = Some(match (kind, t) {
            (None, t) => t,
            (Some(a), b) if a == b => a,
            (Some(DataType::Integer), DataType::Decimal) | (Some(DataType::Decimal), DataType::Integer) => {
                DataType::Decimal
            }
            _ => DataType::Text,
        });
    }
    kind.unwrap_or(DataType::Text)
}

fn condition(op: &CondOp, v: &Value, arg: Option<&Value>, args: &[Value]) -> bool {
    use std::cmp::Ordering::*;
    let a = arg.unwrap_or(&Value::Null);
    match op {
        CondOp::Eq => v.loose_eq(a),
        CondOp::Ne => !v.loose_eq(a),
        CondOp::Gt => !v.is_null() && v.cmp_value(a) == Greater,
        CondOp::Ge => !v.is_null() && v.cmp_value(a) != Less,
        CondOp::Lt => !v.is_null() && v.cmp_value(a) == Less,
        CondOp::Le => !v.is_null() && v.cmp_value(a) != Greater,
        CondOp::Contains => v.as_text().to_lowercase().contains(&a.as_text().to_lowercase()),
        CondOp::StartsWith => v.as_text().to_lowercase().starts_with(&a.as_text().to_lowercase()),
        CondOp::EndsWith => v.as_text().to_lowercase().ends_with(&a.as_text().to_lowercase()),
        CondOp::NotNull => !v.is_null() && !matches!(v, Value::Text(s) if s.is_empty()),
        CondOp::IsNull => v.is_null() || matches!(v, Value::Text(s) if s.is_empty()),
        CondOp::In => args.iter().any(|x| v.loose_eq(x)),
    }
}

fn apply(ds: &Dataset, w: &mut Work, step: &Step) -> Result<(), String> {
    match step {
        Step::RenameColumn { column, to } => {
            let i = w.col(column)?;
            if !column.eq_ignore_ascii_case(to) {
                w.ensure_new(to)?;
            }
            w.columns[i].name = to.clone();
        }
        Step::RemoveColumns { columns } => {
            let idx: Vec<usize> = columns.iter().map(|c| w.col(c)).collect::<Result<_, _>>()?;
            let keep: Vec<bool> = (0..w.columns.len()).map(|i| !idx.contains(&i)).collect();
            w.drop_cols(&keep);
        }
        Step::KeepColumns { columns } => {
            let idx: Vec<usize> = columns.iter().map(|c| w.col(c)).collect::<Result<_, _>>()?;
            let keep: Vec<bool> = (0..w.columns.len()).map(|i| idx.contains(&i)).collect();
            w.drop_cols(&keep);
        }
        Step::ChangeType { column, to } => {
            let i = w.col(column)?;
            w.columns[i].data_type = *to;
            for row in &mut w.rows {
                row[i] = convert(&row[i], *to);
            }
        }
        Step::FilterRows { column, condition: op, value, values } => {
            let i = w.col(column)?;
            w.rows.retain(|r| condition(op, &r[i], value.as_ref(), values));
        }
        Step::ReplaceValues { column, find, replace } => {
            let i = w.col(column)?;
            for row in &mut w.rows {
                if row[i].loose_eq(find) {
                    row[i] = replace.clone();
                } else if let (Value::Text(s), Value::Text(f)) = (&row[i], find) {
                    if !f.is_empty() && s.contains(f.as_str()) {
                        row[i] = Value::Text(s.replace(f.as_str(), &replace.as_text()));
                    }
                }
            }
        }
        Step::FillDown { column } => {
            let i = w.col(column)?;
            let mut last = Value::Null;
            for row in &mut w.rows {
                if row[i].is_null() {
                    row[i] = last.clone();
                } else {
                    last = row[i].clone();
                }
            }
        }
        Step::RemoveDuplicates { columns } => {
            let idx: Vec<usize> = if columns.is_empty() {
                (0..w.columns.len()).collect()
            } else {
                columns.iter().map(|c| w.col(c)).collect::<Result<_, _>>()?
            };
            let mut seen: FxHashSet<Vec<crate::value::ValueKey>> = FxHashSet::default();
            w.rows.retain(|r| {
                seen.insert(idx.iter().map(|&i| crate::value::ValueKey(r[i].clone())).collect())
            });
        }
        Step::RemoveBlankRows => {
            w.rows.retain(|r| r.iter().any(|v| !v.is_null() && !matches!(v, Value::Text(s) if s.is_empty())));
        }
        Step::SortRows { column, descending } => {
            let i = w.col(column)?;
            w.rows.sort_by(|a, b| {
                let o = a[i].cmp_value(&b[i]);
                if *descending { o.reverse() } else { o }
            });
        }
        Step::KeepTopRows { count } => w.rows.truncate(*count),
        Step::SplitColumn { column, delimiter, into } => {
            if delimiter.is_empty() {
                return Err("split delimiter cannot be empty".into());
            }
            let i = w.col(column)?;
            let parts = if into.is_empty() {
                w.rows
                    .iter()
                    .map(|r| r[i].as_text().split(delimiter.as_str()).count())
                    .max()
                    .unwrap_or(1)
                    .clamp(1, 16)
            } else {
                into.len()
            };
            let names: Vec<String> = (0..parts)
                .map(|k| into.get(k).cloned().unwrap_or_else(|| format!("{column}.{}", k + 1)))
                .collect();
            for n in &names {
                if !n.eq_ignore_ascii_case(column) {
                    w.ensure_new(n)?;
                }
            }
            let template = w.columns[i].clone();
            let new_cols: Vec<Column> = names
                .iter()
                .map(|n| Column { name: n.clone(), data_type: DataType::Text, expression: None, ..template.clone() })
                .collect();
            w.columns.splice(i..=i, new_cols);
            for row in &mut w.rows {
                let text = row[i].as_text();
                let mut split: Vec<Value> = text
                    .splitn(parts, delimiter.as_str())
                    .map(|s| if s.is_empty() { Value::Null } else { Value::Text(s.trim().to_string()) })
                    .collect();
                split.resize(parts, Value::Null);
                row.splice(i..=i, split);
            }
        }
        Step::MergeColumns { columns, separator, name } => {
            let idx: Vec<usize> = columns.iter().map(|c| w.col(c)).collect::<Result<_, _>>()?;
            w.ensure_new(name)?;
            w.columns.push(Column::new(name.clone(), DataType::Text));
            for row in &mut w.rows {
                let joined = idx.iter().map(|&i| row[i].as_text()).collect::<Vec<_>>().join(separator);
                row.push(Value::Text(joined));
            }
        }
        Step::TextTransform { column, transform } => {
            let i = w.col(column)?;
            let f: fn(&str) -> String = match transform.to_lowercase().as_str() {
                "upper" | "uppercase" => |s| s.to_uppercase(),
                "lower" | "lowercase" => |s| s.to_lowercase(),
                "trim" => |s| s.trim().to_string(),
                "clean" => |s| s.chars().filter(|c| !c.is_control()).collect(),
                "proper" | "capitalize" => |s| {
                    s.split(' ')
                        .map(|w| {
                            let mut c = w.chars();
                            match c.next() {
                                Some(f) => f.to_uppercase().collect::<String>() + &c.as_str().to_lowercase(),
                                None => String::new(),
                            }
                        })
                        .collect::<Vec<_>>()
                        .join(" ")
                },
                other => return Err(format!("unknown text transform {other:?} (upper, lower, trim, clean, proper)")),
            };
            for row in &mut w.rows {
                if let Value::Text(s) = &row[i] {
                    row[i] = Value::Text(f(s));
                }
            }
        }
        Step::AddColumn { name, expression } => {
            w.ensure_new(name)?;
            // Evaluate the DAX row expression over the intermediate table.
            let tmp = Dataset::new("query", vec![Table::new("Query", w.columns.clone(), std::mem::take(&mut w.rows))]);
            let result = crate::dax_eval::calculated_column(&tmp, 0, expression);
            let mut tables = tmp.tables;
            w.rows = std::mem::take(&mut tables[0].rows);
            let values = result.map_err(|e| format!("{name}: {e}"))?;
            w.columns.push(Column::new(name.clone(), infer_type(&values)));
            for (row, v) in w.rows.iter_mut().zip(values) {
                row.push(v);
            }
        }
        Step::AddIndex { name, start } => {
            w.ensure_new(name)?;
            w.columns.push(Column::new(name.clone(), DataType::Integer));
            for (k, row) in w.rows.iter_mut().enumerate() {
                row.push(Value::Number((*start + k as i64) as f64));
            }
        }
        Step::Merge { table, left_key, right_key, columns, inner } => {
            let right = ds.table(table).ok_or_else(|| format!("unknown table {table:?}"))?;
            let li = w.col(left_key)?;
            let ri = right
                .column_index(right_key)
                .ok_or_else(|| format!("{table} has no column {right_key:?}"))?;
            let picks: Vec<usize> = columns
                .iter()
                .map(|c| right.column_index(c).ok_or_else(|| format!("{table} has no column {c:?}")))
                .collect::<Result<_, _>>()?;
            for &p in &picks {
                let n = &right.columns[p].name;
                let target = if w.columns.iter().any(|c| c.name.eq_ignore_ascii_case(n)) {
                    format!("{table}.{n}")
                } else {
                    n.clone()
                };
                w.ensure_new(&target)?;
                w.columns.push(Column { name: target, expression: None, ..right.columns[p].clone() });
            }
            let mut index: FxHashMap<VKey, usize> = FxHashMap::default();
            for (k, row) in right.rows.iter().enumerate() {
                index.entry(row[ri].hkey()).or_insert(k);
            }
            let mut out = Vec::with_capacity(w.rows.len());
            for mut row in std::mem::take(&mut w.rows) {
                match index.get(&row[li].hkey()) {
                    Some(&k) => {
                        row.extend(picks.iter().map(|&p| right.rows[k][p].clone()));
                        out.push(row);
                    }
                    None if !inner => {
                        row.extend(std::iter::repeat_n(Value::Null, picks.len()));
                        out.push(row);
                    }
                    None => {}
                }
            }
            w.rows = out;
        }
        Step::GroupBy { keys, aggregations } => {
            let kidx: Vec<usize> = keys.iter().map(|c| w.col(c)).collect::<Result<_, _>>()?;
            let aidx: Vec<Option<usize>> = aggregations
                .iter()
                .map(|a| a.column.as_ref().map(|c| w.col(c)).transpose())
                .collect::<Result<_, _>>()?;
            let mut lookup: FxHashMap<Vec<VKey>, usize> = FxHashMap::default();
            let mut groups: Vec<Vec<usize>> = Vec::new();
            for (r, row) in w.rows.iter().enumerate() {
                let k: Vec<VKey> = kidx.iter().map(|&i| row[i].hkey()).collect();
                let g = *lookup.entry(k).or_insert_with(|| {
                    groups.push(vec![]);
                    groups.len() - 1
                });
                groups[g].push(r);
            }
            let mut columns: Vec<Column> = kidx.iter().map(|&i| w.columns[i].clone()).collect();
            let mut rows: Vec<Vec<Value>> = groups
                .iter()
                .map(|members| kidx.iter().map(|&i| w.rows[members[0]][i].clone()).collect())
                .collect();
            for (a, ai) in aggregations.iter().zip(&aidx) {
                let mut vals = Vec::with_capacity(groups.len());
                for (g, members) in groups.iter().enumerate() {
                    let v = match ai {
                        None => Value::Number(members.len() as f64),
                        Some(i) => crate::query::aggregate(members.iter().map(|&r| &w.rows[r][*i]), a.op),
                    };
                    rows[g].push(v.clone());
                    vals.push(v);
                }
                columns.push(Column::new(a.name.clone(), infer_type(&vals)));
            }
            w.columns = columns;
            w.rows = rows;
        }
        Step::Unpivot { columns, attribute, value } => {
            let idx: Vec<usize> = columns.iter().map(|c| w.col(c)).collect::<Result<_, _>>()?;
            let keep: Vec<usize> = (0..w.columns.len()).filter(|i| !idx.contains(i)).collect();
            let vtype = infer_type(&w.rows.iter().flat_map(|r| idx.iter().map(|&i| r[i].clone())).collect::<Vec<_>>());
            let mut cols: Vec<Column> = keep.iter().map(|&i| w.columns[i].clone()).collect();
            cols.push(Column::new(attribute.clone(), DataType::Text));
            cols.push(Column::new(value.clone(), vtype));
            let mut rows = Vec::with_capacity(w.rows.len() * idx.len());
            for row in &w.rows {
                for &i in &idx {
                    if row[i].is_null() {
                        continue;
                    }
                    let mut out: Vec<Value> = keep.iter().map(|&k| row[k].clone()).collect();
                    out.push(Value::Text(w.columns[i].name.clone()));
                    out.push(row[i].clone());
                    rows.push(out);
                }
            }
            w.columns = cols;
            w.rows = rows;
        }
    }
    Ok(())
}

/// Replay `steps` over a source table.
pub fn run_steps(ds: &Dataset, source: &TableSource, steps: &[Step]) -> Result<(Vec<Column>, Vec<Vec<Value>>), String> {
    let mut w = Work {
        columns: source.columns.clone(),
        rows: source.rows.clone(),
    };
    for (i, s) in steps.iter().enumerate() {
        apply(ds, &mut w, s).map_err(|e| format!("step {} ({}): {e}", i + 1, s.describe()))?;
    }
    Ok((w.columns, w.rows))
}

impl Dataset {
    fn table_index(&self, name: &str) -> Result<usize, String> {
        self.tables
            .iter()
            .position(|t| t.name.eq_ignore_ascii_case(name))
            .ok_or_else(|| format!("unknown table {name:?}"))
    }

    /// Refresh one table: replay its applied steps, then its DAX columns.
    pub fn refresh_table(&mut self, name: &str) -> Result<(), String> {
        let t = self.table_index(name)?;
        let calc: Vec<Column> = self.tables[t]
            .columns
            .iter()
            .filter(|c| c.expression.is_some())
            .cloned()
            .collect();
        if let Some(source) = self.tables[t].source.clone() {
            let (columns, rows) = run_steps(self, &source, &self.tables[t].steps)?;
            self.tables[t].columns = columns;
            self.tables[t].rows = rows;
        } else {
            // No source: just strip calculated columns before re-adding them.
            let keep: Vec<bool> = self.tables[t].columns.iter().map(|c| c.expression.is_none()).collect();
            let mut w = Work {
                columns: std::mem::take(&mut self.tables[t].columns),
                rows: std::mem::take(&mut self.tables[t].rows),
            };
            w.drop_cols(&keep);
            self.tables[t].columns = w.columns;
            self.tables[t].rows = w.rows;
        }
        self.invalidate();
        for c in calc {
            let expr = c.expression.clone().unwrap_or_default();
            self.push_calculated(t, c, &expr)?;
        }
        Ok(())
    }

    fn push_calculated(&mut self, t: usize, mut col: Column, expr: &str) -> Result<(), String> {
        // Evaluate with the column absent so self-references fail cleanly.
        let values = crate::dax_eval::calculated_column(self, t, expr)
            .map_err(|e| format!("calculated column {}: {e}", col.name))?;
        col.data_type = infer_type(&values);
        col.expression = Some(expr.to_string());
        let table = &mut self.tables[t];
        table.columns.push(col);
        for (row, v) in table.rows.iter_mut().zip(values) {
            row.push(v);
        }
        self.invalidate();
        Ok(())
    }

    /// Append an applied step and replay the query. On error nothing changes.
    pub fn add_step(&mut self, table: &str, step: Step) -> Result<usize, String> {
        let t = self.table_index(table)?;
        let backup = self.tables[t].clone();
        if self.tables[t].source.is_none() {
            let tbl = &self.tables[t];
            let keep: Vec<usize> = (0..tbl.columns.len()).filter(|&i| tbl.columns[i].expression.is_none()).collect();
            self.tables[t].source = Some(TableSource {
                columns: keep.iter().map(|&i| tbl.columns[i].clone()).collect(),
                rows: tbl.rows.iter().map(|r| keep.iter().map(|&i| r[i].clone()).collect()).collect(),
            });
        }
        self.tables[t].steps.push(step);
        let name = self.tables[t].name.clone();
        if let Err(e) = self.refresh_table(&name) {
            self.tables[t] = backup;
            self.invalidate();
            return Err(e);
        }
        Ok(self.tables[t].steps.len())
    }

    pub fn remove_step(&mut self, table: &str, index: usize) -> Result<Step, String> {
        let t = self.table_index(table)?;
        if index >= self.tables[t].steps.len() {
            return Err(format!("{table} has {} step(s); no step {index}", self.tables[t].steps.len()));
        }
        let backup = self.tables[t].clone();
        let removed = self.tables[t].steps.remove(index);
        let name = self.tables[t].name.clone();
        if let Err(e) = self.refresh_table(&name) {
            self.tables[t] = backup;
            self.invalidate();
            return Err(format!("removing that step breaks a later one: {e}"));
        }
        Ok(removed)
    }

    pub fn add_calculated_column(&mut self, table: &str, name: &str, expression: &str) -> Result<DataType, String> {
        let t = self.table_index(table)?;
        if self.tables[t].columns.iter().any(|c| c.name.eq_ignore_ascii_case(name)) {
            return Err(format!("{table} already has a column named {name:?}"));
        }
        let mut col = Column::new(name, DataType::Text);
        col.description = Some(format!("= {expression}"));
        self.push_calculated(t, col, expression)?;
        Ok(self.tables[t].columns.last().map(|c| c.data_type).unwrap_or(DataType::Text))
    }

    /// Create or replace a relationship. Rejects keys that do not exist and
    /// reports the detected cardinality.
    pub fn add_relationship(&mut self, from: &FieldRef, to: &FieldRef, both: bool) -> Result<String, String> {
        if self.column(from).is_none() {
            return Err(format!("unknown column {from}"));
        }
        if self.column(to).is_none() {
            return Err(format!("unknown column {to}"));
        }
        if from.table.eq_ignore_ascii_case(&to.table) {
            return Err("a relationship needs two different tables".into());
        }
        // A new active relationship between the same tables deactivates the
        // old one (Power BI allows one active path between two tables).
        for r in &mut self.relationships {
            let same = (r.from_table.eq_ignore_ascii_case(&from.table) && r.to_table.eq_ignore_ascii_case(&to.table))
                || (r.from_table.eq_ignore_ascii_case(&to.table) && r.to_table.eq_ignore_ascii_case(&from.table));
            if same {
                r.active = false;
            }
        }
        let mut rel = Relationship::new(from, to);
        rel.cross_filter = if both { CrossFilter::Both } else { CrossFilter::Single };
        self.relationships.push(rel);
        let idx = self.index();
        let src = self.relationships.len() - 1;
        if let Some(r) = idx.rel_for_source(src) {
            Ok(format!("{} ({})", self.relationships[src].describe(), r.cardinality.label()))
        } else {
            let why = idx
                .skipped
                .iter()
                .find(|(i, _)| *i == src)
                .map(|(_, w)| w.clone())
                .unwrap_or_default();
            Ok(format!(
                "{} — created, but not used for filtering: {why}",
                self.relationships[src].describe()
            ))
        }
    }

    pub fn remove_relationship(&mut self, index: usize) -> Result<Relationship, String> {
        if index >= self.relationships.len() {
            return Err(format!("no relationship {index}"));
        }
        Ok(self.relationships.remove(index))
    }

    /// Power BI's "New table" with `CALENDAR(...)` plus "Mark as date table":
    /// a daily date dimension covering every year of `from`, related to it.
    pub fn add_date_table(&mut self, name: &str, from: &FieldRef) -> Result<usize, String> {
        use chrono::Datelike;
        if self.table(name).is_some() {
            return Err(format!("a table named {name:?} already exists"));
        }
        let src = self.table(&from.table).ok_or_else(|| format!("unknown table {}", from.table))?;
        let ci = src.column_index(&from.column).ok_or_else(|| format!("unknown column {from}"))?;
        let dates: Vec<i64> = src
            .rows
            .iter()
            .filter_map(|r| match &r[ci] {
                Value::Date(ms) => Some(*ms),
                _ => None,
            })
            .collect();
        let (Some(&lo), Some(&hi)) = (dates.iter().min(), dates.iter().max()) else {
            return Err(format!("{from} has no date values"));
        };
        let to_date = |ms: i64| chrono::DateTime::from_timestamp_millis(ms).map(|d| d.date_naive()).unwrap_or_default();
        let start = chrono::NaiveDate::from_ymd_opt(to_date(lo).year(), 1, 1).ok_or("bad start")?;
        let end = chrono::NaiveDate::from_ymd_opt(to_date(hi).year(), 12, 31).ok_or("bad end")?;
        let months = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
        let days = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
        let mut rows = Vec::new();
        let mut d = start;
        while d <= end {
            let ms = d.and_hms_opt(0, 0, 0).map(|t| t.and_utc().timestamp_millis()).unwrap_or(0);
            let m = d.month();
            rows.push(vec![
                Value::Date(ms),
                Value::Number(d.year() as f64),
                Value::Text(format!("Q{}", (m - 1) / 3 + 1)),
                Value::Text(months[(m - 1) as usize].into()),
                Value::Number(m as f64),
                Value::Number(d.day() as f64),
                Value::Text(days[d.weekday().num_days_from_monday() as usize].into()),
                Value::Number((d.weekday().num_days_from_monday() + 1) as f64),
                Value::Text(format!("{} {}", months[(m - 1) as usize], d.year())),
                Value::Number((d.year() * 100 + m as i32) as f64),
            ]);
            d = d.succ_opt().ok_or("date overflow")?;
        }
        let columns = vec![
            Column::new("Date", DataType::Date).fmt("yyyy-MM-dd"),
            Column::new("Year", DataType::Integer).fmt("0"),
            Column::new("Quarter", DataType::Text),
            Column::new("Month", DataType::Text).desc("Sort by Month Number"),
            Column::new("Month Number", DataType::Integer),
            Column::new("Day", DataType::Integer),
            Column::new("Weekday", DataType::Text).desc("Sort by Weekday Number"),
            Column::new("Weekday Number", DataType::Integer),
            Column::new("Year Month", DataType::Text).desc("Sort by Year Month Key"),
            Column::new("Year Month Key", DataType::Integer).fmt("0"),
        ];
        let count = rows.len();
        let mut table = Table::new(name, columns, rows);
        table.date_column = Some("Date".into());
        self.tables.push(table);
        self.relationships.push(Relationship::new(from, &FieldRef::new(name, "Date")));
        self.invalidate();
        Ok(count)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dataset::demo_dataset;

    #[test]
    fn steps_replay_and_undo() {
        let mut ds = demo_dataset();
        let before = ds.table("Product").unwrap().rows.len();
        ds.add_step(
            "Product",
            Step::FilterRows {
                column: "Product Subcategory".into(),
                condition: CondOp::Eq,
                value: Some(Value::Text("hardware".into())),
                values: vec![],
            },
        )
        .unwrap();
        ds.add_step("Product", Step::RenameColumn { column: "Product".into(), to: "Name".into() }).unwrap();
        ds.add_step("Product", Step::TextTransform { column: "Name".into(), transform: "upper".into() }).unwrap();
        let t = ds.table("Product").unwrap();
        assert_eq!(t.rows.len(), 5);
        assert!(t.column("Name").is_some());
        assert!(t.rows.iter().all(|r| r[3].as_text() == r[3].as_text().to_uppercase()));
        // A bad step is rejected and leaves the table untouched.
        assert!(ds.add_step("Product", Step::RemoveColumns { columns: vec!["Nope".into()] }).is_err());
        assert_eq!(ds.table("Product").unwrap().steps.len(), 3);
        // Deleting the filter step brings the rows back.
        ds.remove_step("Product", 0).unwrap();
        assert_eq!(ds.table("Product").unwrap().rows.len(), before);
    }

    #[test]
    fn split_merge_group_unpivot() {
        let mut ds = demo_dataset();
        ds.add_step("Territory", Step::MergeColumns { columns: vec!["Continent".into(), "Country".into()], separator: " / ".into(), name: "Place".into() }).unwrap();
        ds.add_step("Territory", Step::SplitColumn { column: "Place".into(), delimiter: "/".into(), into: vec!["A".into(), "B".into()] }).unwrap();
        let t = ds.table("Territory").unwrap();
        let a = t.column_index("A").unwrap();
        assert_eq!(t.rows[0][a].as_text(), "Europe");
        ds.add_step("Territory", Step::GroupBy { keys: vec!["Continent".into()], aggregations: vec![GroupAgg { name: "Countries".into(), op: Agg::Count, column: None }] }).unwrap();
        assert_eq!(ds.table("Territory").unwrap().rows.len(), 4);

        ds.add_step("Product", Step::Unpivot { columns: vec!["Product Category".into(), "Product Subcategory".into()], attribute: "Kind".into(), value: "Label".into() }).unwrap();
        assert_eq!(ds.table("Product").unwrap().rows.len(), 24);
    }

    #[test]
    fn merge_and_dax_add_column() {
        let mut ds = demo_dataset();
        ds.add_step("Sales", Step::Merge { table: "Product".into(), left_key: "Product Key".into(), right_key: "Product Key".into(), columns: vec!["List Price".into()], inner: false }).unwrap();
        ds.add_step("Sales", Step::AddColumn { name: "Line Value".into(), expression: "[Order Quantity] * [List Price]".into() }).unwrap();
        let t = ds.table("Sales").unwrap();
        let i = t.column_index("Line Value").unwrap();
        assert!(t.rows.iter().all(|r| r[i].as_f64().unwrap() > 0.0));
    }

    #[test]
    fn calculated_columns_use_related_and_survive_refresh() {
        let mut ds = demo_dataset();
        let ty = ds
            .add_calculated_column("Sales", "Margin", "Sales[Total Sales] - Sales[Total Cost]")
            .unwrap();
        assert_eq!(ty, DataType::Decimal);
        ds.add_calculated_column("Sales", "Category", "RELATED(Product[Product Category])").unwrap();
        let t = ds.table("Sales").unwrap();
        let c = t.column_index("Category").unwrap();
        assert!(t.rows.iter().all(|r| !r[c].is_null()));
        // Calculated columns are queryable like any other column.
        let v = crate::dax_eval::evaluate(&ds, "SUM(Sales[Margin])", &[]).unwrap();
        let m = crate::dax_eval::evaluate(&ds, "[Total Margin]", &[]).unwrap();
        assert!((v.as_f64().unwrap() - m.as_f64().unwrap()).abs() < 1e-6);
        // A step on the table replays and re-evaluates the DAX columns.
        ds.add_step("Sales", Step::KeepTopRows { count: 10 }).unwrap();
        let t = ds.table("Sales").unwrap();
        assert_eq!(t.rows.len(), 10);
        assert_eq!(t.columns.iter().filter(|c| c.expression.is_some()).count(), 2);
    }

    #[test]
    fn date_table_and_relationships() {
        let mut ds = demo_dataset();
        ds.relationships.retain(|r| r.to_table != "Calendar");
        let days = ds.add_date_table("Dates", &FieldRef::new("Sales", "Order Date")).unwrap();
        assert_eq!(days, 731);
        let ytd = crate::dax_eval::evaluate(
            &ds,
            "CALCULATE(TOTALYTD([Total Sales], Dates[Date]), Dates[Year] = 2024)",
            &[],
        )
        .unwrap();
        let y = crate::dax_eval::evaluate(&ds, "CALCULATE([Total Sales], Dates[Year] = 2024)", &[]).unwrap();
        assert!((ytd.as_f64().unwrap() - y.as_f64().unwrap()).abs() < 1e-3);
        let msg = ds
            .add_relationship(&FieldRef::new("Sales", "Territory Key"), &FieldRef::new("Territory", "Territory Key"), true)
            .unwrap();
        assert!(msg.contains("*:1") && msg.contains("both"), "{msg}");
    }
}
