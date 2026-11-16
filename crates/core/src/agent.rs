//! A small, deterministic planner for the in-app command bar.
//!
//! It is not an LLM. It turns a short instruction into the same typed tool
//! calls an MCP agent uses, so the offline path and the agent path cannot
//! drift. Open ended requests are routed to an attached agent.

use crate::dataset::Dataset;
use crate::visual::{Role, VisualKind};
use crate::workspace::Workspace;
use serde::{Deserialize, Serialize};
use serde_json::json;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Invocation {
    pub tool: String,
    pub args: serde_json::Value,
    /// Why the planner chose this call.
    pub because: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Plan {
    pub message: String,
    pub calls: Vec<Invocation>,
}

const KIND_WORDS: &[(&str, VisualKind)] = &[
    ("stacked column", VisualKind::Column),
    ("stacked bar", VisualKind::Bar),
    ("column chart", VisualKind::Column),
    ("column", VisualKind::Column),
    ("bar chart", VisualKind::Bar),
    ("bar", VisualKind::Bar),
    ("line chart", VisualKind::Line),
    ("line", VisualKind::Line),
    ("area chart", VisualKind::Area),
    ("area", VisualKind::Area),
    ("scatter", VisualKind::Scatter),
    ("donut", VisualKind::Donut),
    ("doughnut", VisualKind::Donut),
    ("pie", VisualKind::Pie),
    ("table", VisualKind::Table),
    ("kpi", VisualKind::Kpi),
    ("card", VisualKind::Card),
    ("trend", VisualKind::Line),
    ("share", VisualKind::Donut),
];

const SYNONYMS: &[(&str, &str)] = &[
    ("revenue", "Sales.Total Sales"),
    ("sales", "Sales.Total Sales"),
    ("turnover", "Sales.Total Sales"),
    ("cost", "Sales.Total Cost"),
    ("margin percentage", "Sales.Total Margin %"),
    ("margin %", "Sales.Total Margin %"),
    ("margin", "Sales.Total Margin"),
    ("quantity", "Sales.Order Quantity"),
    ("units", "Sales.Order Quantity"),
    ("orders", "Sales.Order Quantity"),
    ("average order", "Sales.Avg Order Value"),
    ("avg order", "Sales.Avg Order Value"),
    ("continent", "Territory.Continent"),
    ("country", "Territory.Country"),
    ("region", "Territory.Region"),
    ("category", "Product.Product Category"),
    ("subcategory", "Product.Product Subcategory"),
    ("product", "Product.Product"),
    ("month", "Calendar.Month"),
    ("year", "Calendar.Year"),
    ("quarter", "Calendar.Quarter"),
];

pub fn plan(ws: &Workspace, text: &str, selected: Option<&str>) -> Result<Plan, String> {
    let text = text.trim();
    if text.is_empty() {
        return Err("Type an instruction, e.g. \"revenue by continent as a bar chart\".".into());
    }
    let lower = text.to_lowercase();
    let ds = ws.ds();

    // 1. Commands that act on an existing visual.
    if lower.starts_with("delete ") || lower.starts_with("remove ") {
        let target = selected
            .map(|s| s.to_string())
            .or_else(|| find_visual(ws, &lower))
            .ok_or("select a visual first, or say the exact title")?;
        return Ok(Plan {
            message: format!("Removing {target}."),
            calls: vec![Invocation {
                tool: "graphcraft_delete_visual".into(),
                args: json!({ "visual_id": target }),
                because: "the instruction asked to delete a visual".into(),
            }],
        });
    }

    if lower.starts_with("undo") {
        return Ok(Plan {
            message: "Undoing the last change.".into(),
            calls: vec![Invocation {
                tool: "graphcraft_undo".into(),
                args: json!({}),
                because: "undo requested".into(),
            }],
        });
    }

    if lower.starts_with("audit") || lower.contains("what's wrong") || lower.contains("review") {
        return Ok(Plan {
            message: "Auditing the dashboard.".into(),
            calls: vec![Invocation {
                tool: "graphcraft_audit".into(),
                args: json!({}),
                because: "design review requested".into(),
            }],
        });
    }

    if lower.starts_with("title ") || lower.starts_with("rename ") {
        let new_title = text
            .split_once(' ')
            .map(|(_, rest)| rest.trim())
            .unwrap_or("")
            .trim_matches('"')
            .to_string();
        let target = selected
            .map(|s| s.to_string())
            .ok_or("select a visual to rename")?;
        return Ok(Plan {
            message: format!("Renaming to \"{new_title}\"."),
            calls: vec![Invocation {
                tool: "graphcraft_set_format".into(),
                args: json!({ "visual_id": target, "objects": { "title": { "text": new_title } } }),
                because: "rename requested for the selected visual".into(),
            }],
        });
    }

    // 2. Formatting tweaks for the selected visual.
    let kind_word = KIND_WORDS
        .iter()
        .find(|(w, _)| lower.contains(w))
        .map(|(_, k)| *k);
    let has_create_verb = [
        "show", "create", "add", "plot", "chart", "make", "build", "visuali",
    ]
    .iter()
    .any(|v| lower.contains(v));
    let mentions_fields = find_fields(ds, &lower);
    let is_modifier_only =
        (lower.starts_with("make ") || lower.starts_with("turn ") || lower.starts_with("change "))
            && kind_word.is_some()
            && mentions_fields.is_empty();

    if is_modifier_only {
        let target = selected
            .map(|s| s.to_string())
            .ok_or("select a visual to change")?;
        let kind = kind_word.unwrap();
        return Ok(Plan {
            message: format!("Switching the visual to {}.", kind.label()),
            calls: vec![Invocation {
                tool: "graphcraft_set_visual_kind".into(),
                args: json!({ "visual_id": target, "kind": kind.slug() }),
                because: "the instruction names a chart type and a visual is selected".into(),
            }],
        });
    }

    let mut calls: Vec<Invocation> = Vec::new();
    let mut notes: Vec<String> = Vec::new();
    let target = selected.map(|s| s.to_string());

    if let Some(t) = &target {
        let mut objects = serde_json::Map::new();
        if lower.contains("data label") || lower.contains("show values") || lower.contains("label")
        {
            objects.insert("labels".into(), json!({ "show": true }));
        }
        if lower.contains("no legend") || lower.contains("hide legend") {
            objects.insert("legend".into(), json!({ "show": false }));
        } else if lower.contains("legend") {
            objects.insert(
                "legend".into(),
                json!({ "show": true, "position": "right" }),
            );
        }
        if lower.contains("stacked") {
            objects.insert("stacking".into(), json!({ "enabled": true }));
        }
        if !objects.is_empty() && mentions_fields.is_empty() && kind_word.is_none() {
            calls.push(Invocation {
                tool: "graphcraft_set_format".into(),
                args: json!({ "visual_id": t, "objects": serde_json::Value::Object(objects) }),
                because: "formatting keywords found in the instruction".into(),
            });
            return Ok(Plan {
                message: "Updated the selected visual.".into(),
                calls,
            });
        }
    }

    // 3. Create a visual from fields found in the text.
    let is_question = ["why ", "how ", "what ", "should ", "is "]
        .iter()
        .any(|q| lower.starts_with(q));
    let visual_intent = has_create_verb || kind_word.is_some() || lower.contains(" by ");
    if is_question && !visual_intent {
        return Err(
            "That is an analysis question, not a chart instruction. Connect an MCP agent for open ended reasoning, or ask for a concrete visual such as \"revenue by continent\"."
                .into(),
        );
    }
    if mentions_fields.is_empty() {
        if has_create_verb || kind_word.is_some() {
            return Err(
                "I could not match a field. Try naming a column or measure, e.g. \"revenue by continent\". For open ended requests, connect an MCP agent."
                    .into(),
            );
        }
        return Err(
            "I only handle field based requests offline (create, change, sort, top N, labels, delete, audit). Try \"revenue by month as a line chart\"."
                .into(),
        );
    }

    let (measure, dimension) = split_fields(ds, &lower);
    let kind = kind_word.unwrap_or_else(|| {
        if dimension.is_none() {
            VisualKind::Card
        } else if measure.is_some() {
            VisualKind::Column
        } else {
            VisualKind::Table
        }
    });

    let mut fields_by_role = serde_json::Map::new();
    if let Some(d) = &dimension {
        fields_by_role.insert("category".into(), json!([d]));
    }
    if let Some(m) = &measure {
        fields_by_role.insert("values".into(), json!([m]));
    } else if let Some(d) = &dimension {
        // A bare dimension: count rows so the visual has a measure.
        fields_by_role.insert("values".into(), json!([format!("Count({d})")]));
    }

    let top_n = parse_top_n(&lower);
    let mut args = json!({
        "kind": kind.slug(),
        "fields": serde_json::Value::Object(fields_by_role),
    });
    if let Some(n) = top_n {
        args["objects"] = json!({ "sort": { "topN": n, "others": true } });
    }
    if lower.contains("stacked") {
        args["objects"] = json!({ "stacking": { "enabled": true } });
    }
    if lower.contains("label") {
        let mut o = args.get("objects").cloned().unwrap_or_else(|| json!({}));
        o["labels"] = json!({ "show": true });
        args["objects"] = o;
    }
    calls.push(Invocation {
        tool: "graphcraft_create_visual".into(),
        args,
        because: format!(
            "the instruction names {}{} and {}",
            measure.as_deref().unwrap_or("a count"),
            if dimension.is_some() {
                " by a dimension"
            } else {
                ""
            },
            kind.label()
        ),
    });

    // Sort instructions.
    if lower.contains("sort") || lower.contains("order by") {
        let mode = if lower.contains("ascending") || lower.contains("lowest") {
            "value_asc"
        } else {
            "value_desc"
        };
        calls.push(Invocation {
            tool: "graphcraft_set_format".into(),
            args: json!({ "visual_id": "@last", "objects": { "sort": { "mode": mode } } }),
            because: "the instruction asks for an explicit sort".into(),
        });
        notes.push(format!("sorted by {mode}"));
    }

    Ok(Plan {
        message: format!(
            "Created a {} from the matching fields.{}",
            kind.label(),
            if notes.is_empty() {
                String::new()
            } else {
                format!(" {}", notes.join("; "))
            }
        ),
        calls,
    })
}

fn parse_top_n(lower: &str) -> Option<usize> {
    let words: Vec<&str> = lower.split_whitespace().collect();
    for (i, w) in words.iter().enumerate() {
        if (*w == "top" || *w == "first") && i + 1 < words.len() {
            if let Ok(n) = words[i + 1]
                .trim_matches(|c: char| !c.is_ascii_digit())
                .parse::<usize>()
            {
                if n > 0 {
                    return Some(n);
                }
            }
        }
    }
    None
}

fn find_visual(ws: &Workspace, lower: &str) -> Option<String> {
    ws.dashboard
        .visuals
        .iter()
        .find(|v| lower.contains(&v.title.to_lowercase()) || lower.contains(&v.id.to_lowercase()))
        .map(|v| v.id.clone())
}

/// Fields matched in the text, longest matched phrase first.
fn find_fields(ds: &Dataset, lower: &str) -> Vec<String> {
    // (length, query ref, the literal words found in the sentence)
    let mut hits: Vec<(usize, String, String)> = Vec::new();
    for (word, target) in SYNONYMS {
        if lower.contains(word) {
            hits.push((word.len(), (*target).to_string(), (*word).to_string()));
        }
    }
    for m in &ds.measures {
        let d = m.display().to_lowercase();
        if d.len() >= 3 && lower.contains(&d) {
            hits.push((d.len(), m.name.clone(), d));
        }
    }
    for (t, c) in ds.fields() {
        let n = c.name.to_lowercase();
        if n.len() >= 3 && lower.contains(&n) {
            hits.push((n.len(), format!("{}.{}", t.name, c.name), n));
        }
    }
    hits.sort_by(|a, b| b.0.cmp(&a.0));
    let mut out: Vec<String> = Vec::new();
    let mut covered: Vec<(usize, usize)> = Vec::new();
    for (len, target, needle) in hits {
        if out.iter().any(|x| x == &target) {
            continue;
        }
        if let Some(pos) = lower.find(&needle) {
            let span = (pos, pos + len.max(needle.len()));
            if covered.iter().any(|(a, b)| span.0 < *b && *a < span.1) {
                continue;
            }
            covered.push(span);
            out.push(target);
        }
    }
    out
}

fn split_fields(ds: &Dataset, lower: &str) -> (Option<String>, Option<String>) {
    let matched = find_fields(ds, lower);
    let after_by = lower.split_once(" by ").map(|(_, rest)| rest.to_string());
    let mut measure = None;
    let mut dimension = None;
    for f in &matched {
        let is_measure = ds.measure(f).is_some() || f.contains('(');
        let is_numeric_col = crate::dataset::FieldRef::parse(f)
            .and_then(|fr| ds.column(&fr).map(|c| c.data_type.is_numeric()))
            .unwrap_or(false);
        if is_measure || is_numeric_col {
            if measure.is_none() {
                measure = Some(f.clone());
            }
        } else if dimension.is_none() {
            dimension = Some(f.clone());
        }
    }
    // "sales by continent" — the dimension after "by" wins.
    if let Some(rest) = after_by {
        for f in &matched {
            let Some(fr) = crate::dataset::FieldRef::parse(f) else {
                continue;
            };
            let name = fr.column.to_lowercase();
            if rest.contains(&name) && ds.column(&fr).is_some() {
                dimension = Some(f.clone());
            }
        }
    }
    (measure, dimension)
}

/// Map a role name from the planner to the visual binding role.
pub fn role_of(s: &str) -> Option<Role> {
    Role::parse(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn creates_a_bar_chart_from_natural_language() {
        let ws = Workspace::demo();
        let plan = plan(&ws, "show revenue by continent as a bar chart", None).unwrap();
        let call = &plan.calls[0];
        assert_eq!(call.tool, "graphcraft_create_visual");
        assert_eq!(call.args["kind"], "bar");
        assert_eq!(call.args["fields"]["category"][0], "Territory.Continent");
        assert_eq!(call.args["fields"]["values"][0], "Sales.Total Sales");
    }

    #[test]
    fn top_n_is_parsed() {
        let ws = Workspace::demo();
        let plan = plan(&ws, "top 5 products by revenue as a column chart", None).unwrap();
        assert_eq!(plan.calls[0].args["objects"]["sort"]["topN"], 5);
    }

    #[test]
    fn changes_the_selected_visual() {
        let ws = Workspace::demo();
        let plan = plan(&ws, "make it a donut", Some("v3")).unwrap();
        assert_eq!(plan.calls[0].tool, "graphcraft_set_visual_kind");
        assert_eq!(plan.calls[0].args["visual_id"], "v3");
    }

    #[test]
    fn format_only_instruction_targets_selection() {
        let ws = Workspace::demo();
        let plan = plan(&ws, "show data labels", Some("v4")).unwrap();
        assert_eq!(plan.calls[0].tool, "graphcraft_set_format");
        assert_eq!(plan.calls[0].args["objects"]["labels"]["show"], true);
    }

    #[test]
    fn unknown_request_explains_itself() {
        let ws = Workspace::demo();
        let err = plan(&ws, "why are sales down", None).unwrap_err();
        assert!(err.contains("MCP agent"));
    }
}
