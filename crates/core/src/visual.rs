//! Visual definitions: field wells, format objects and the dashboard model.
//!
//! Field wells (`Category`, `Series`, `Values`, `Tooltip`, `Size`) play the part
//! of Power BI `dataRoles`; `Format` mirrors the persisted `objects` document
//! (`categoryAxis`, `valueAxis`, `labels`, `legend`, `dataColors`).

use crate::dataset::{Dataset, FieldRef};
use crate::query::{
    DataView, DataViewColumn, Filter, InlineMeasure, MeasureRef, OrderBy, Query, SortDir, execute,
};
use crate::value::{DataType, Value, format_value};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VisualKind {
    Column,
    Bar,
    Line,
    Area,
    Scatter,
    Pie,
    Donut,
    Table,
    Kpi,
    Card,
    Text,
    Slicer,
    Matrix,
    Waterfall,
    Funnel,
    Gauge,
    Treemap,
    Combo,
    MultiRowCard,
}

impl VisualKind {
    pub const ALL: [VisualKind; 19] = [
        VisualKind::Column,
        VisualKind::Bar,
        VisualKind::Line,
        VisualKind::Area,
        VisualKind::Combo,
        VisualKind::Scatter,
        VisualKind::Pie,
        VisualKind::Donut,
        VisualKind::Treemap,
        VisualKind::Waterfall,
        VisualKind::Funnel,
        VisualKind::Gauge,
        VisualKind::Kpi,
        VisualKind::Card,
        VisualKind::MultiRowCard,
        VisualKind::Table,
        VisualKind::Matrix,
        VisualKind::Slicer,
        VisualKind::Text,
    ];

