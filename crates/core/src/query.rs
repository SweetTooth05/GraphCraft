//! Query planning and the `DataView` contract.
//!
//! The shape is deliberately close to Power BI: a query declares `From`,
//! `Select`, `Where` and `OrderBy`; the host resolves it and hands the visual a
//! `DataView` made of column metadata plus category/value arrays. Optional
//! `highlights` carry the cross-highlighted values, exactly like
//! `DataViewValueColumn.highlights` in `powerbi-visuals-api`.

use crate::dataset::{Dataset, FieldRef, MeasureExpr};
use crate::value::{DataType, Value, format_value};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Agg {
    Sum,
    Avg,
    Min,
    Max,
    Count,
    CountDistinct,
    Median,
}

impl Agg {
    pub fn label(self) -> &'static str {
        match self {
            Agg::Sum => "Sum",
            Agg::Avg => "Avg",
            Agg::Min => "Min",
            Agg::Max => "Max",
            Agg::Count => "Count",
            Agg::CountDistinct => "Count distinct",
            Agg::Median => "Median",
        }
    }

    pub fn query_prefix(self) -> &'static str {
        match self {
            Agg::Sum => "Sum",
            Agg::Avg => "Avg",
            Agg::Min => "Min",
            Agg::Max => "Max",
            Agg::Count => "Count",
            Agg::CountDistinct => "CountDistinct",
            Agg::Median => "Median",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(untagged)]
pub enum MeasureRef {
    Named(String),
    Inline(InlineMeasure),
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct InlineMeasure {
    pub field: FieldRef,
    #[serde(default = "default_agg")]
    pub agg: Agg,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<String>,
}

fn default_agg() -> Agg {
    Agg::Sum
}

impl MeasureRef {
    pub fn query_ref(&self) -> String {
        match self {
            MeasureRef::Named(n) => n.clone(),
            MeasureRef::Inline(i) => format!("{}({})", i.agg.query_prefix(), i.field.query_ref()),
        }
    }

    pub fn display(&self) -> String {
        match self {
            MeasureRef::Named(n) => n
                .split_once('.')
                .map(|(_, d)| d.to_string())
                .unwrap_or_else(|| n.clone()),
            MeasureRef::Inline(i) => format!("{} of {}", i.agg.label(), i.field.column),
        }
    }

    pub fn dependencies(&self, ds: &Dataset, out: &mut Vec<FieldRef>) {
        match self {
            MeasureRef::Named(n) => {
                if let Some(m) = ds.measure(n) {
                    m.expr.dependencies(out);
                }
            }
            MeasureRef::Inline(i) => out.push(i.field.clone()),
        }
    }

