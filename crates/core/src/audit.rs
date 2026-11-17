//! Design audit: the part Copilot does not do.
//!
//! Every finding is grounded in the resolved data, so the advice is concrete
//! ("23 slices", "value axis starts at 4,800") rather than generic.

use crate::dashboard::Dashboard;
use crate::dataset::Dataset;
use crate::query::DataView;
use crate::theme::{Theme, contrast_ratio};
use crate::visual::{LabelPosition, Role, SortMode, VisualKind};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    High,
    Medium,
    Low,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Finding {
    pub code: String,
    pub severity: Severity,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visual_id: Option<String>,
    pub message: String,
    /// A concrete tool call that would fix it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fix: Option<String>,
}

pub fn audit(
    dashboard: &Dashboard,
    ds: &Dataset,
    views: &HashMap<String, DataView>,
    theme: &Theme,
) -> Vec<Finding> {
    let mut out = Vec::new();
    let mut seen_kinds: HashMap<(String, String), String> = HashMap::new();

    for v in &dashboard.visuals {
        let dv = views.get(&v.id);
        let groups = dv.map(|d| d.categories.len()).unwrap_or(0);
        let series = dv.map(|d| d.series.len()).unwrap_or(0);

        if v.bindings.is_empty() {
            out.push(Finding {
                code: "empty-visual".into(),
                severity: Severity::High,
                visual_id: Some(v.id.clone()),
                message: format!("'{}' has no fields and renders an empty state.", v.title),
                fix: Some(format!(
                    "graphcraft_delete_visual {{\"visual_id\":\"{}\"}}",
                    v.id
                )),
            });
            continue;
        }

        if v.format.show_title && v.title.trim().is_empty() {
            out.push(Finding {
                code: "missing-title".into(),
                severity: Severity::Low,
                visual_id: Some(v.id.clone()),
                message: format!("{} has no title, so the measure is ambiguous.", v.id),
                fix: Some(format!(
                    "graphcraft_set_format {{\"visual_id\":\"{}\",\"objects\":{{\"title\":{{\"text\":\"<measure> by <dimension>\"}}}}}}",
                    v.id
                )),
            });
        }

        match v.kind {
            VisualKind::Pie | VisualKind::Donut => {
                if groups > 6 {
                    out.push(Finding {
                        code: "pie-too-many-slices".into(),
                        severity: if groups > 10 { Severity::High } else { Severity::Medium },
                        visual_id: Some(v.id.clone()),
                        message: format!(
                            "'{}' has {groups} slices; angle comparison stops being readable past 6.",
                            v.title
                        ),
                        fix: Some(format!(
                            "graphcraft_set_format {{\"visual_id\":\"{}\",\"objects\":{{\"sort\":{{\"topN\":6,\"others\":true}}}}}} or switch to a bar chart",
                            v.id
                        )),
                    });
                }
            }
            VisualKind::Bar | VisualKind::Column => {
                if groups > 20 && v.format.top_n.is_none() {
                    out.push(Finding {
                        code: "too-many-bars".into(),
                        severity: Severity::Medium,
                        visual_id: Some(v.id.clone()),
                        message: format!(
                            "'{}' draws {groups} bars; the long tail is unreadable.",
                            v.title
                        ),
                        fix: Some(format!(
                            "graphcraft_set_format {{\"visual_id\":\"{}\",\"objects\":{{\"sort\":{{\"topN\":10,\"others\":true}}}}}}",
                            v.id
                        )),
                    });
                }
                if v.format.sort == SortMode::Natural && groups > 4 {
                    out.push(Finding {
                        code: "unsorted-bars".into(),
                        severity: Severity::Low,
                        visual_id: Some(v.id.clone()),
                        message: format!("'{}' keeps the model order; bars compare better sorted by value.", v.title),
                        fix: Some(format!(
                            "graphcraft_set_format {{\"visual_id\":\"{}\",\"objects\":{{\"sort\":{{\"mode\":\"value_desc\"}}}}}}",
                            v.id
                        )),
                    });
                }
                if let Some(min) = v.format.value_min {
                    if min > 0.0 && groups > 0 {
                        out.push(Finding {
                            code: "truncated-axis".into(),
                            severity: Severity::High,
                            visual_id: Some(v.id.clone()),
                            message: format!(
                                "'{}' starts the value axis at {min}, which exaggerates differences.",
                                v.title
                            ),
                            fix: Some(format!(
                                "graphcraft_set_format {{\"visual_id\":\"{}\",\"objects\":{{\"valueAxis\":{{\"min\":0}}}}}}",
                                v.id
                            )),
                        });
                    }
                }
                if series > 6 {
                    out.push(Finding {
                        code: "too-many-series".into(),
                        severity: Severity::Medium,
                        visual_id: Some(v.id.clone()),
                        message: format!("'{}' has {series} series; colour is no longer discriminating.", v.title),
                        fix: Some(format!(
                            "graphcraft_set_format {{\"visual_id\":\"{}\",\"objects\":{{\"legend\":{{\"position\":\"right\"}},\"sort\":{{\"topN\":6,\"others\":true}}}}}}",
                            v.id
                        )),
                    });
                }
            }
            VisualKind::Line | VisualKind::Area => {
                if groups < 3 {
                    out.push(Finding {
                        code: "line-too-few-points".into(),
                        severity: Severity::Medium,
                        visual_id: Some(v.id.clone()),
                        message: format!(
                            "'{}' has {groups} points; a line implies a trend that is not there.",
                            v.title
                        ),
                        fix: Some(format!(
                            "graphcraft_set_format {{\"visual_id\":\"{}\",\"kind\":\"column\"}}",
                            v.id
                        )),
                    });
                }
            }
            VisualKind::Table => {
                let cols = dv.map(|d| d.columns.len()).unwrap_or(0);
                if cols > 7 {
                    out.push(Finding {
                        code: "wide-table".into(),
                        severity: Severity::Low,
                        visual_id: Some(v.id.clone()),
                        message: format!(
                            "'{}' has {cols} columns; consider splitting the table.",
                            v.title
                        ),
                        fix: None,
                    });
                }
            }
            VisualKind::Text | VisualKind::Matrix | VisualKind::Combo | VisualKind::MultiRowCard => {}
            VisualKind::Slicer => {
                if groups > 40 {
                    out.push(Finding {
                        code: "long-slicer".into(),
                        severity: Severity::Low,
                        visual_id: Some(v.id.clone()),
                        message: format!("'{}' lists {groups} values; a slicer this long is hard to scan.", v.title),
                        fix: Some("Slice by a coarser field (e.g. continent instead of country) or use a hierarchy".into()),
                    });
                }
            }
            VisualKind::Funnel | VisualKind::Waterfall | VisualKind::Treemap => {
                if groups > 15 {
                    out.push(Finding {
                        code: "too-many-categories".into(),
                        severity: Severity::Medium,
                        visual_id: Some(v.id.clone()),
                        message: format!("'{}' has {groups} categories; this chart type reads best with a handful.", v.title),
                        fix: Some(format!("graphcraft_set_format {{\"visual_id\":\"{}\",\"objects\":{{\"sort\":{{\"topN\":8,\"others\":true}}}}}}", v.id)),
                    });
                }
            }
            VisualKind::Gauge => {
                if v.bindings_of(Role::Values).count() < 2 && v.format.value_max.is_none() {
                    out.push(Finding {
                        code: "gauge-without-target".into(),
                        severity: Severity::Low,
                        visual_id: Some(v.id.clone()),
                        message: format!("'{}' has no target or maximum, so its scale is arbitrary.", v.title),
                        fix: Some(format!("Bind a target measure as the second value of {}", v.id)),
                    });
                }
            }
            VisualKind::Kpi | VisualKind::Card => {
                if v.kind == VisualKind::Kpi && v.bindings_of(Role::Values).count() < 2 {
                    out.push(Finding {
                        code: "kpi-without-comparison".into(),
                        severity: Severity::Low,
                        visual_id: Some(v.id.clone()),
                        message: format!(
                            "'{}' is a KPI without a comparison measure; bind a second measure (cost, target, prior period) to make it decision-ready.",
                            v.title
                        ),
                        fix: Some(format!(
                            "graphcraft_set_encoding {{\"visual_id\":\"{}\",\"role\":\"values\",\"fields\":[\"Sales.Total Sales\",\"Sales.Total Cost\"]}}",
                            v.id
                        )),
                    });
                }
            }
            VisualKind::Scatter => {
                if v.bindings_of(Role::Values).count() < 2 {
                    out.push(Finding {
                        code: "scatter-needs-two-values".into(),
                        severity: Severity::High,
                        visual_id: Some(v.id.clone()),
                        message: format!("'{}' needs two numeric values (x and y).", v.title),
                        fix: None,
                    });
                }
            }
        }

        // Data labels must not be inside a 4px bar.
        if v.format.data_labels && v.format.label_position == LabelPosition::InsideEnd && groups > 0
        {
            if let Some(dv) = dv {
                let max = dv
                    .series
                    .iter()
                    .flat_map(|s| s.values.iter())
                    .filter_map(|v| v.as_f64())
                    .fold(0.0f64, f64::max);
                if max < 6.0 {
                    out.push(Finding {
                        code: "labels-inside-tiny-bars".into(),
                        severity: Severity::Low,
                        visual_id: Some(v.id.clone()),
                        message: "Labels are inside bars but the values are tiny.".into(),
                        fix: Some(format!(
                            "graphcraft_set_format {{\"visual_id\":\"{}\",\"objects\":{{\"labels\":{{\"position\":\"outside_end\"}}}}}}",
                            v.id
                        )),
                    });
                }
            }
        }

        // Duplicate chart definitions.
        let sig = format!(
            "{}|{}",
            v.kind.slug(),
            v.bindings
                .iter()
                .map(|b| b.bound.query_ref())
                .collect::<Vec<_>>()
                .join(",")
        );
        if let Some(prev) = seen_kinds.insert((v.kind.slug().into(), sig.clone()), v.id.clone()) {
            let _ = prev;
            out.push(Finding {
                code: "duplicate-visual".into(),
                severity: Severity::Low,
                visual_id: Some(v.id.clone()),
                message: format!(
                    "'{}' duplicates another visual's fields; merge or remove one.",
                    v.title
                ),
                fix: Some(format!(
                    "graphcraft_delete_visual {{\"visual_id\":\"{}\"}}",
                    v.id
                )),
            });
        }
    }

    // Geometry.
    for (i, a) in dashboard.visuals.iter().enumerate() {
        for b in dashboard.visuals.iter().skip(i + 1) {
            if a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h {
                out.push(Finding {
                    code: "overlapping-visuals".into(),
                    severity: Severity::High,
                    visual_id: Some(b.id.clone()),
                    message: format!("'{}' and '{}' overlap.", a.title, b.title),
                    fix: Some(format!(
                        "graphcraft_move_visual {{\"visual_id\":\"{}\",\"x\":{},\"y\":{}}}",
                        b.id,
                        a.x + a.w + 16.0,
                        b.y
                    )),
                });
            }
        }
        if a.x + a.w > dashboard.canvas_width || a.y + a.h > dashboard.canvas_height {
            out.push(Finding {
                code: "off-canvas".into(),
                severity: Severity::Medium,
                visual_id: Some(a.id.clone()),
                message: format!("'{}' extends past the canvas.", a.title),
                fix: None,
            });
        }
    }

    // Contrast of body text against the surface.
    if contrast_ratio(&theme.text, &theme.background) < 4.5 {
        out.push(Finding {
            code: "low-contrast".into(),
            severity: Severity::Medium,
            visual_id: None,
            message: format!(
                "Text {} on {} is below WCAG AA (4.5:1).",
                theme.text, theme.background
            ),
            fix: None,
        });
    }

    for issue in dashboard.validate(ds) {
        out.push(Finding {
            code: "model-issue".into(),
            severity: Severity::High,
            visual_id: None,
            message: issue,
            fix: None,
        });
    }

    out.sort_by_key(|f| match f.severity {
        Severity::High => 0,
        Severity::Medium => 1,
        Severity::Low => 2,
    });
    out
}

