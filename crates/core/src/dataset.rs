//! Datasets, star-schema relationships and the built-in demo model.

use crate::value::{DataType, Value, parse_date};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fmt;
use std::path::Path;

/// A field is always qualified, matching Power BI's `Table.Column` query refs.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FieldRef {
    pub table: String,
    pub column: String,
}

impl FieldRef {
    pub fn new(table: impl Into<String>, column: impl Into<String>) -> Self {
        Self {
            table: table.into(),
            column: column.into(),
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        let (t, c) = s.split_once('.')?;
        Some(Self::new(t.trim(), c.trim()))
    }

    pub fn query_ref(&self) -> String {
        format!("{}.{}", self.table, self.column)
    }
}

impl fmt::Display for FieldRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}", self.table, self.column)
    }
}

impl Serialize for FieldRef {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.query_ref())
    }
}

impl<'de> Deserialize<'de> for FieldRef {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        FieldRef::parse(&s).ok_or_else(|| {
            serde::de::Error::custom(format!(
                "expected 'Table.Column' field reference, got {s:?}"
            ))
        })
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Column {
    pub name: String,
    #[serde(rename = "type")]
    pub data_type: DataType,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default)]
    pub hidden: bool,
    /// DAX expression of a calculated column (evaluated per row on refresh).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expression: Option<String>,
}

impl Column {
    pub fn new(name: impl Into<String>, data_type: DataType) -> Column {
        Column {
            name: name.into(),
            data_type,
            format: None,
            description: None,
            hidden: false,
            expression: None,
        }
    }

    pub fn fmt(mut self, f: &str) -> Column {
        self.format = Some(f.into());
        self
    }

    pub fn desc(mut self, d: &str) -> Column {
        self.description = Some(d.into());
        self
    }
}

/// Raw data a table was loaded with, before any Power Query step.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TableSource {
    pub columns: Vec<Column>,
    pub rows: Vec<Vec<Value>>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Table {
    pub name: String,
    pub columns: Vec<Column>,
    pub rows: Vec<Vec<Value>>,
    /// Power Query "Applied steps", replayed over `source` on refresh.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub steps: Vec<crate::transform::Step>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<TableSource>,
    /// "Mark as date table": time intelligence replaces every filter on it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub date_column: Option<String>,
}

impl Table {
    pub fn new(name: impl Into<String>, columns: Vec<Column>, rows: Vec<Vec<Value>>) -> Table {
        Table {
            name: name.into(),
            columns,
            rows,
            steps: vec![],
            source: None,
            date_column: None,
        }
    }

    pub fn column_index(&self, column: &str) -> Option<usize> {
        self.columns.iter().position(|c| c.name == column)
    }

    pub fn column(&self, column: &str) -> Option<&Column> {
        self.columns.iter().find(|c| c.name == column)
    }

    pub fn row_count(&self) -> usize {
        self.rows.len()
    }