    pub fn format(&self, ds: &Dataset) -> Option<String> {
        match self {
            MeasureRef::Named(n) => ds.measure(n).and_then(|m| m.format.clone()),
            MeasureRef::Inline(i) => i.format.clone().or_else(|| match i.agg {
                Agg::Count | Agg::CountDistinct => Some("#,0".into()),
                _ => Some("#,0.00".into()),
            }),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Filter {
    Eq { field: FieldRef, value: Value },
    In { field: FieldRef, values: Vec<Value> },
    Gt { field: FieldRef, value: f64 },
    Lt { field: FieldRef, value: f64 },
    Between { field: FieldRef, min: f64, max: f64 },
    Contains { field: FieldRef, text: String },
    NotNull { field: FieldRef },
}

impl Filter {
    pub fn field(&self) -> &FieldRef {
        match self {
            Filter::Eq { field, .. }
            | Filter::In { field, .. }
            | Filter::Gt { field, .. }
            | Filter::Lt { field, .. }
            | Filter::Between { field, .. }
            | Filter::Contains { field, .. }
            | Filter::NotNull { field } => field,
        }
    }

    fn matches(&self, v: &Value) -> bool {
        match self {
            Filter::Eq { value, .. } => {
                if let (Some(a), Some(b)) = (v.as_f64(), value.as_f64()) {
                    (a - b).abs() < 1e-9
                } else {
                    v.as_text().eq_ignore_ascii_case(&value.as_text())
                }
            }
            Filter::In { values, .. } => values.iter().any(|x| {
                if let (Some(a), Some(b)) = (v.as_f64(), x.as_f64()) {
                    (a - b).abs() < 1e-9
                } else {
                    v.as_text().eq_ignore_ascii_case(&x.as_text())
                }
            }),
            Filter::Gt { value, .. } => v.as_f64().map(|x| x > *value).unwrap_or(false),
            Filter::Lt { value, .. } => v.as_f64().map(|x| x < *value).unwrap_or(false),
            Filter::Between { min, max, .. } => {
                v.as_f64().map(|x| x >= *min && x <= *max).unwrap_or(false)
            }
            Filter::Contains { text, .. } => {
                v.as_text().to_lowercase().contains(&text.to_lowercase())
            }
            Filter::NotNull { .. } => !v.is_null(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SortDir {
    Asc,
    Desc,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "by", rename_all = "snake_case")]
pub enum OrderBy {
    Measure {
        index: usize,
        #[serde(default = "desc")]
        dir: SortDir,
    },
    Category {
        index: usize,
        #[serde(default = "asc")]
        dir: SortDir,
    },
    CategoryValue {
        /// Sort by the numeric value of a category column (e.g. Month Index).
        field: FieldRef,
        #[serde(default = "asc")]
        dir: SortDir,
    },
}

fn desc() -> SortDir {
    SortDir::Desc
}
fn asc() -> SortDir {
    SortDir::Asc
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Query {
    #[serde(default)]
    pub group_by: Vec<FieldRef>,
    #[serde(default)]
    pub values: Vec<MeasureRef>,
    #[serde(default)]
    pub filters: Vec<Filter>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub order_by: Option<OrderBy>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top_n: Option<usize>,
    #[serde(default)]
    pub others: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct DataViewColumn {
    pub display: String,
    pub query_ref: String,
    #[serde(default)]
    pub roles: Vec<String>,
    #[serde(rename = "type")]
    pub dtype: Option<DataType>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<String>,
    #[serde(default)]
    pub is_measure: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Series {
    pub name: String,
    pub query_ref: String,
    pub values: Vec<Value>,
    /// Cross-highlighted values. `None` means "no highlight context".
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub highlights: Vec<Option<f64>>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct DataView {
    /// `categorical`, `table` or `single`.
    pub kind: String,
    pub columns: Vec<DataViewColumn>,
    /// One row per group; one entry per category column.
    pub categories: Vec<Vec<Value>>,
    pub series: Vec<Series>,
    #[serde(default)]
    pub row_count: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reduction: Option<Reduction>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Reduction {
    pub groups_before_limit: usize,
    pub groups_after_limit: usize,
    pub top_n: Option<usize>,
    pub others_bucket: bool,
    pub rows_scanned: usize,
}

impl DataView {
    pub fn category_values(&self, index: usize) -> Vec<String> {
        self.categories
            .iter()
            .map(|r| r.get(index).map(|v| v.as_text()).unwrap_or_default())
            .collect()
    }
}

pub fn execute(ds: &Dataset, q: &Query, highlight: Option<&[Filter]>) -> Result<DataView, String> {
    let mut needed: Vec<FieldRef> = q.group_by.clone();
    for v in &q.values {
        v.dependencies(ds, &mut needed);
    }
    for f in &q.filters {
        needed.push(f.field().clone());
    }
    if let Some(OrderBy::CategoryValue { field, .. }) = &q.order_by {
        needed.push(field.clone());
    }
    if let Some(hf) = highlight {
        for f in hf {
            needed.push(f.field().clone());
        }
    }
    dedupe(&mut needed);
    if needed.is_empty() {
        return Err("the visual has no fields".into());
    }

    let joined = ds.joined(&needed)?;
    let group_idx: Vec<usize> = q
        .group_by
        .iter()
        .map(|f| joined.index_of(f).ok_or_else(|| format!("missing {f}")))
        .collect::<Result<_, _>>()?;

    // Row selection happens before grouping, as in a DAX filter context.
    let mut rows: Vec<usize> = Vec::with_capacity(joined.rows.len());
    'row: for (i, row) in joined.rows.iter().enumerate() {
        for f in &q.filters {
            let idx = joined.index_of(f.field()).ok_or("filter field missing")?;
            if !f.matches(&row[idx]) {
                continue 'row;
            }
        }
        rows.push(i);
    }

    let mut groups: Vec<(Vec<Value>, Vec<usize>)> = Vec::new();
    if group_idx.is_empty() {
        groups.push((vec![], rows.clone()));
    } else {
        let mut lookup: HashMap<String, usize> = HashMap::new();
        for &ri in &rows {
            let key_values: Vec<Value> = group_idx
                .iter()
                .map(|i| joined.rows[ri][*i].clone())
                .collect();
            let key = key_values
                .iter()
                .map(|v| v.key())
                .collect::<Vec<_>>()
                .join("\u{1f}");
            match lookup.get(&key) {
                Some(&gi) => groups[gi].1.push(ri),
                None => {
                    lookup.insert(key, groups.len());
                    groups.push((key_values, vec![ri]));
                }
            }
        }
    }

    // Per-group measure values.
    let mut series: Vec<Series> = q
        .values
        .iter()
        .map(|v| Series {
            name: v.display(),
            query_ref: v.query_ref(),
            values: Vec::with_capacity(groups.len()),
            highlights: Vec::new(),
        })
        .collect();

    let mut group_values: Vec<Vec<Value>> = Vec::with_capacity(groups.len());
    for (key, members) in &groups {
        group_values.push(key.clone());
        for (si, v) in q.values.iter().enumerate() {
            series[si]
                .values
                .push(evaluate_ref(ds, &joined, members, v));
        }
    }

    // Cross-highlight: recompute each group with the selection intersected.
    if let Some(hf) = highlight {
        for s in &mut series {
            s.highlights = vec![None; group_values.len()];
        }
        for (gi, (_, members)) in groups.iter().enumerate() {
            let filtered: Vec<usize> = members
                .iter()
                .copied()
                .filter(|ri| {
                    hf.iter().all(|f| {
                        joined
                            .index_of(f.field())
                            .map(|idx| f.matches(&joined.rows[*ri][idx]))
                            .unwrap_or(true)
                    })
                })
                .collect();
            for (si, v) in q.values.iter().enumerate() {
                series[si].highlights[gi] = if filtered.is_empty() {
                    None
                } else {
                    evaluate_ref(ds, &joined, &filtered, v).as_f64()
                };
            }
        }
    }

    let mut order: Vec<usize> = (0..groups.len()).collect();
    match &q.order_by {
        Some(OrderBy::Measure { index, dir }) => {
            let s = series
                .get(*index)
                .ok_or("order_by measure index out of range")?;
            order.sort_by(|a, b| {
                let va = s.values[*a].as_f64().unwrap_or(f64::NEG_INFINITY);
                let vb = s.values[*b].as_f64().unwrap_or(f64::NEG_INFINITY);
                match dir {
                    SortDir::Asc => va.partial_cmp(&vb).unwrap_or(std::cmp::Ordering::Equal),
                    SortDir::Desc => vb.partial_cmp(&va).unwrap_or(std::cmp::Ordering::Equal),
                }
            });
        }
        Some(OrderBy::Category { index, dir }) => {
            order.sort_by(|a, b| {
                let va = group_values[*a].get(*index).cloned().unwrap_or(Value::Null);
                let vb = group_values[*b].get(*index).cloned().unwrap_or(Value::Null);
                let ord = va.cmp_value(&vb);
                match dir {
                    SortDir::Asc => ord,
                    SortDir::Desc => ord.reverse(),
                }
            });
        }
        Some(OrderBy::CategoryValue { field, dir }) => {
            let Some(idx) = joined.index_of(field) else {
                return Err(format!("order field {field} missing"));
            };
            let mut cat_key: Vec<Value> = Vec::with_capacity(groups.len());
            for (_, members) in &groups {
                let v = members
                    .first()
                    .map(|ri| joined.rows[*ri][idx].clone())
                    .unwrap_or(Value::Null);
                cat_key.push(v);
            }
            order.sort_by(|a, b| {
                let ord = cat_key[*a].cmp_value(&cat_key[*b]);
                match dir {
                    SortDir::Asc => ord,
                    SortDir::Desc => ord.reverse(),
                }
            });
        }
        None => {}
    }

    let groups_before = order.len();
    let total_rows = rows.len();
    let mut others_bucket = false;
    if let Some(n) = q.top_n {
        if order.len() > n && n > 0 {
            let keep: Vec<usize> = order.iter().take(n).copied().collect();
            let rest: Vec<usize> = order.iter().skip(n).copied().collect();
            if q.others && !rest.is_empty() {
                others_bucket = true;
                let mut other = vec![Value::Text("Others".into())];
                for _ in 1..q.group_by.len().max(1) {
                    other.push(Value::Text(String::new()));
                }
                group_values.push(other);
                for s in &mut series {
                    let sum: f64 = rest.iter().filter_map(|i| s.values[*i].as_f64()).sum();
                    s.values.push(Value::Number(sum));
                    if !s.highlights.is_empty() {
                        let hsum: f64 = rest
                            .iter()
                            .filter_map(|i| s.highlights.get(*i).copied().flatten())
                            .sum();
                        s.highlights.push(Some(hsum));
                    }
                }
                let mut new_order = keep;
                new_order.push(group_values.len() - 1);
                order = new_order;
            } else {
                order = keep;
            }
        }
    }

    let ordered_values: Vec<Vec<Value>> = order.iter().map(|i| group_values[*i].clone()).collect();
    for s in &mut series {
        s.values = order.iter().map(|i| s.values[*i].clone()).collect();
        if !s.highlights.is_empty() {
            s.highlights = order.iter().map(|i| s.highlights[*i]).collect();
        }
    }

    let mut columns = Vec::new();
    for f in &q.group_by {
        let col = ds.column(f);
        columns.push(DataViewColumn {
            display: col
                .map(|_| f.column.clone())
                .unwrap_or_else(|| f.column.clone()),
            query_ref: f.query_ref(),
            roles: vec!["Category".into()],
            dtype: col.map(|c| c.data_type),
            format: col.and_then(|c| c.format.clone()),
            is_measure: false,
            group: Some(f.table.clone()),
        });
    }
    for s in &series {
        columns.push(DataViewColumn {
            display: s.name.clone(),
            query_ref: s.query_ref.clone(),
            roles: vec!["Values".into()],
            dtype: Some(DataType::Decimal),
            format: None,
            is_measure: true,
            group: None,
        });
    }
    for (i, c) in columns.iter_mut().enumerate() {
        if i >= q.group_by.len() {
            let vi = i - q.group_by.len();
            c.format = q.values.get(vi).and_then(|v| v.format(ds));
        }
    }

    let mut warnings = Vec::new();
    if q.group_by.len() > 3 {
        warnings.push("More than three grouping levels can make a chart hard to read.".into());
    }
    if !series.is_empty()
        && series.iter().all(|s| s.values.iter().all(|v| v.is_null()))
        && total_rows > 0
    {
        warnings.push("The measure returned no values for this filter.".into());
    }

    Ok(DataView {
        kind: if q.group_by.is_empty() {
            "single".into()
        } else {
            "categorical".into()
        },
        columns,
        categories: ordered_values,
        series,
        row_count: total_rows,
        reduction: Some(Reduction {
            groups_before_limit: groups_before,
            groups_after_limit: order.len(),
            top_n: q.top_n,
            others_bucket,
            rows_scanned: joined.rows.len(),
        }),
        warnings,
    })
}

fn dedupe(v: &mut Vec<FieldRef>) {
    let mut seen = std::collections::HashSet::new();
    v.retain(|f| seen.insert(f.query_ref().to_lowercase()));
}

pub fn evaluate_ref(
    ds: &Dataset,
    joined: &crate::dataset::JoinedTable,
    members: &[usize],
    v: &MeasureRef,
) -> Value {
    match v {
        MeasureRef::Inline(i) => agg_field(joined, members, &i.field, i.agg),
        MeasureRef::Named(name) => match ds.measure(name) {
            Some(m) => eval_expr(joined, members, &m.expr),
            None => Value::Null,
        },
    }
}

fn eval_expr(joined: &crate::dataset::JoinedTable, members: &[usize], e: &MeasureExpr) -> Value {
    match e {
        MeasureExpr::Sum { field } => agg_field(joined, members, field, Agg::Sum),
        MeasureExpr::Avg { field } => agg_field(joined, members, field, Agg::Avg),
        MeasureExpr::Min { field } => agg_field(joined, members, field, Agg::Min),
        MeasureExpr::Max { field } => agg_field(joined, members, field, Agg::Max),
        MeasureExpr::Count { field } => agg_field(joined, members, field, Agg::Count),
        MeasureExpr::CountDistinct { field } => {
            agg_field(joined, members, field, Agg::CountDistinct)
        }
        MeasureExpr::Median { field } => agg_field(joined, members, field, Agg::Median),
        MeasureExpr::Ratio { num, den } => {
            let a = eval_expr(joined, members, num).as_f64();
            let b = eval_expr(joined, members, den).as_f64();
            match (a, b) {
                (Some(a), Some(b)) if b.abs() > 1e-12 => Value::Number(a / b),
                _ => Value::Null,
            }
        }
        MeasureExpr::Difference { a, b } => {
            let x = eval_expr(joined, members, a).as_f64();
            let y = eval_expr(joined, members, b).as_f64();
            match (x, y) {
                (Some(x), Some(y)) => Value::Number(x - y),
                _ => Value::Null,
            }
        }
    }
}

fn agg_field(
    joined: &crate::dataset::JoinedTable,
    members: &[usize],
    field: &FieldRef,
    agg: Agg,
) -> Value {
    let Some(idx) = joined.index_of(field) else {
        return Value::Null;
    };
    let vals: Vec<&Value> = members
        .iter()
        .filter_map(|m| joined.rows.get(*m).and_then(|r| r.get(idx)))
        .filter(|v| !v.is_null())
        .collect();
    match agg {
        Agg::Sum => Value::Number(vals.iter().filter_map(|v| v.as_f64()).sum()),
        Agg::Avg => {
            let nums: Vec<f64> = vals.iter().filter_map(|v| v.as_f64()).collect();
            if nums.is_empty() {
                Value::Null
            } else {
                Value::Number(nums.iter().sum::<f64>() / nums.len() as f64)
            }
        }
        Agg::Min => {
            let mut best: Option<Value> = None;
            for v in &vals {
                best = Some(match best {
                    None => (*v).clone(),
                    Some(b) => {
                        if v.cmp_value(&b) == std::cmp::Ordering::Less {
                            (*v).clone()
                        } else {
                            b
                        }
                    }
                });
            }
            best.unwrap_or(Value::Null)
        }
        Agg::Max => {
            let mut best: Option<Value> = None;
            for v in &vals {
                best = Some(match best {
                    None => (*v).clone(),
                    Some(b) => {
                        if v.cmp_value(&b) == std::cmp::Ordering::Greater {
                            (*v).clone()
                        } else {
                            b
                        }
                    }
                });
            }
            best.unwrap_or(Value::Null)
        }
        Agg::Count => Value::Number(vals.len() as f64),
        Agg::CountDistinct => {
            let mut seen = std::collections::HashSet::new();
            for v in &vals {
                seen.insert(v.key());
            }
            Value::Number(seen.len() as f64)
        }
        Agg::Median => {
            let mut nums: Vec<f64> = vals.iter().filter_map(|v| v.as_f64()).collect();
            if nums.is_empty() {
                return Value::Null;
            }
            nums.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
            let mid = nums.len() / 2;
            if nums.len() % 2 == 0 {
                Value::Number((nums[mid - 1] + nums[mid]) / 2.0)
            } else {
                Value::Number(nums[mid])
            }
        }
    }
}

/// Human readable table for MCP text content.
pub fn dataview_to_text(dv: &DataView, max_rows: usize) -> String {
    let mut out = String::new();
    let mut heads: Vec<String> = dv.columns.iter().map(|c| c.display.clone()).collect();
    if heads.is_empty() {
        return "(no columns)".into();
    }
    out.push_str(&heads.join(" | "));
    out.push('\n');
    out.push_str(
        &heads
            .iter()
            .map(|h| "-".repeat(h.len().max(3)))
            .collect::<Vec<_>>()
            .join("-+-"),
    );
    out.push('\n');
    for (i, cats) in dv.categories.iter().enumerate().take(max_rows) {
        heads.clear();
        for c in cats {
            heads.push(c.as_text());
        }
        for s in &dv.series {
            let v = s.values.get(i).cloned().unwrap_or(Value::Null);
            let fmt = dv
                .columns
                .iter()
                .find(|c| c.query_ref == s.query_ref)
                .and_then(|c| c.format.clone());
            heads.push(format_value(&v, fmt.as_deref(), v.type_of()));
        }
        out.push_str(&heads.join(" | "));
        out.push('\n');
    }
    if dv.categories.len() > max_rows {
        out.push_str(&format!(
            "... {} more groups\n",
            dv.categories.len() - max_rows
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dataset::demo_dataset;

    fn q_sales_by_continent() -> Query {
        Query {
            group_by: vec![FieldRef::new("Territory", "Continent")],
            values: vec![MeasureRef::Named("Sales.Total Sales".into())],
            ..Default::default()
        }
    }

    #[test]
    fn groups_and_sums_across_join() {
        let ds = demo_dataset();
        let dv = execute(&ds, &q_sales_by_continent(), None).unwrap();
        assert_eq!(dv.categories.len(), 4);
        let total: f64 = dv.series[0].values.iter().filter_map(|v| v.as_f64()).sum();
        let all = execute(
            &ds,
            &Query {
                group_by: vec![],
                values: vec![MeasureRef::Named("Sales.Total Sales".into())],
                ..Default::default()
            },
            None,
        )
        .unwrap();
        let all_total = all.series[0].values[0].as_f64().unwrap();
        assert!((total - all_total).abs() < 1.0);
    }

    #[test]
    fn avg_order_value_is_ratio() {
        let ds = demo_dataset();
        let dv = execute(
            &ds,
            &Query {
                group_by: vec![],
                values: vec![MeasureRef::Named("Sales.Avg Order Value".into())],
                ..Default::default()
            },
            None,
        )
        .unwrap();
        let v = dv.series[0].values[0].as_f64().unwrap();
        assert!(v > 100.0 && v < 100_000.0);
    }

    #[test]
    fn top_n_with_others() {
        let ds = demo_dataset();
        let mut q = Query {
            group_by: vec![FieldRef::new("Product", "Product")],
            values: vec![MeasureRef::Named("Sales.Total Sales".into())],
            order_by: Some(OrderBy::Measure {
                index: 0,
                dir: SortDir::Desc,
            }),
            top_n: Some(3),
            others: true,
            ..Default::default()
        };
        let dv = execute(&ds, &q, None).unwrap();
        assert_eq!(dv.categories.len(), 4);
        assert!(dv.reduction.as_ref().unwrap().others_bucket);
        q.others = false;
        let dv = execute(&ds, &q, None).unwrap();
        assert_eq!(dv.categories.len(), 3);
    }

    #[test]
    fn string_filter_and_highlight() {
        let ds = demo_dataset();
        let q = Query {
            group_by: vec![FieldRef::new("Territory", "Continent")],
            values: vec![MeasureRef::Named("Sales.Total Sales".into())],
            ..Default::default()
        };
        let dv = execute(&ds, &q, None).unwrap();
        let all: f64 = dv.series[0].values.iter().filter_map(|v| v.as_f64()).sum();
        let hl = vec![Filter::Eq {
            field: FieldRef::new("Territory", "Continent"),
            value: Value::Text("Europe".into()),
        }];
        let dv2 = execute(&ds, &q, Some(&hl)).unwrap();
        let europe_idx = dv2
            .categories
            .iter()
            .position(|c| c[0].as_text() == "Europe")
            .unwrap();
        let europe = dv2.series[0].highlights[europe_idx].unwrap();
        assert!(europe > 0.0 && europe < all);
        let total: f64 = dv2.series[0].values.iter().filter_map(|v| v.as_f64()).sum();
        assert!((total - all).abs() < 1.0);
        assert!(
            dv2.series[0]
                .highlights
                .iter()
                .enumerate()
                .all(|(i, h)| if i == europe_idx {
                    h.is_some()
                } else {
                    h.is_none()
                })
        );
    }

    #[test]
    fn median_and_distinct_count() {
        let ds = demo_dataset();
        let dv = execute(
            &ds,
            &Query {
                group_by: vec![FieldRef::new("Product", "Product Category")],
                values: vec![
                    MeasureRef::Inline(InlineMeasure {
                        field: FieldRef::new("Sales", "Order Quantity"),
                        agg: Agg::Median,
                        format: None,
                    }),
                    MeasureRef::Inline(InlineMeasure {
                        field: FieldRef::new("Sales", "Order Id"),
                        agg: Agg::CountDistinct,
                        format: None,
                    }),
                ],
                ..Default::default()
            },
            None,
        )
        .unwrap();
        assert_eq!(dv.categories.len(), 4);
        assert!(
            dv.series[0]
                .values
                .iter()
                .all(|v| v.as_f64().unwrap() > 0.0)
        );
        assert!(
            dv.series[1]
                .values
                .iter()
                .all(|v| v.as_f64().unwrap() > 100.0)
        );
    }
}