    pub fn label(self) -> &'static str {
        match self {
            VisualKind::Slicer => "Slicer",
            VisualKind::Matrix => "Matrix",
            VisualKind::Waterfall => "Waterfall chart",
            VisualKind::Funnel => "Funnel",
            VisualKind::Gauge => "Gauge",
            VisualKind::Treemap => "Treemap",
            VisualKind::Combo => "Line and column chart",
            VisualKind::MultiRowCard => "Multi-row card",
            VisualKind::Column => "Column chart",
            VisualKind::Bar => "Bar chart",
            VisualKind::Line => "Line chart",
            VisualKind::Area => "Area chart",
            VisualKind::Scatter => "Scatter chart",
            VisualKind::Pie => "Pie chart",
            VisualKind::Donut => "Donut chart",
            VisualKind::Table => "Table",
            VisualKind::Kpi => "KPI",
            VisualKind::Card => "Card",
            VisualKind::Text => "Text box",
        }
    }

    /// Short label for galleries.
    pub fn short(self) -> &'static str {
        match self {
            VisualKind::Column => "Column",
            VisualKind::Bar => "Bar",
            VisualKind::Line => "Line",
            VisualKind::Area => "Area",
            VisualKind::Scatter => "Scatter",
            VisualKind::Pie => "Pie",
            VisualKind::Donut => "Donut",
            VisualKind::Table => "Table",
            VisualKind::Kpi => "KPI",
            VisualKind::Card => "Card",
            VisualKind::Text => "Text",
            VisualKind::Slicer => "Slicer",
            VisualKind::Matrix => "Matrix",
            VisualKind::Waterfall => "Waterfall",
            VisualKind::Funnel => "Funnel",
            VisualKind::Gauge => "Gauge",
            VisualKind::Treemap => "Treemap",
            VisualKind::Combo => "Combo",
            VisualKind::MultiRowCard => "Multi-row",
        }
    }

    pub fn slug(self) -> &'static str {
        match self {
            VisualKind::Slicer => "slicer",
            VisualKind::Matrix => "matrix",
            VisualKind::Waterfall => "waterfall",
            VisualKind::Funnel => "funnel",
            VisualKind::Gauge => "gauge",
            VisualKind::Treemap => "treemap",
            VisualKind::Combo => "combo",
            VisualKind::MultiRowCard => "multi_row_card",
            VisualKind::Column => "column",
            VisualKind::Bar => "bar",
            VisualKind::Line => "line",
            VisualKind::Area => "area",
            VisualKind::Scatter => "scatter",
            VisualKind::Pie => "pie",
            VisualKind::Donut => "donut",
            VisualKind::Table => "table",
            VisualKind::Kpi => "kpi",
            VisualKind::Card => "card",
            VisualKind::Text => "text",
        }
    }

    pub fn parse(s: &str) -> Option<VisualKind> {
        let s = s.trim().to_lowercase().replace(['-', ' '], "_");
        Some(match s.as_str() {
            "column" | "column_chart" | "clustered_column" | "clustered_column_chart" | "barv" => {
                VisualKind::Column
            }
            "bar" | "bar_chart" | "clustered_bar" | "clustered_bar_chart" => VisualKind::Bar,
            "line" | "line_chart" => VisualKind::Line,
            "area" | "area_chart" => VisualKind::Area,
            "scatter" | "scatter_chart" | "scatter_plot" => VisualKind::Scatter,
            "pie" | "pie_chart" => VisualKind::Pie,
            "donut" | "donut_chart" | "doughnut" => VisualKind::Donut,
            "table" | "tableex" => VisualKind::Table,
            "kpi" => VisualKind::Kpi,
            "card" | "single_value" | "number" => VisualKind::Card,
            "text" | "textbox" | "text_box" | "title" => VisualKind::Text,
            "slicer" | "filter" | "list_slicer" => VisualKind::Slicer,
            "matrix" | "pivot" | "pivot_table" | "pivottable" => VisualKind::Matrix,
            "waterfall" | "waterfall_chart" | "bridge" => VisualKind::Waterfall,
            "funnel" | "funnel_chart" => VisualKind::Funnel,
            "gauge" | "dial" => VisualKind::Gauge,
            "treemap" | "tree_map" => VisualKind::Treemap,
            "combo" | "line_and_column" | "line_and_clustered_column" | "linecolumn"
            | "line_column" | "combo_chart" => VisualKind::Combo,
            "multi_row_card" | "multirowcard" | "multi_card" | "multicard" => VisualKind::MultiRowCard,
            _ => return None,
        })
    }

    pub fn supports_series(self) -> bool {
        matches!(
            self,
            VisualKind::Column
                | VisualKind::Bar
                | VisualKind::Line
                | VisualKind::Area
                | VisualKind::Scatter
                | VisualKind::Matrix
        )
    }

    /// Visuals that need a category field to make sense.
    pub fn needs_category(self) -> bool {
        self.is_cartesian()
            || matches!(
                self,
                VisualKind::Pie
                    | VisualKind::Donut
                    | VisualKind::Slicer
                    | VisualKind::Waterfall
                    | VisualKind::Funnel
                    | VisualKind::Treemap
                    | VisualKind::Combo
            )
    }

    /// Visuals that can work without any measure.
    pub fn values_optional(self) -> bool {
        matches!(self, VisualKind::Slicer | VisualKind::Table | VisualKind::Text)
    }

    pub fn is_cartesian(self) -> bool {
        matches!(
            self,
            VisualKind::Column
                | VisualKind::Bar
                | VisualKind::Line
                | VisualKind::Area
                | VisualKind::Scatter
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    Category,
    Series,
    Values,
    Tooltip,
    Size,
}

impl Role {
    pub fn parse(s: &str) -> Option<Role> {
        Some(match s.trim().to_lowercase().as_str() {
            "category" | "axis" | "categories" | "x" => Role::Category,
            "series" | "legend" | "color" => Role::Series,
            "values" | "value" | "y" | "measure" | "measures" => Role::Values,
            "tooltip" | "tooltips" => Role::Tooltip,
            "size" | "bubble" => Role::Size,
            _ => return None,
        })
    }
    pub fn label(self) -> &'static str {
        match self {
            Role::Category => "Category",
            Role::Series => "Series",
            Role::Values => "Values",
            Role::Tooltip => "Tooltip",
            Role::Size => "Size",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Bound {
    Field { field: FieldRef },
    Measure { measure: MeasureRef },
}

impl Bound {
    pub fn query_ref(&self) -> String {
        match self {
            Bound::Field { field } => field.query_ref(),
            Bound::Measure { measure } => measure.query_ref(),
        }
    }
    pub fn display(&self) -> String {
        match self {
            Bound::Field { field } => field.column.clone(),
            Bound::Measure { measure } => measure.display(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Binding {
    pub role: Role,
    pub bound: Bound,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LegendPosition {
    None,
    Top,
    Bottom,
    Left,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LabelPosition {
    OutsideEnd,
    InsideEnd,
    Center,
    None,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SortMode {
    ValueDesc,
    ValueAsc,
    CategoryAsc,
    CategoryDesc,
    Natural,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Format {
    #[serde(default = "yes")]
    pub show_title: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default = "default_title_size")]
    pub title_size: f32,
    #[serde(default = "yes")]
    pub show_category_axis: bool,
    #[serde(default = "yes")]
    pub show_value_axis: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category_axis_title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value_axis_title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value_min: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value_max: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category_min: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category_max: Option<f64>,
    #[serde(default = "yes")]
    pub gridlines: bool,
    #[serde(default)]
    pub data_labels: bool,
    #[serde(default = "default_precision")]
    pub label_precision: usize,
    #[serde(default = "default_label_position")]
    pub label_position: LabelPosition,
    #[serde(default = "default_legend")]
    pub legend: LegendPosition,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub palette: Option<String>,
    #[serde(default)]
    pub colors: Vec<String>,
    #[serde(default = "default_sort")]
    pub sort: SortMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top_n: Option<usize>,
    #[serde(default)]
    pub others: bool,
    /// Power BI's "Sort by column": order the category by another field
    /// (e.g. month name by month index).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sort_by_field: Option<FieldRef>,
    #[serde(default)]
    pub stacked: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value_format: Option<String>,
    #[serde(default)]
    pub smooth: bool,
    #[serde(default)]
    pub show_points: bool,
    #[serde(default = "yes")]
    pub show_background: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background: Option<String>,
    #[serde(default = "yes")]
    pub rounded: bool,
    /// Slicer state: the selected category values (empty = everything).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub slicer_values: Vec<String>,
    /// Conditional formatting for table / matrix value cells.
    #[serde(default)]
    pub data_bars: bool,
    #[serde(default)]
    pub color_scale: bool,
    /// Table / matrix total row and column.
    #[serde(default = "yes")]
    pub show_totals: bool,
    /// Treat several category fields as a drillable hierarchy.
    #[serde(default)]
    pub hierarchy: bool,
    /// Values drilled into, one per hierarchy level above the current one.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub drill_path: Vec<String>,
}

fn yes() -> bool {
    true
}
fn default_title_size() -> f32 {
    13.0
}
fn default_precision() -> usize {
    0
}
fn default_label_position() -> LabelPosition {
    LabelPosition::OutsideEnd
}
fn default_legend() -> LegendPosition {
    LegendPosition::Top
}
fn default_sort() -> SortMode {
    SortMode::ValueDesc
}

impl Default for Format {
    fn default() -> Self {
        Self {
            show_title: true,
            title: None,
            title_size: 13.0,
            show_category_axis: true,
            show_value_axis: true,
            category_axis_title: None,
            value_axis_title: None,
            value_min: None,
            value_max: None,
            category_min: None,
            category_max: None,
            gridlines: true,
            data_labels: false,
            label_precision: 0,
            label_position: LabelPosition::OutsideEnd,
            legend: LegendPosition::Top,
            palette: None,
            colors: vec![],
            sort: SortMode::ValueDesc,
            top_n: None,
            others: false,
            sort_by_field: None,
            stacked: false,
            value_format: None,
            smooth: false,
            show_points: true,
            show_background: true,
            background: None,
            rounded: true,
            slicer_values: vec![],
            data_bars: false,
            color_scale: false,
            show_totals: true,
            hierarchy: false,
            drill_path: vec![],
        }
    }
}

/// Apply a Power BI shaped `objects` document. Unknown keys are rejected so an
/// agent gets a useful error instead of a silent no-op.
pub fn apply_objects(fmt: &mut Format, objects: &serde_json::Value) -> Result<Vec<String>, String> {
    let mut changed = Vec::new();
    let Some(obj) = objects.as_object() else {
        return Err("objects must be a JSON object".into());
    };
    for (key, value) in obj {
        match key.as_str() {
            "title" => {
                if let Some(v) = value.get("text").and_then(|v| v.as_str()) {
                    fmt.title = Some(v.to_string());
                    changed.push("title.text".into());
                }
                if let Some(v) = value.get("show").and_then(|v| v.as_bool()) {
                    fmt.show_title = v;
                    changed.push("title.show".into());
                }
                if let Some(v) = value.get("fontSize").and_then(|v| v.as_f64()) {
                    fmt.title_size = v as f32;
                    changed.push("title.fontSize".into());
                }
            }
            "categoryAxis" => {
                if let Some(v) = value.get("show").and_then(|v| v.as_bool()) {
                    fmt.show_category_axis = v;
                    changed.push("categoryAxis.show".into());
                }
                if let Some(v) = value.get("title").and_then(|v| v.as_str()) {
                    fmt.category_axis_title = Some(v.to_string());
                    changed.push("categoryAxis.title".into());
                }
                if let Some(v) = value.get("min").and_then(|v| v.as_f64()) {
                    fmt.category_min = Some(v);
                    changed.push("categoryAxis.min".into());
                }
                if let Some(v) = value.get("max").and_then(|v| v.as_f64()) {
                    fmt.category_max = Some(v);
                    changed.push("categoryAxis.max".into());
                }
            }
            "valueAxis" => {
                if let Some(v) = value.get("show").and_then(|v| v.as_bool()) {
                    fmt.show_value_axis = v;
                    changed.push("valueAxis.show".into());
                }
                if let Some(v) = value.get("title").and_then(|v| v.as_str()) {
                    fmt.value_axis_title = Some(v.to_string());
                    changed.push("valueAxis.title".into());
                }
                if let Some(v) = value.get("min").and_then(|v| v.as_f64()) {
                    fmt.value_min = Some(v);
                    changed.push("valueAxis.min".into());
                }
                if let Some(v) = value.get("max").and_then(|v| v.as_f64()) {
                    fmt.value_max = Some(v);
                    changed.push("valueAxis.max".into());
                }
                if let Some(v) = value.get("gridlines").and_then(|v| v.as_bool()) {
                    fmt.gridlines = v;
                    changed.push("valueAxis.gridlines".into());
                }
            }
            "labels" => {
                if let Some(v) = value.get("show").and_then(|v| v.as_bool()) {
                    fmt.data_labels = v;
                    changed.push("labels.show".into());
                }
                if let Some(v) = value.get("precision").and_then(|v| v.as_u64()) {
                    fmt.label_precision = v as usize;
                    changed.push("labels.precision".into());
                }
                if let Some(v) = value.get("position").and_then(|v| v.as_str()) {
                    fmt.label_position = match v {
                        "outside_end" | "outsideEnd" => LabelPosition::OutsideEnd,
                        "inside_end" | "insideEnd" => LabelPosition::InsideEnd,
                        "center" => LabelPosition::Center,
                        "none" => LabelPosition::None,
                        other => return Err(format!("unknown label position {other:?}")),
                    };
                    changed.push("labels.position".into());
                }
            }
            "legend" => {
                if let Some(v) = value.get("show").and_then(|v| v.as_bool()) {
                    if !v {
                        fmt.legend = LegendPosition::None;
                    } else if fmt.legend == LegendPosition::None {
                        fmt.legend = LegendPosition::Right;
                    }
                    changed.push("legend.show".into());
                }
                if let Some(v) = value.get("position").and_then(|v| v.as_str()) {
                    fmt.legend = match v {
                        "none" => LegendPosition::None,
                        "top" => LegendPosition::Top,
                        "bottom" => LegendPosition::Bottom,
                        "left" => LegendPosition::Left,
                        "right" => LegendPosition::Right,
                        other => return Err(format!("unknown legend position {other:?}")),
                    };
                    changed.push("legend.position".into());
                }
            }
            "dataColors" => {
                if let Some(p) = value.get("palette").and_then(|v| v.as_str()) {
                    fmt.palette = Some(p.to_string());
                    changed.push("dataColors.palette".into());
                }
                if let Some(arr) = value.get("colors").and_then(|v| v.as_array()) {
                    fmt.colors = arr
                        .iter()
                        .filter_map(|v| v.as_str().map(|s| s.to_string()))
                        .collect();
                    changed.push("dataColors.colors".into());
                }
            }
            "sort" => {
                if let Some(v) = value.as_str() {
                    fmt.sort = parse_sort(v)?;
                    changed.push("sort".into());
                }
                if let Some(v) = value.get("mode").and_then(|v| v.as_str()) {
                    fmt.sort = parse_sort(v)?;
                    changed.push("sort.mode".into());
                }
                if let Some(v) = value.get("topN").and_then(|v| v.as_u64()) {
                    fmt.top_n = if v == 0 { None } else { Some(v as usize) };
                    changed.push("sort.topN".into());
                }
                if let Some(v) = value.get("others").and_then(|v| v.as_bool()) {
                    fmt.others = v;
                    changed.push("sort.others".into());
                }
                if let Some(v) = value.get("byField").and_then(|v| v.as_str()) {
                    fmt.sort_by_field =
                        Some(FieldRef::parse(v).ok_or_else(|| {
                            format!("sort.byField must be Table.Column, got {v:?}")
                        })?);
                    changed.push("sort.byField".into());
                }
            }
            "stacking" => {
                if let Some(v) = value.get("enabled").and_then(|v| v.as_bool()) {
                    fmt.stacked = v;
                    changed.push("stacking.enabled".into());
                }
            }
            "numberFormat" => {
                if let Some(v) = value.get("format").and_then(|v| v.as_str()) {
                    fmt.value_format = Some(v.to_string());
                    changed.push("numberFormat.format".into());
                }
            }
            "line" => {
                if let Some(v) = value.get("smooth").and_then(|v| v.as_bool()) {
                    fmt.smooth = v;
                    changed.push("line.smooth".into());
                }
                if let Some(v) = value.get("showPoints").and_then(|v| v.as_bool()) {
                    fmt.show_points = v;
                    changed.push("line.showPoints".into());
                }
            }
            "plotArea" => {
                if let Some(v) = value.get("background").and_then(|v| v.as_str()) {
                    fmt.background = Some(v.to_string());
                    changed.push("plotArea.background".into());
                }
                if let Some(v) = value.get("rounded").and_then(|v| v.as_bool()) {
                    fmt.rounded = v;
                    changed.push("plotArea.rounded".into());
                }
                if let Some(v) = value.get("showBackground").and_then(|v| v.as_bool()) {
                    fmt.show_background = v;
                    changed.push("plotArea.showBackground".into());
                }
            }
            "conditionalFormatting" => {
                if let Some(v) = value.get("dataBars").and_then(|v| v.as_bool()) {
                    fmt.data_bars = v;
                    changed.push("conditionalFormatting.dataBars".into());
                }
                if let Some(v) = value.get("colorScale").and_then(|v| v.as_bool()) {
                    fmt.color_scale = v;
                    changed.push("conditionalFormatting.colorScale".into());
                }
            }
            "totals" => {
                if let Some(v) = value.get("show").and_then(|v| v.as_bool()) {
                    fmt.show_totals = v;
                    changed.push("totals.show".into());
                }
            }
            "hierarchy" => {
                if let Some(v) = value.get("enabled").and_then(|v| v.as_bool()) {
                    fmt.hierarchy = v;
                    if !v {
                        fmt.drill_path.clear();
                    }
                    changed.push("hierarchy.enabled".into());
                }
            }
            "slicer" => {
                if let Some(arr) = value.get("values").and_then(|v| v.as_array()) {
                    fmt.slicer_values = arr
                        .iter()
                        .map(|v| v.as_str().map(|s| s.to_string()).unwrap_or_else(|| v.to_string()))
                        .collect();
                    changed.push("slicer.values".into());
                }
            }
            other => return Err(format!("unknown format object {other:?}")),
        }
    }
    Ok(changed)
}

fn parse_sort(s: &str) -> Result<SortMode, String> {
    Ok(match s.to_lowercase().as_str() {
        "value_desc" | "value desc" | "desc" | "descending" => SortMode::ValueDesc,
        "value_asc" | "value asc" | "asc" | "ascending" => SortMode::ValueAsc,
        "category_asc" | "category asc" | "name" => SortMode::CategoryAsc,
        "category_desc" | "category desc" => SortMode::CategoryDesc,
        "natural" | "none" => SortMode::Natural,
        other => return Err(format!("unknown sort mode {other:?}")),
    })
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Visual {
    pub id: String,
    pub kind: VisualKind,
    pub title: String,
    #[serde(default)]
    pub bindings: Vec<Binding>,
    #[serde(default)]
    pub format: Format,
    /// Dashboard space, in canvas units.
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// Visual level filters (Power BI's "Filters on this visual").
    #[serde(default)]
    pub filters: Vec<Filter>,
}

impl Visual {
    pub fn bindings_of(&self, role: Role) -> impl Iterator<Item = &Binding> {
        self.bindings.iter().filter(move |b| b.role == role)
    }

    pub fn category_fields(&self) -> Vec<FieldRef> {
        self.bindings_of(Role::Category)
            .filter_map(|b| match &b.bound {
                Bound::Field { field } => Some(field.clone()),
                _ => None,
            })
            .collect()
    }

    /// Current hierarchy level when drilling is enabled.
    pub fn drill_level(&self) -> Option<usize> {
        let n = self.category_fields().len();
        (self.format.hierarchy && n > 1).then(|| self.format.drill_path.len().min(n - 1))
    }

    /// The page filter a slicer contributes to the other visuals.
    pub fn slicer_filter(&self) -> Option<Filter> {
        if self.kind != VisualKind::Slicer || self.format.slicer_values.is_empty() {
            return None;
        }
        let field = self.category_fields().into_iter().next()?;
        Some(Filter::In {
            field,
            values: self
                .format
                .slicer_values
                .iter()
                .map(|s| match s.parse::<f64>() {
                    Ok(n) => Value::Number(n),
                    Err(_) => Value::Text(s.clone()),
                })
                .collect(),
        })
    }

    pub fn query(&self) -> Query {
        let mut group_by = Vec::new();
        let mut drill_filters = Vec::new();
        let cats = self.category_fields();
        if let Some(level) = self.drill_level() {
            // Drill down: group by one level, filtered to the drilled path.
            for (i, v) in self.format.drill_path.iter().take(level).enumerate() {
                drill_filters.push(Filter::Eq {
                    field: cats[i].clone(),
                    value: match v.parse::<f64>() {
                        Ok(n) => Value::Number(n),
                        Err(_) => Value::Text(v.clone()),
                    },
                });
            }
            group_by.push(cats[level].clone());
        } else {
            group_by.extend(cats);
        }
        if self.kind.supports_series() {
            for b in self.bindings_of(Role::Series) {
                if let Bound::Field { field } = &b.bound {
                    group_by.push(field.clone());
                }
            }
        }
        let mut values: Vec<MeasureRef> = Vec::new();
        for b in self.bindings_of(Role::Values) {
            if let Bound::Measure { measure } = &b.bound {
                values.push(measure.clone());
            }
        }
        for b in self.bindings_of(Role::Tooltip) {
            if let Bound::Measure { measure } = &b.bound {
                values.push(measure.clone());
            }
        }
        if self.kind == VisualKind::Scatter {
            for b in self.bindings_of(Role::Size) {
                if let Bound::Measure { measure } = &b.bound {
                    if !values.iter().any(|v| v.query_ref() == measure.query_ref()) {
                        values.push(measure.clone());
                    }
                }
            }
        }

        let order_by = if let Some(field) = &self.format.sort_by_field {
            Some(OrderBy::CategoryValue {
                field: field.clone(),
                dir: if self.format.sort == SortMode::CategoryDesc {
                    SortDir::Desc
                } else {
                    SortDir::Asc
                },
            })
        } else {
            match self.format.sort {
                SortMode::ValueDesc | SortMode::ValueAsc => Some(OrderBy::Measure {
                    index: 0,
                    dir: if self.format.sort == SortMode::ValueDesc {
                        SortDir::Desc
                    } else {
                        SortDir::Asc
                    },
                }),
                SortMode::CategoryAsc | SortMode::CategoryDesc => Some(OrderBy::Category {
                    index: 0,
                    dir: if self.format.sort == SortMode::CategoryAsc {
                        SortDir::Asc
                    } else {
                        SortDir::Desc
                    },
                }),
                SortMode::Natural => None,
            }
        };
        // Without a measure there is nothing to sort by value.
        let order_by = match order_by {
            Some(OrderBy::Measure { dir, .. }) if values.is_empty() => {
                Some(OrderBy::Category { index: 0, dir: if dir == SortDir::Desc && self.kind != VisualKind::Slicer { SortDir::Desc } else { SortDir::Asc } })
            }
            other => other,
        };
        let mut filters = self.filters.clone();
        filters.extend(drill_filters);
        Query {
            group_by,
            values,
            filters,
            order_by,
            top_n: self.format.top_n,
            others: self.format.others,
        }
    }

    pub fn data_view(
        &self,
        ds: &Dataset,
        selection: Option<&crate::dashboard::Selection>,
    ) -> Result<DataView, String> {
        let mut q = self.query();
        let mut highlight: Option<Vec<Filter>> = None;
        if let Some(sel) = selection {
            if sel.source_visual != self.id {
                if let Some(field) = sel.field(&ds) {
                    // Cross-highlight only when this visual's query touches the
                    // selected table or a table related to it (Power BI filters
                    // propagate through the model relationships).
                    let touches = self.bindings.iter().any(|b| match &b.bound {
                        Bound::Field { field: f } => tables_connected(ds, &f.table, &field.table),
                        Bound::Measure { measure } => {
                            let mut deps = Vec::new();
                            measure.dependencies(ds, &mut deps);
                            deps.iter()
                                .any(|f| tables_connected(ds, &f.table, &field.table))
                        }
                    });
                    if touches {
                        highlight = Some(vec![Filter::In {
                            field: field.clone(),
                            values: sel.values.iter().cloned().map(Value::Text).collect(),
                        }]);
                    }
                }
            }
        }
        let mut dv = execute(ds, &q, highlight.as_deref())?;

        // Assign Power BI style roles to the returned columns.
        let n_series = if self.kind.supports_series() {
            self.bindings_of(Role::Series).count()
        } else {
            0
        };
        let n_cats = q.group_by.len().saturating_sub(n_series);
        for (i, col) in dv.columns.iter_mut().enumerate() {
            if i < q.group_by.len() {
                col.roles = vec![if i < n_cats {
                    "Category".into()
                } else {
                    "Series".into()
                }];
            } else {
                col.roles = vec!["Values".into()];
            }
        }

        // Pivot the series dimension into one value column per series.
        let series_fields: Vec<FieldRef> = self
            .bindings_of(Role::Series)
            .filter_map(|b| match &b.bound {
                Bound::Field { field } => Some(field.clone()),
                _ => None,
            })
            .collect();
        let category_count = q.group_by.len() - if self.kind.supports_series() { series_fields.len() } else { 0 };
        let pivoted = self.kind.supports_series() && !series_fields.is_empty() && !dv.categories.is_empty();
        if pivoted {
            dv = pivot_series(dv, category_count);
        }

        // Totals at their own grain (Power BI evaluates the measure again for
        // the total row instead of summing the cells).
        if matches!(self.kind, VisualKind::Table | VisualKind::Matrix)
            && self.format.show_totals
            && !q.values.is_empty()
            && !dv.categories.is_empty()
        {
            let mut totals = crate::query::Totals::default();
            let grand_q = Query {
                group_by: if pivoted { series_fields.clone() } else { vec![] },
                order_by: None,
                top_n: None,
                others: false,
                ..q.clone()
            };
            if let Ok(g) = execute(ds, &grand_q, None) {
                totals.grand = if pivoted {
                    // One total per pivoted series column, matched by name.
                    dv.series
                        .iter()
                        .map(|s| {
                            g.categories
                                .iter()
                                .position(|c| c.first().map(|v| v.as_text()) == Some(s.name.clone()))
                                .and_then(|i| g.series.first().and_then(|x| x.values.get(i).cloned()))
                                .unwrap_or(Value::Null)
                        })
                        .collect()
                } else {
                    g.series.iter().map(|s| s.values.first().cloned().unwrap_or(Value::Null)).collect()
                };
            }
            if pivoted {
                let row_q = Query {
                    group_by: q.group_by[..category_count].to_vec(),
                    order_by: None,
                    top_n: None,
                    others: false,
                    ..q.clone()
                };
                if let Ok(r) = execute(ds, &row_q, None) {
                    let mut by_key: HashMap<Vec<crate::value::ValueKey>, Value> = HashMap::new();
                    for (i, c) in r.categories.iter().enumerate() {
                        let k = c.iter().cloned().map(crate::value::ValueKey).collect();
                        by_key.insert(k, r.series.first().and_then(|s| s.values.get(i).cloned()).unwrap_or(Value::Null));
                    }
                    totals.rows = dv
                        .categories
                        .iter()
                        .map(|c| {
                            let k: Vec<_> = c.iter().cloned().map(crate::value::ValueKey).collect();
                            by_key.get(&k).cloned().unwrap_or(Value::Null)
                        })
                        .collect();
                }
                let corner_q = Query { group_by: vec![], order_by: None, top_n: None, others: false, ..q.clone() };
                totals.corner = execute(ds, &corner_q, None)
                    .ok()
                    .and_then(|c| c.series.first().and_then(|s| s.values.first().cloned()));
            }
            dv.totals = Some(totals);
        }
        let _ = &mut q;
        Ok(dv)
    }

    /// Compact description an agent can reason about.
    pub fn describe(&self) -> String {
        let wells = self
            .bindings
            .iter()
            .map(|b| format!("{}={}", b.role.label(), b.bound.display()))
            .collect::<Vec<_>>()
            .join(", ");
        format!("{} · {} ({})", self.title, self.kind.label(), wells)
    }
}

/// Pivot `[category, series]` groups into `category -> series columns`.
fn pivot_series(dv: DataView, category_count: usize) -> DataView {
    if category_count == 0 || dv.series.is_empty() {
        return dv;
    }
    let mut cats: Vec<Vec<Value>> = Vec::new();
    let mut cat_index: HashMap<String, usize> = HashMap::new();
    let mut series_names: Vec<String> = Vec::new();
    let mut series_index: HashMap<String, usize> = HashMap::new();
    let value_col = &dv.series[0];
    let mut cells: Vec<Vec<Option<f64>>> = Vec::new();
    let mut highlights: Vec<Vec<Option<f64>>> = Vec::new();
    let has_highlights = !value_col.highlights.is_empty();

    for (row, cat) in dv.categories.iter().enumerate() {
        let key_values = cat[..category_count].to_vec();
        let key = key_values
            .iter()
            .map(|v| v.key())
            .collect::<Vec<_>>()
            .join("\u{1f}");
        let ci = match cat_index.get(&key) {
            Some(&i) => i,
            None => {
                cat_index.insert(key, cats.len());
                cats.push(key_values);
                cells.push(Vec::new());
                highlights.push(Vec::new());
                cats.len() - 1
            }
        };
        let sname = cat
            .get(category_count)
            .map(|v| v.as_text())
            .unwrap_or_else(|| "(blank)".into());
        let si = match series_index.get(&sname) {
            Some(&i) => i,
            None => {
                series_index.insert(sname.clone(), series_names.len());
                series_names.push(sname);
                series_names.len() - 1
            }
        };
        let v = value_col.values.get(row).and_then(|v| v.as_f64());
        let h = if has_highlights {
            value_col.highlights.get(row).copied().flatten()
        } else {
            None
        };
        for (store, val) in [(&mut cells, v), (&mut highlights, h)] {
            let row_vec = &mut store[ci];
            if row_vec.len() <= si {
                row_vec.resize(si + 1, None);
            }
            row_vec[si] = val;
        }
    }

    let mut out = dv.clone();
    out.categories = cats;
    out.series = series_names
        .iter()
        .enumerate()
        .map(|(si, name)| crate::query::Series {
            name: name.clone(),
            query_ref: format!("{}[{}]", value_col.query_ref, name),
            values: cells
                .iter()
                .map(|r| {
                    r.get(si)
                        .copied()
                        .flatten()
                        .map(Value::Number)
                        .unwrap_or(Value::Null)
                })
                .collect(),
            highlights: if has_highlights {
                highlights
                    .iter()
                    .map(|r| r.get(si).copied().flatten())
                    .collect()
            } else {
                vec![]
            },
        })
        .collect();
    // Trim columns to the category columns + one metadata column per series.
    let mut columns: Vec<DataViewColumn> =
        dv.columns.iter().take(category_count).cloned().collect();
    for (si, name) in series_names.iter().enumerate() {
        columns.push(DataViewColumn {
            display: name.clone(),
            query_ref: format!("{}[{}]", value_col.query_ref, name),
            roles: vec!["Values".into()],
            dtype: Some(DataType::Decimal),
            // The measure's format, not the pivoted series field's.
            format: dv
                .columns
                .iter()
                .find(|c| c.is_measure)
                .and_then(|c| c.format.clone()),
            is_measure: true,
            group: None,
        });
        let _ = si;
    }
    out.columns = columns;
    out
}

/// Shorthand used by the MCP surface and the local planner.
pub fn parse_bound(spec: &str, role: Role, ds: &Dataset) -> Result<Bound, String> {
    let spec = spec.trim();
    if spec.is_empty() {
        return Err("empty field".into());
    }
    // Aggregation shorthand: Sum(Sales.Order Quantity)
    if let Some(open) = spec.find('(') {
        if spec.ends_with(')') {
            let func = spec[..open].trim().to_lowercase();
            let inner = &spec[open + 1..spec.len() - 1];
            let agg = match func.as_str() {
                "sum" => Some(crate::query::Agg::Sum),
                "avg" | "average" => Some(crate::query::Agg::Avg),
                "min" => Some(crate::query::Agg::Min),
                "max" => Some(crate::query::Agg::Max),
                "count" => Some(crate::query::Agg::Count),
                "countdistinct" | "distinctcount" | "distinct" => {
                    Some(crate::query::Agg::CountDistinct)
                }
                "median" => Some(crate::query::Agg::Median),
                _ => None,
            };
            if let Some(agg) = agg {
                let field = resolve_field(inner, ds)?;
                return Ok(Bound::Measure {
                    measure: MeasureRef::Inline(InlineMeasure {
                        field,
                        agg,
                        format: None,
                    }),
                });
            }
        }
    }
    if role == Role::Values || role == Role::Tooltip || role == Role::Size {
        if let Some(m) = ds.measure(spec) {
            return Ok(Bound::Measure {
                measure: MeasureRef::Named(m.name.clone()),
            });
        }
        // A numeric column used as a value gets an implicit Sum, exactly like
        // dropping a column into the Values well in Power BI.
        if let Ok(field) = resolve_field(spec, ds) {
            if let Some(col) = ds.column(&field) {
                if col.data_type.is_numeric() {
                    return Ok(Bound::Measure {
                        measure: MeasureRef::Inline(InlineMeasure {
                            field,
                            agg: crate::query::Agg::Sum,
                            format: col.format.clone(),
                        }),
                    });
                }
            }
            return Ok(Bound::Field { field });
        }
    }
    let field = resolve_field(spec, ds)?;
    Ok(Bound::Field { field })
}

/// True when two tables are connected through any chain of relationships, the
/// way a Power BI filter propagates across the model.
pub fn tables_connected(ds: &Dataset, a: &str, b: &str) -> bool {
    if a.eq_ignore_ascii_case(b) {
        return true;
    }
    let mut seen = vec![a.to_lowercase()];
    let mut queue = vec![a.to_string()];
    while let Some(t) = queue.pop() {
        for r in &ds.relationships {
            let next = if r.from_table.eq_ignore_ascii_case(&t) {
                &r.to_table
            } else if r.to_table.eq_ignore_ascii_case(&t) {
                &r.from_table
            } else {
                continue;
            };
            if next.eq_ignore_ascii_case(b) {
                return true;
            }
            let key = next.to_lowercase();
            if !seen.contains(&key) {
                seen.push(key);
                queue.push(next.clone());
            }
        }
    }
    false
}

pub fn resolve_field(spec: &str, ds: &Dataset) -> Result<FieldRef, String> {
    let spec = spec.trim();
    if let Some(f) = FieldRef::parse(spec) {
        if ds.column(&f).is_some() {
            return Ok(f);
        }
    }
    // Unique column name, case insensitive.
    let mut hits: Vec<FieldRef> = Vec::new();
    for (t, c) in ds.fields() {
        if c.name.eq_ignore_ascii_case(spec) {
            hits.push(FieldRef::new(&t.name, &c.name));
        }
    }
    match hits.len() {
        1 => Ok(hits.remove(0)),
        0 => Err(format!(
            "unknown field {spec:?}; call describe_dataset to list fields"
        )),
        _ => Err(format!(
            "ambiguous field {spec:?}; use Table.Column (matches: {})",
            hits.iter()
                .map(|h| h.query_ref())
                .collect::<Vec<_>>()
                .join(", ")
        )),
    }
}

pub fn format_measure_value(
    v: &Value,
    dv: &DataView,
    series_idx: usize,
    precision: usize,
) -> String {
    let fmt = dv
        .columns
        .iter()
        .rev()
        .find(|c| c.is_measure)
        .and_then(|c| c.format.clone());
    let _ = series_idx;
    let s = format_value(v, fmt.as_deref(), v.type_of());
    if precision > 0 {
        if let Value::Number(n) = v {
            return format!("{n:.*}", precision);
        }
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dataset::demo_dataset;

    fn visual(kind: VisualKind) -> Visual {
        Visual {
            id: "v1".into(),
            kind,
            title: "Test".into(),
            bindings: vec![
                Binding {
                    role: Role::Category,
                    bound: Bound::Field {
                        field: FieldRef::new("Territory", "Continent"),
                    },
                },
                Binding {
                    role: Role::Values,
                    bound: Bound::Measure {
                        measure: MeasureRef::Named("Sales.Total Sales".into()),
                    },
                },
            ],
            format: Format::default(),
            x: 0.0,
            y: 0.0,
            w: 400.0,
            h: 280.0,
            note: None,
            filters: vec![],
        }
    }

    #[test]
    fn shorthand_binding_forms() {
        let ds = demo_dataset();
        let b = parse_bound("Sum(Sales.Order Quantity)", Role::Values, &ds).unwrap();
        assert!(matches!(b, Bound::Measure { .. }));
        let b = parse_bound("continent", Role::Category, &ds).unwrap();
        assert_eq!(b.query_ref(), "Territory.Continent");
        let b = parse_bound("Sales.Total Margin %", Role::Values, &ds).unwrap();
        assert_eq!(b.query_ref(), "Sales.Total Margin %");
        let b = parse_bound("Total Sales", Role::Values, &ds).unwrap();
        assert_eq!(b.query_ref(), "Sales.Total Sales");
        let b = parse_bound("Order Quantity", Role::Values, &ds).unwrap();
        assert!(matches!(b, Bound::Measure { .. }));
    }

    #[test]
    fn pivot_series_creates_one_column_per_series() {
        let ds = demo_dataset();
        let mut v = visual(VisualKind::Column);
        v.bindings.push(Binding {
            role: Role::Series,
            bound: Bound::Field {
                field: FieldRef::new("Product", "Product Category"),
            },
        });
        let dv = v.data_view(&ds, None).unwrap();
        assert_eq!(dv.categories.len(), 4);
        assert_eq!(dv.series.len(), 4);
        let first_total: f64 = dv.series.iter().filter_map(|s| s.values[0].as_f64()).sum();
        assert!(first_total > 0.0);
    }

    #[test]
    fn format_objects_patch() {
        let mut f = Format::default();
        let patch = serde_json::json!({
            "title": {"text": "Revenue", "show": true},
            "valueAxis": {"min": 0, "max": 1000, "gridlines": false},
            "labels": {"show": true, "precision": 1, "position": "inside_end"},
            "legend": {"position": "right"},
            "sort": {"mode": "value_asc", "topN": 5, "others": true}
        });
        let changed = apply_objects(&mut f, &patch).unwrap();
        assert!(changed.contains(&"title.text".to_string()));
        assert_eq!(f.title.as_deref(), Some("Revenue"));
        assert_eq!(f.value_max, Some(1000.0));
        assert_eq!(f.label_position, LabelPosition::InsideEnd);
        assert_eq!(f.legend, LegendPosition::Right);
        assert_eq!(f.top_n, Some(5));
        assert!(f.others);
        assert!(apply_objects(&mut f, &serde_json::json!({"nope": {}})).is_err());
    }

    #[test]
    fn selection_creates_highlights_not_filters() {
        let ds = demo_dataset();
        let v = visual(VisualKind::Column);
        let dv = v.data_view(&ds, None).unwrap();
        let base: f64 = dv.series[0].values.iter().filter_map(|v| v.as_f64()).sum();
        let sel = crate::dashboard::Selection {
            source_visual: "other".into(),
            table: "Territory".into(),
            column: "Continent".into(),
            values: vec!["Europe".into()],
        };
        let dv2 = v.data_view(&ds, Some(&sel)).unwrap();
        let total: f64 = dv2.series[0].values.iter().filter_map(|v| v.as_f64()).sum();
        assert!((total - base).abs() < 1.0);
        assert!(dv2.series[0].highlights.iter().any(|h| h.is_some()));
    }
}