    pub fn distinct_values(&self, column: &str, limit: usize) -> Vec<String> {
        let Some(idx) = self.column_index(column) else {
            return vec![];
        };
        let mut seen = std::collections::BTreeSet::new();
        for row in &self.rows {
            if let Some(v) = row.get(idx) {
                if !v.is_null() {
                    seen.insert(v.as_text());
                }
            }
        }
        seen.into_iter().take(limit).collect()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CrossFilter {
    #[default]
    Single,
    Both,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Relationship {
    pub from_table: String,
    pub from_column: String,
    pub to_table: String,
    pub to_column: String,
    /// Cross filter direction. `Single` flows one side -> many side.
    #[serde(default, skip_serializing_if = "is_single")]
    pub cross_filter: CrossFilter,
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub active: bool,
}

fn yes() -> bool {
    true
}
fn is_true(b: &bool) -> bool {
    *b
}
fn is_single(c: &CrossFilter) -> bool {
    *c == CrossFilter::Single
}

impl Relationship {
    pub fn new(from: &FieldRef, to: &FieldRef) -> Relationship {
        Relationship {
            from_table: from.table.clone(),
            from_column: from.column.clone(),
            to_table: to.table.clone(),
            to_column: to.column.clone(),
            cross_filter: CrossFilter::Single,
            active: true,
        }
    }

    pub fn describe(&self) -> String {
        format!(
            "{}.{} -> {}.{}{}{}",
            self.from_table,
            self.from_column,
            self.to_table,
            self.to_column,
            if self.cross_filter == CrossFilter::Both {
                " (both)"
            } else {
                ""
            },
            if self.active { "" } else { " (inactive)" }
        )
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Dataset {
    pub name: String,
    pub tables: Vec<Table>,
    #[serde(default)]
    pub relationships: Vec<Relationship>,
    #[serde(default)]
    pub measures: Vec<Measure>,
    /// In-place edit counter, part of the index fingerprint.
    #[serde(skip)]
    pub version: u64,
    #[serde(skip)]
    pub cache: crate::model::IndexCache,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Measure {
    /// Qualified display name, e.g. `Sales.Total Margin %`.
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<String>,
    pub expr: MeasureExpr,
}

impl Measure {
    pub fn table(&self) -> &str {
        self.name.split_once('.').map(|(t, _)| t).unwrap_or("")
    }
    pub fn display(&self) -> &str {
        self.name
            .split_once('.')
            .map(|(_, c)| c)
            .unwrap_or(&self.name)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum MeasureExpr {
    Sum {
        field: FieldRef,
    },
    Avg {
        field: FieldRef,
    },
    Min {
        field: FieldRef,
    },
    Max {
        field: FieldRef,
    },
    Count {
        field: FieldRef,
    },
    CountDistinct {
        field: FieldRef,
    },
    Median {
        field: FieldRef,
    },
    Ratio {
        num: Box<MeasureExpr>,
        den: Box<MeasureExpr>,
    },
    Difference {
        a: Box<MeasureExpr>,
        b: Box<MeasureExpr>,
    },
    /// A DAX expression, evaluated by `crate::dax_eval` in filter context.
    Dax {
        expression: String,
    },
}

impl MeasureExpr {
    pub fn is_dax(&self) -> bool {
        matches!(self, MeasureExpr::Dax { .. })
    }

    /// Equivalent DAX source, so classic measures and DAX share one evaluator.
    pub fn to_dax(&self) -> String {
        fn col(f: &FieldRef) -> String {
            format!("'{}'[{}]", f.table, f.column)
        }
        match self {
            MeasureExpr::Sum { field } => format!("SUM({})", col(field)),
            MeasureExpr::Avg { field } => format!("AVERAGE({})", col(field)),
            MeasureExpr::Min { field } => format!("MIN({})", col(field)),
            MeasureExpr::Max { field } => format!("MAX({})", col(field)),
            MeasureExpr::Count { field } => format!("COUNT({})", col(field)),
            MeasureExpr::CountDistinct { field } => format!("DISTINCTCOUNT({})", col(field)),
            MeasureExpr::Median { field } => format!("MEDIAN({})", col(field)),
            MeasureExpr::Ratio { num, den } => format!("DIVIDE({}, {})", num.to_dax(), den.to_dax()),
            MeasureExpr::Difference { a, b } => format!("({}) - ({})", a.to_dax(), b.to_dax()),
            MeasureExpr::Dax { expression } => expression.clone(),
        }
    }

    pub fn dependencies(&self, out: &mut Vec<FieldRef>) {
        match self {
            MeasureExpr::Dax { expression } => {
                if let Ok(e) = crate::dax::parse(expression) {
                    e.columns(out);
                }
            }
            MeasureExpr::Sum { field }
            | MeasureExpr::Avg { field }
            | MeasureExpr::Min { field }
            | MeasureExpr::Max { field }
            | MeasureExpr::Count { field }
            | MeasureExpr::CountDistinct { field }
            | MeasureExpr::Median { field } => out.push(field.clone()),
            MeasureExpr::Ratio { num, den } => {
                num.dependencies(out);
                den.dependencies(out);
            }
            MeasureExpr::Difference { a, b } => {
                a.dependencies(out);
                b.dependencies(out);
            }
        }
    }
}

impl Dataset {
    pub fn new(name: impl Into<String>, tables: Vec<Table>) -> Dataset {
        Dataset {
            name: name.into(),
            tables,
            relationships: vec![],
            measures: vec![],
            version: 0,
            cache: Default::default(),
        }
    }

    /// The (cached) storage-engine index for this dataset.
    pub fn index(&self) -> std::sync::Arc<crate::model::ModelIndex> {
        self.cache.get_or_build(self)
    }

    /// `Value` serialises dates as plain numbers (untagged), so a freshly
    /// deserialised dataset holds numbers in date columns. Restore them.
    pub fn restore_types(&mut self) {
        fn fix(columns: &[Column], rows: &mut [Vec<Value>]) {
            let temporal: Vec<usize> = columns
                .iter()
                .enumerate()
                .filter(|(_, c)| c.data_type.is_temporal())
                .map(|(i, _)| i)
                .collect();
            if temporal.is_empty() {
                return;
            }
            for row in rows {
                for &i in &temporal {
                    if let Some(Value::Number(n)) = row.get(i) {
                        row[i] = Value::Date(*n as i64);
                    }
                }
            }
        }
        for t in &mut self.tables {
            fix(&t.columns, &mut t.rows);
            if let Some(src) = &mut t.source {
                fix(&src.columns, &mut src.rows);
            }
        }
        self.invalidate();
    }

    /// Call after editing cells in place so cached indexes are rebuilt.
    pub fn invalidate(&mut self) {
        self.version = self.version.wrapping_add(1);
    }

    pub fn table_mut(&mut self, name: &str) -> Option<&mut Table> {
        self.tables
            .iter_mut()
            .find(|t| t.name.eq_ignore_ascii_case(name))
    }

    pub fn table(&self, name: &str) -> Option<&Table> {
        self.tables
            .iter()
            .find(|t| t.name.eq_ignore_ascii_case(name))
    }

    pub fn column(&self, field: &FieldRef) -> Option<&Column> {
        self.table(&field.table)?.column(&field.column)
    }

    pub fn measure(&self, name: &str) -> Option<&Measure> {
        self.measures
            .iter()
            .find(|m| m.name.eq_ignore_ascii_case(name) || m.display().eq_ignore_ascii_case(name))
    }

    pub fn row_count(&self) -> usize {
        self.tables.iter().map(|t| t.rows.len()).max().unwrap_or(0)
    }

    pub fn fields(&self) -> impl Iterator<Item = (&Table, &Column)> {
        self.tables
            .iter()
            .flat_map(|t| t.columns.iter().map(move |c| (t, c)))
    }

    /// Relationship-aware join. Starts from the table that is related to all
    /// the other referenced tables and left-joins the rest through declared
    /// relationships (like a Power BI star schema).
    pub fn joined(&self, needed: &[FieldRef]) -> Result<JoinedTable, String> {
        let mut tables: Vec<String> = Vec::new();
        for f in needed {
            if !tables.iter().any(|t| t.eq_ignore_ascii_case(&f.table)) {
                tables.push(f.table.clone());
            }
        }
        if tables.is_empty() {
            return Err("query references no fields".into());
        }
        let base = self.pick_base(&tables)?;
        let mut order = vec![base.clone()];
        let mut remaining: Vec<String> = tables
            .iter()
            .filter(|t| !t.eq_ignore_ascii_case(&base))
            .cloned()
            .collect();
        // Greedy BFS over relationships.
        while !remaining.is_empty() {
            let mut progressed = false;
            for candidate in remaining.clone() {
                if order
                    .iter()
                    .any(|t| self.relationship_between(t, &candidate).is_some())
                {
                    order.push(candidate.clone());
                    remaining.retain(|t| !t.eq_ignore_ascii_case(&candidate));
                    progressed = true;
                }
            }
            if !progressed {
                return Err(format!(
                    "no relationship path from '{}' to [{}]",
                    base,
                    remaining.join(", ")
                ));
            }
        }

        let start = self.table(&order[0]).ok_or("base table missing")?;
        let mut rows: Vec<Vec<Value>> = start.rows.clone();

        // Physical row layout of the joined table, in join order.
        let mut full: Vec<FieldRef> = Vec::new();
        for t in &order {
            let table = self.table(t).ok_or("table missing")?;
            for c in &table.columns {
                full.push(FieldRef::new(&table.name, &c.name));
            }
        }
        let offset_of = |f: &FieldRef| {
            full.iter().position(|x| {
                x.table.eq_ignore_ascii_case(&f.table) && x.column.eq_ignore_ascii_case(&f.column)
            })
        };

        for next in &order[1..] {
            let right = self.table(next).ok_or("table missing")?;
            let Some(rel) = self.relationship_between(&order[0], next).or_else(|| {
                order
                    .iter()
                    .find_map(|t| self.relationship_between(t, next))
            }) else {
                return Err(format!("no relationship for table '{next}'"));
            };
            let (left_field, right_field) = if rel.from_table == *next {
                (
                    FieldRef::new(&rel.to_table, &rel.to_column),
                    FieldRef::new(&rel.from_table, &rel.from_column),
                )
            } else {
                (
                    FieldRef::new(&rel.from_table, &rel.from_column),
                    FieldRef::new(&rel.to_table, &rel.to_column),
                )
            };
            let Some(left_idx) = offset_of(&left_field) else {
                return Err(format!("join key {left_field} is not in the joined rows"));
            };
            let Some(right_idx) = right.column_index(&right_field.column) else {
                return Err(format!("join key {right_field} is missing"));
            };
            let mut index: HashMap<crate::value::VKey, Vec<usize>> = HashMap::new();
            for (i, row) in right.rows.iter().enumerate() {
                if let Some(v) = row.get(right_idx) {
                    index.entry(v.hkey()).or_default().push(i);
                }
            }
            let mut new_rows = Vec::with_capacity(rows.len());
            for row in rows {
                let matches = row.get(left_idx).and_then(|v| index.get(&v.hkey()));
                match matches {
                    None => {
                        let mut out = row;
                        out.extend(std::iter::repeat_n(Value::Null, right.columns.len()));
                        new_rows.push(out);
                    }
                    Some(ms) => {
                        for &m in ms {
                            let mut out = row.clone();
                            out.extend(right.rows[m].iter().cloned());
                            new_rows.push(out);
                        }
                    }
                }
            }
            rows = new_rows;
        }

        // Project only the columns we were asked for, preserving order.
        let mut projected_cols = Vec::with_capacity(needed.len());
        let mut offsets = Vec::with_capacity(needed.len());
        for f in needed {
            let Some(idx) = offset_of(f) else {
                return Err(format!("field {f} is not available after join"));
            };
            let col = self
                .column(f)
                .ok_or_else(|| format!("unknown column {f}"))?;
            projected_cols.push((f.clone(), col.data_type, col.format.clone()));
            offsets.push(idx);
        }
        let projected_rows: Vec<Vec<Value>> = rows
            .into_iter()
            .map(|row| {
                offsets
                    .iter()
                    .map(|&i| row.get(i).cloned().unwrap_or(Value::Null))
                    .collect()
            })
            .collect();
        Ok(JoinedTable {
            columns: projected_cols,
            rows: projected_rows,
        })
    }

    fn pick_base(&self, tables: &[String]) -> Result<String, String> {
        if tables.len() == 1 {
            return Ok(tables[0].clone());
        }
        for candidate in tables {
            let all_related = tables.iter().all(|other| {
                other == candidate || self.relationship_between(candidate, other).is_some()
            });
            if all_related {
                return Ok(candidate.clone());
            }
        }
        Err(format!(
            "tables [{}] are not connected by relationships",
            tables.join(", ")
        ))
    }

    pub fn relationship_between(&self, a: &str, b: &str) -> Option<Relationship> {
        self.relationships
            .iter()
            .find(|r| {
                (r.from_table.eq_ignore_ascii_case(a) && r.to_table.eq_ignore_ascii_case(b))
                    || (r.from_table.eq_ignore_ascii_case(b) && r.to_table.eq_ignore_ascii_case(a))
            })
            .cloned()
    }

    pub fn from_csv(path: &Path, name: &str) -> Result<Self, String> {
        let mut rdr = csv::ReaderBuilder::new()
            .has_headers(true)
            .flexible(true)
            .from_path(path)
            .map_err(|e| format!("open {}: {e}", path.display()))?;
        let headers: Vec<String> = rdr
            .headers()
            .map_err(|e| e.to_string())?
            .iter()
            .map(|h| h.trim().to_string())
            .collect();
        let mut raw: Vec<Vec<String>> = Vec::new();
        for rec in rdr.records().take(200_000) {
            let rec = rec.map_err(|e| e.to_string())?;
            let mut row: Vec<String> = rec.iter().map(|s| s.trim().to_string()).collect();
            row.resize(headers.len(), String::new());
            raw.push(row);
        }
        let mut columns = Vec::new();
        for (i, h) in headers.iter().enumerate() {
            let dtype;
            let mut seen = false;
            let mut has_decimal = false;
            let mut has_bool = false;
            let mut has_date = false;
            let mut all_dates = true;
            let mut all_ints = true;
            for row in raw.iter().take(500) {
                let s = row.get(i).map(|s| s.as_str()).unwrap_or("");
                if s.is_empty() {
                    continue;
                }
                seen = true;
                if parse_date(s).is_some() {
                    has_date = true;
                } else {
                    all_dates = false;
                }
                if let Ok(v) = s.parse::<f64>() {
                    if v.fract() != 0.0 {
                        has_decimal = true;
                        all_ints = false;
                    }
                } else {
                    all_ints = false;
                }
                if matches!(s.to_lowercase().as_str(), "true" | "false" | "yes" | "no") {
                    has_bool = true;
                }
            }
            if !seen {
                dtype = DataType::Text;
            } else if all_dates && has_date {
                dtype = DataType::Date;
            } else if has_bool && !all_ints {
                dtype = DataType::Boolean;
            } else if all_ints {
                dtype = DataType::Integer;
            } else if has_decimal {
                dtype = DataType::Decimal;
            } else {
                dtype = DataType::Text;
            }
            columns.push(Column::new(h.clone(), dtype));
        }
        let mut rows = Vec::with_capacity(raw.len());
        for r in raw {
            let mut row = Vec::with_capacity(r.len());
            for (i, s) in r.iter().enumerate() {
                let dt = columns[i].data_type;
                let v = if s.is_empty() {
                    Value::Null
                } else {
                    match dt {
                        DataType::Integer => s
                            .parse::<f64>()
                            .map(Value::Number)
                            .unwrap_or_else(|_| Value::Text(s.clone())),
                        DataType::Decimal => s
                            .parse::<f64>()
                            .map(Value::Number)
                            .unwrap_or_else(|_| Value::Text(s.clone())),
                        DataType::Boolean => match s.to_lowercase().as_str() {
                            "true" | "yes" | "1" => Value::Bool(true),
                            "false" | "no" | "0" => Value::Bool(false),
                            _ => Value::Text(s.clone()),
                        },
                        DataType::Date | DataType::DateTime => parse_date(s)
                            .map(|(ms, _)| Value::Date(ms))
                            .unwrap_or_else(|| Value::Text(s.clone())),
                        DataType::Text => Value::Text(s.clone()),
                    }
                };
                row.push(v);
            }
            rows.push(row);
        }
        Ok(Dataset::new(name, vec![Table::new(name, columns, rows)]))
    }
}

#[derive(Clone, Debug)]
pub struct JoinedTable {
    pub columns: Vec<(FieldRef, DataType, Option<String>)>,
    pub rows: Vec<Vec<Value>>,
}

impl JoinedTable {
    pub fn index_of(&self, field: &FieldRef) -> Option<usize> {
        self.columns.iter().position(|(f, _, _)| {
            f.table.eq_ignore_ascii_case(&field.table) && f.column.eq_ignore_ascii_case(&field.column)
        })
    }
}

// ---------------------------------------------------------------------------
// Demo model
// ---------------------------------------------------------------------------

pub fn demo_dataset() -> Dataset {
    // Small deterministic LCG so the demo data is stable across runs.
    let mut state: u64 = 0x9E37_79B9_7F4A_7C15;
    let mut next = move || {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (state >> 33) as f64 / (1u64 << 31) as f64
    };

    let products: &[(&str, &str, &str, f64)] = &[
        ("Aurora", "Hardware", "Sensor Kit", 420.0),
        ("Aurora", "Hardware", "Gateway", 780.0),
        ("Aurora", "Hardware", "Edge Hub", 1240.0),
        ("Meridian", "Software", "Analytics Seat", 210.0),
        ("Meridian", "Software", "Automation Pack", 640.0),
        ("Meridian", "Software", "Data Connector", 180.0),
        ("Kestrel", "Services", "Onboarding", 2600.0),
        ("Kestrel", "Services", "Support Plan", 1450.0),
        ("Kestrel", "Services", "Workshop", 3200.0),
        ("Nimbus", "Hardware", "Drone Unit", 5200.0),
        ("Nimbus", "Hardware", "Battery Pack", 360.0),
        ("Nimbus", "Software", "Fleet Console", 930.0),
    ];
    let territories: &[(&str, &str, &str)] = &[
        ("Europe", "Germany", "EMEA"),
        ("Europe", "France", "EMEA"),
        ("Europe", "United Kingdom", "EMEA"),
        ("North America", "United States", "AMER"),
        ("North America", "Canada", "AMER"),
        ("Asia Pacific", "Japan", "APAC"),
        ("Asia Pacific", "Australia", "APAC"),
        ("Latin America", "Brazil", "LATAM"),
    ];

    let mut product_rows = Vec::new();
    let product_columns = vec![
        Column::new("Product Key", DataType::Integer).desc("Surrogate key"),
        Column::new("Product Category", DataType::Text).desc("Hardware / Software / Services"),
        Column::new("Product Subcategory", DataType::Text),
        Column::new("Product", DataType::Text),
        Column::new("List Price", DataType::Decimal)
            .fmt("\\$#,0")
            .desc("Catalog price per unit"),
    ];
    for (i, (cat, sub, product, price)) in products.iter().enumerate() {
        product_rows.push(vec![
            Value::Number((i + 1) as f64),
            Value::Text(cat.to_string()),
            Value::Text(sub.to_string()),
            Value::Text(product.to_string()),
            Value::Number(*price),
        ]);
    }

    let mut territory_rows = Vec::new();
    let territory_columns = vec![
        Column::new("Territory Key", DataType::Integer),
        Column::new("Continent", DataType::Text).desc("Sales territory continent"),
        Column::new("Country", DataType::Text).desc("Sales territory country"),
        Column::new("Region", DataType::Text),
    ];
    for (i, (continent, country, region)) in territories.iter().enumerate() {
        territory_rows.push(vec![
            Value::Number((i + 1) as f64),
            Value::Text(continent.to_string()),
            Value::Text(country.to_string()),
            Value::Text(region.to_string()),
        ]);
    }

    // Calendar: two full years.
    let calendar_columns = vec![
        Column::new("Date", DataType::Date).fmt("yyyy-MM-dd"),
        Column::new("Year", DataType::Integer).fmt("0"),
        Column::new("Quarter", DataType::Text),
        Column::new("Month", DataType::Text).desc("Month name, chronological order"),
        Column::new("Month Index", DataType::Integer)
            .desc("1-12, used to sort months chronologically"),
    ];
    let mut calendar_rows = Vec::new();
    let month_names = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    // A daily date dimension, the way Power BI relates a fact table to a
    // calendar table. Month-level rows would only match day-1 facts.
    let mut day = chrono::NaiveDate::from_ymd_opt(2023, 1, 1).unwrap();
    let end = chrono::NaiveDate::from_ymd_opt(2024, 12, 31).unwrap();
    while day <= end {
        let ms = day
            .and_hms_opt(0, 0, 0)
            .unwrap()
            .and_utc()
            .timestamp_millis();
        use chrono::Datelike;
        let m = day.month();
        calendar_rows.push(vec![
            Value::Date(ms),
            Value::Number(day.year() as f64),
            Value::Text(format!("Q{}", (m - 1) / 3 + 1)),
            Value::Text(month_names[(m - 1) as usize].to_string()),
            Value::Number(m as f64),
        ]);
        day = day.succ_opt().unwrap();
    }

    let sales_columns = vec![
        Column::new("Order Id", DataType::Text).desc("Line item identifier"),
        Column::new("Order Date", DataType::Date).fmt("yyyy-MM-dd"),
        Column::new("Product Key", DataType::Integer),
        Column::new("Territory Key", DataType::Integer),
        Column::new("Order Quantity", DataType::Integer)
            .fmt("#,0")
            .desc("Units per line item"),
        Column::new("Total Sales", DataType::Decimal)
            .fmt("\\$#,0")
            .desc("Net revenue for the line item"),
        Column::new("Total Cost", DataType::Decimal)
            .fmt("\\$#,0")
            .desc("Cost of goods for the line item"),
    ];

    let mut sales_rows: Vec<Vec<Value>> = Vec::new();
    let mut order_no = 1u32;
    for year in [2023, 2024] {
        for month in 1..=12u32 {
            let season = 1.0 + 0.18 * (((month as f64) - 4.0) / 6.0).sin();
            let growth = if year == 2024 { 1.16 } else { 1.0 };
            for (ti, _) in territories.iter().enumerate() {
                for (pi, (_, _, _, price)) in products.iter().enumerate() {
                    let lines = if next() > 0.42 { 2 } else { 1 };
                    for _ in 0..lines {
                        let qty = 1.0 + (next() * 18.0).floor();
                        let discount = 0.86 + next() * 0.16;
                        let revenue = price * qty * discount * season * growth;
                        let cost = revenue * (0.52 + next() * 0.16);
                        let day = 1 + (next() * 27.0) as u32;
                        let date = chrono::NaiveDate::from_ymd_opt(year, month, day).unwrap();
                        let ms = date
                            .and_hms_opt(0, 0, 0)
                            .unwrap()
                            .and_utc()
                            .timestamp_millis();
                        sales_rows.push(vec![
                            Value::Text(format!("SO-{order_no:06}")),
                            Value::Date(ms),
                            Value::Number((pi + 1) as f64),
                            Value::Number((ti + 1) as f64),
                            Value::Number(qty),
                            Value::Number((revenue * 100.0).round() / 100.0),
                            Value::Number((cost * 100.0).round() / 100.0),
                        ]);
                        order_no += 1;
                    }
                }
            }
        }
    }

    let sales = Table::new("Sales", sales_columns, sales_rows);
    let product = Table::new("Product", product_columns, product_rows);
    let territory = Table::new("Territory", territory_columns, territory_rows);
    let mut calendar = Table::new("Calendar", calendar_columns, calendar_rows);
    calendar.date_column = Some("Date".into());

    let measures = vec![
        Measure {
            name: "Sales.Total Sales".into(),
            description: Some("Sum of line-item revenue".into()),
            format: Some("\\$#,0".into()),
            expr: MeasureExpr::Sum {
                field: FieldRef::new("Sales", "Total Sales"),
            },
        },
        Measure {
            name: "Sales.Total Cost".into(),
            description: Some("Sum of line-item cost".into()),
            format: Some("\\$#,0".into()),
            expr: MeasureExpr::Sum {
                field: FieldRef::new("Sales", "Total Cost"),
            },
        },
        Measure {
            name: "Sales.Total Margin".into(),
            description: Some("Revenue minus cost".into()),
            format: Some("\\$#,0".into()),
            expr: MeasureExpr::Difference {
                a: Box::new(MeasureExpr::Sum {
                    field: FieldRef::new("Sales", "Total Sales"),
                }),
                b: Box::new(MeasureExpr::Sum {
                    field: FieldRef::new("Sales", "Total Cost"),
                }),
            },
        },
        Measure {
            name: "Sales.Total Margin %".into(),
            description: Some("Margin as a percentage of revenue".into()),
            format: Some("0.00%".into()),
            expr: MeasureExpr::Ratio {
                num: Box::new(MeasureExpr::Difference {
                    a: Box::new(MeasureExpr::Sum {
                        field: FieldRef::new("Sales", "Total Sales"),
                    }),
                    b: Box::new(MeasureExpr::Sum {
                        field: FieldRef::new("Sales", "Total Cost"),
                    }),
                }),
                den: Box::new(MeasureExpr::Sum {
                    field: FieldRef::new("Sales", "Total Sales"),
                }),
            },
        },
        Measure {
            name: "Sales.Order Quantity".into(),
            description: Some("Units sold".into()),
            format: Some("#,0".into()),
            expr: MeasureExpr::Sum {
                field: FieldRef::new("Sales", "Order Quantity"),
            },
        },
        Measure {
            name: "Sales.Avg Order Value".into(),
            description: Some("Revenue divided by distinct orders".into()),
            format: Some("\\$#,0".into()),
            expr: MeasureExpr::Ratio {
                num: Box::new(MeasureExpr::Sum {
                    field: FieldRef::new("Sales", "Total Sales"),
                }),
                den: Box::new(MeasureExpr::CountDistinct {
                    field: FieldRef::new("Sales", "Order Id"),
                }),
            },
        },
    ];
    let dax = |name: &str, desc: &str, format: &str, expr: &str| Measure {
        name: name.into(),
        description: Some(desc.into()),
        format: Some(format.into()),
        expr: MeasureExpr::Dax {
            expression: expr.into(),
        },
    };
    let mut measures = measures;
    measures.extend([
        dax(
            "Sales.Sales YTD",
            "Year-to-date revenue (DAX time intelligence)",
            "\\$#,0",
            "TOTALYTD([Total Sales], 'Calendar'[Date])",
        ),
        dax(
            "Sales.Sales PY",
            "Revenue for the same period last year",
            "\\$#,0",
            "CALCULATE([Total Sales], SAMEPERIODLASTYEAR('Calendar'[Date]))",
        ),
        dax(
            "Sales.Sales YoY %",
            "Growth versus the same period last year",
            "0.0%",
            "VAR cur = [Total Sales] VAR py = [Sales PY] RETURN DIVIDE(cur - py, py)",
        ),
        dax(
            "Sales.Share of Sales",
            "Share of the grand total, ignoring the current grouping",
            "0.0%",
            "DIVIDE([Total Sales], CALCULATE([Total Sales], ALLSELECTED()))",
        ),
    ]);

    let mut ds = Dataset::new("Contoso Sales", vec![sales, product, territory, calendar]);
    ds.relationships = vec![
        Relationship::new(
            &FieldRef::new("Sales", "Product Key"),
            &FieldRef::new("Product", "Product Key"),
        ),
        Relationship::new(
            &FieldRef::new("Sales", "Territory Key"),
            &FieldRef::new("Territory", "Territory Key"),
        ),
        Relationship::new(
            &FieldRef::new("Sales", "Order Date"),
            &FieldRef::new("Calendar", "Date"),
        ),
    ];
    ds.measures = measures;
    ds
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn demo_dataset_shape() {
        let ds = demo_dataset();
        assert_eq!(ds.tables.len(), 4);
        assert!(ds.table("Sales").unwrap().row_count() > 2000);
        assert_eq!(ds.table("Product").unwrap().row_count(), 12);
        assert_eq!(ds.table("Territory").unwrap().row_count(), 8);
    }

    #[test]
    fn joins_across_relationships() {
        let ds = demo_dataset();
        let joined = ds
            .joined(&[
                FieldRef::new("Territory", "Continent"),
                FieldRef::new("Sales", "Total Sales"),
            ])
            .unwrap();
        assert_eq!(joined.columns.len(), 2);
        assert_eq!(joined.rows.len(), ds.table("Sales").unwrap().rows.len());
        let idx = joined
            .index_of(&FieldRef::new("Territory", "Continent"))
            .unwrap();
        assert!(joined.rows.iter().all(|r| !r[idx].is_null()));
    }

    #[test]
    fn joins_three_tables() {
        let ds = demo_dataset();
        let joined = ds
            .joined(&[
                FieldRef::new("Product", "Product Category"),
                FieldRef::new("Calendar", "Year"),
                FieldRef::new("Sales", "Total Sales"),
            ])
            .unwrap();
        assert_eq!(joined.columns.len(), 3);
        assert_eq!(joined.rows.len(), ds.table("Sales").unwrap().rows.len());
    }

    #[test]
    fn csv_roundtrip() {
        let dir = std::env::temp_dir().join("graphcraft-csv-test");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("sample.csv");
        std::fs::write(
            &path,
            "region,units,revenue\nNorth,4,1200.50\nSouth,2,900\n",
        )
        .unwrap();
        let ds = Dataset::from_csv(&path, "Sample").unwrap();
        assert_eq!(ds.tables[0].columns[1].data_type, DataType::Integer);
        assert_eq!(ds.tables[0].columns[2].data_type, DataType::Decimal);
        assert_eq!(ds.tables[0].rows.len(), 2);
    }
}
