//! Chart recommendation, exposed to agents as a tool.
//!
//! The rules are deliberately explainable: an agent can read the rationale and
//! the alternatives instead of trusting a black box.

use crate::dataset::{Dataset, FieldRef};
use crate::value::DataType;
use crate::visual::{Binding, Bound, Role, VisualKind};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Intent {
    Compare,
    Trend,
    Composition,
    Distribution,
    Relationship,
    Detail,
}

impl Intent {
    pub fn parse(s: &str) -> Option<Intent> {
        Some(match s.to_lowercase().as_str() {
            "compare" | "comparison" | "rank" | "ranking" => Intent::Compare,
            "trend" | "time" | "over_time" | "growth" => Intent::Trend,
            "composition" | "share" | "part_to_whole" | "percentage" => Intent::Composition,
            "distribution" | "spread" | "histogram" => Intent::Distribution,
            "relationship" | "correlation" | "scatter" => Intent::Relationship,
            "detail" | "table" | "list" | "rows" => Intent::Detail,
            _ => return None,
        })
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Suggestion {
    pub kind: VisualKind,
    pub bindings: Vec<Binding>,
    pub rationale: String,
    pub alternatives: Vec<String>,
    pub warnings: Vec<String>,
}

#[derive(Clone, Debug, Default)]
struct Profile {
    temporal: Vec<FieldRef>,
    categorical: Vec<FieldRef>,
    numeric: Vec<FieldRef>,
    measures: Vec<String>,
    cardinality: Vec<(FieldRef, usize)>,
}

pub fn suggest(
    ds: &Dataset,
    fields: &[Bound],
    intent: Option<Intent>,
) -> Result<Suggestion, String> {
    let mut p = Profile::default();
    for b in fields {
        match b {
            Bound::Field { field } => {
                let col = ds
                    .column(field)
                    .ok_or_else(|| format!("unknown field {field}"))?;
                match col.data_type {
                    DataType::Date | DataType::DateTime => p.temporal.push(field.clone()),
                    DataType::Integer | DataType::Decimal => p.numeric.push(field.clone()),
                    DataType::Text | DataType::Boolean => p.categorical.push(field.clone()),
                }
                let distinct = ds
                    .table(&field.table)
                    .map(|t| t.distinct_values(&field.column, 10_000).len())
                    .unwrap_or(0);
                p.cardinality.push((field.clone(), distinct));
            }
            Bound::Measure { measure } => p.measures.push(measure.query_ref()),
        }
    }
    let has_numeric = !p.numeric.is_empty() || !p.measures.is_empty();
    if !has_numeric {
        return Err(
            "no numeric field selected; add a numeric column or a measure so there is something to plot"
                .into(),
        );
    }
    if p.cardinality.iter().any(|(_, c)| *c == 0) {
        return Err("a selected column has no values".into());
    }

    let intent = intent.unwrap_or_else(|| infer_intent(&p));
    let mut warnings = vec![];
    let mut alternatives = vec![];
    let (kind, role_order, rationale) = match intent {
        Intent::Trend if !p.temporal.is_empty() => (
            VisualKind::Line,
            vec![p.temporal[0].clone()],
            "A date field on the x axis with a measure on the y axis is a time series; a line encodes change over time better than bars."
                .to_string(),
        ),
        Intent::Composition => {
            let total = p
                .cardinality
                .iter()
                .filter(|(f, _)| p.categorical.contains(f))
                .map(|(_, c)| *c)
                .min()
                .unwrap_or(0);
            if total <= 6 {
                (
                    VisualKind::Donut,
                    vec![p.categorical.first().cloned().unwrap_or_else(|| p.temporal[0].clone())],
                    "Few categories and a single measure means part-to-whole; a donut keeps the total visible."
                        .to_string(),
                )
            } else {
                warnings.push(format!("{total} categories is too many for a pie; using a bar chart instead."));
                (
                    VisualKind::Bar,
                    vec![p.categorical.first().cloned().unwrap_or_else(|| p.temporal[0].clone())],
                    "Too many slices for part-to-whole, so a ranked bar chart compares shares more accurately."
                        .to_string(),
                )
            }
        }
        Intent::Relationship => (
            VisualKind::Scatter,
            p.numeric.iter().take(2).cloned().collect(),
            "Two numeric fields without a category is a relationship question; scatter shows the joint distribution."
                .to_string(),
        ),
        Intent::Detail => (
            VisualKind::Table,
            p.categorical.iter().take(3).cloned().collect(),
            "Several dimensions plus measures read better as a table than as marks.".to_string(),
        ),
        Intent::Distribution => (
            VisualKind::Column,
            vec![p.categorical.first().or(p.temporal.first()).cloned().unwrap_or_else(|| p.numeric[0].clone())],
            "Grouping the numeric field by its dimension shows the distribution per bucket.".to_string(),
        ),
        _ => {
            if p.categorical.is_empty() && p.temporal.is_empty() {
                (
                    VisualKind::Card,
                    vec![],
                    "A single measure with no dimension is a headline number, so a card avoids a meaningless axis."
                        .to_string(),
                )
            } else if p.categorical.len() >= 2 && p.measures.len() >= 2 {
                (
                    VisualKind::Table,
                    p.categorical.iter().take(2).cloned().collect(),
                    "Two dimensions and two measures would need a matrix; a table keeps every value readable."
                        .to_string(),
                )
            } else if p
                .cardinality
                .iter()
                .filter(|(f, _)| p.categorical.contains(f))
                .any(|(_, c)| *c > 14)
            {
                (
                    VisualKind::Bar,
                    vec![p.categorical[0].clone()],
                    "Long category labels and many members read better on horizontal bars.".to_string(),
                )
            } else {
                (
                    VisualKind::Column,
                    vec![p
                        .categorical
                        .first()
                        .or(p.temporal.first())
                        .cloned()
                        .unwrap_or_else(|| p.numeric[0].clone())],
                    "Comparing a measure across a small set of categories is a magnitude question; columns sort naturally by value."
                        .to_string(),
                )
            }
        }
    };

    // Compose bindings: dimensions first, then measures.
    let mut bindings = Vec::new();
    if kind == VisualKind::Scatter {
        if p.numeric.len() < 2 {
            return Err("a scatter chart needs two numeric fields (x and y)".into());
        }
        for f in p.numeric.iter().take(2) {
            bindings.push(Binding {
                role: Role::Values,
                bound: Bound::Field { field: f.clone() },
            });
        }
        return Ok(Suggestion {
            kind,
            bindings,
            rationale,
            alternatives,
            warnings,
        });
    }
    for f in role_order {
        bindings.push(Binding {
            role: Role::Category,
            bound: Bound::Field { field: f },
        });
    }
    if let Some(m) = p.measures.first() {
        bindings.push(Binding {
            role: Role::Values,
            bound: Bound::Measure {
                measure: crate::query::MeasureRef::Named(m.clone()),
            },
        });
    } else {
        for f in p
            .numeric
            .iter()
            .take(if kind == VisualKind::Scatter { 2 } else { 1 })
        {
            bindings.push(Binding {
                role: Role::Values,
                bound: Bound::Field { field: f.clone() },
            });
        }
    }

    for other in [
        VisualKind::Bar,
        VisualKind::Column,
        VisualKind::Line,
        VisualKind::Table,
        VisualKind::Pie,
    ] {
        if other != kind {
            alternatives.push(other.label().into());
        }
    }

    Ok(Suggestion {
        kind,
        bindings,
        rationale,
        alternatives,
        warnings,
    })
}

fn infer_intent(p: &Profile) -> Intent {
    if !p.temporal.is_empty() && (!p.numeric.is_empty() || !p.measures.is_empty()) {
        Intent::Trend
    } else if p.numeric.len() >= 2 && p.categorical.is_empty() {
        Intent::Relationship
    } else if !p.categorical.is_empty() && p.measures.len() >= 2 {
        Intent::Detail
    } else {
        Intent::Compare
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dataset::demo_dataset;

    fn field(t: &str, c: &str) -> Bound {
        Bound::Field {
            field: FieldRef::new(t, c),
        }
    }

    #[test]
    fn date_and_measure_suggests_line() {
        let ds = demo_dataset();
        let s = suggest(
            &ds,
            &[
                field("Calendar", "Date"),
                Bound::Measure {
                    measure: crate::query::MeasureRef::Named("Sales.Total Sales".into()),
                },
            ],
            None,
        )
        .unwrap();
        assert_eq!(s.kind, VisualKind::Line);
    }

    #[test]
    fn many_categories_picks_bar_over_pie() {
        let ds = demo_dataset();
        let s = suggest(
            &ds,
            &[
                field("Product", "Product"),
                Bound::Measure {
                    measure: crate::query::MeasureRef::Named("Sales.Total Sales".into()),
                },
            ],
            Some(Intent::Composition),
        )
        .unwrap();
        assert_eq!(s.kind, VisualKind::Bar);
        assert!(!s.warnings.is_empty());
    }

    #[test]
    fn two_numbers_suggest_scatter() {
        let ds = demo_dataset();
        let s = suggest(
            &ds,
            &[
                field("Sales", "Order Quantity"),
                field("Sales", "Total Sales"),
            ],
            Some(Intent::Relationship),
        )
        .unwrap();
        assert_eq!(s.kind, VisualKind::Scatter);
        assert_eq!(s.bindings.len(), 2);
    }

    #[test]
    fn no_numbers_is_an_error() {
        let ds = demo_dataset();
        assert!(suggest(&ds, &[field("Territory", "Continent")], None).is_err());
    }
}