pub fn audit_to_text(findings: &[Finding]) -> String {
    if findings.is_empty() {
        return "No issues found. The dashboard passes the audit.".into();
    }
    findings
        .iter()
        .map(|f| {
            format!(
                "[{}] {}{}\n  {}{}",
                match f.severity {
                    Severity::High => "high",
                    Severity::Medium => "medium",
                    Severity::Low => "low",
                },
                f.code,
                f.visual_id
                    .as_ref()
                    .map(|v| format!(" ({v})"))
                    .unwrap_or_default(),
                f.message,
                f.fix
                    .as_ref()
                    .map(|x| format!("\n  fix: {x}"))
                    .unwrap_or_default()
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::query::execute;

    #[test]
    fn flags_pie_and_truncated_axis() {
        let ds = crate::dataset::demo_dataset();
        let mut dashboard = Dashboard::default();
        let mut v = crate::workspace::demo_dashboard().visuals.remove(0);
        v.kind = VisualKind::Pie;
        v.bindings = vec![crate::visual::Binding {
            role: Role::Category,
            bound: crate::visual::Bound::Field {
                field: crate::dataset::FieldRef::new("Product", "Product"),
            },
        }];
        v.bindings.push(crate::visual::Binding {
            role: Role::Values,
            bound: crate::visual::Bound::Measure {
                measure: crate::query::MeasureRef::Named("Sales.Total Sales".into()),
            },
        });
        v.format.value_min = Some(500.0);
        let dv = execute(&ds, &v.query(), None).unwrap();
        dashboard.visuals.push(v.clone());
        let mut views = HashMap::new();
        views.insert(v.id.clone(), dv);
        let findings = audit(&dashboard, &ds, &views, &Theme::powerbi());
        assert!(findings.iter().any(|f| f.code == "pie-too-many-slices"));

        // The same value axis rule applies to column charts.
        let mut column = v.clone();
        column.kind = VisualKind::Column;
        column.title = "Truncated".into();
        let dv = execute(&ds, &column.query(), None).unwrap();
        let mut dashboard2 = Dashboard::default();
        dashboard2.visuals.push(column.clone());
        let mut views2 = HashMap::new();
        views2.insert(column.id.clone(), dv);
        let findings = audit(&dashboard2, &ds, &views2, &Theme::powerbi());
        assert!(findings.iter().any(|f| f.code == "truncated-axis"));
    }
}
