//! The GraphCraft tool surface.
//!
//! One implementation serves three clients: the MCP server, the in-app agent
//! console and the local command planner. Tools validate their input, mutate
//! through `Workspace::apply` (so every change is undoable and attributed) and
//! return text for humans plus structured JSON for agents.

use crate::agent;
use crate::audit::audit_to_text;
use crate::dataset::{Dataset, FieldRef};
use crate::query::{Filter, InlineMeasure, MeasureRef, Query, dataview_to_text, execute};
use crate::raster;
use crate::suggest::{self, Intent};
use crate::value::Value;
use crate::visual::{Bound, Role, Visual, VisualKind, apply_objects, parse_bound, resolve_field};
use crate::workspace::Workspace;
use serde_json::{Value as J, json};
use std::path::PathBuf;

pub struct ToolDef {
    pub name: &'static str,
    pub title: &'static str,
    pub description: &'static str,
    pub input_schema: J,
}

#[derive(Debug, Default)]
pub struct ToolOutcome {
    pub text: String,
    pub structured: Option<J>,
    pub png: Option<Vec<u8>>,
    pub svg: Option<String>,
    /// Absolute paths of files written by this call.
    pub files: Vec<String>,
}

fn obj(props: J, required: &[&str]) -> J {
    json!({
        "type": "object",
        "properties": props,
        "required": required,
        "additionalProperties": true
    })
}

fn s(desc: &str) -> J {
    json!({ "type": "string", "description": desc })
}

pub fn tool_defs() -> Vec<ToolDef> {
    let field_list = || {
        json!({
            "type": "array",
            "items": { "type": "string" },
            "description": "Fields as \"Table.Column\", a measure name, or an aggregate such as Sum(Sales.Order Quantity)."
        })
    };
    let mut defs = vec![
        ToolDef {
            name: "graphcraft_get_workspace",
            title: "Get workspace",
            description: "Revision, theme, selection, dataset summary and every visual with its field wells. Call this first to orient.",
            input_schema: obj(json!({}), &[]),
        },
        ToolDef {
            name: "graphcraft_describe_dataset",
            title: "Describe dataset",
            description: "Tables, columns, types, formats, distinct sample values, row counts, relationships and measures.",
            input_schema: obj(
                json!({ "table": s("Optional table name to narrow the output") }),
                &[],
            ),
        },
        ToolDef {
            name: "graphcraft_query",
            title: "Run a query",
            description: "Aggregate the model: group by fields, compute measures, filter and sort. Returns the same DataView the visuals receive.",
            input_schema: obj(
                json!({
                    "group_by": field_list(),
                    "values": field_list(),
                    "filters": {
                        "type": "array",
                        "items": { "type": "object" },
                        "description": "Filters shaped like {\"op\":\"eq|in|gt|lt|between|contains\",\"field\":\"Table.Column\",\"value\":...}"
                    },
                    "top_n": { "type": "integer", "minimum": 1 },
                    "order_by": s("value_desc (default), value_asc, category_asc, category_desc, natural")
                }),
                &["values"],
            ),
        },
        ToolDef {
            name: "graphcraft_list_visuals",
            title: "List visuals",
            description: "Compact list of visuals: id, kind, title, rectangle, wells.",
            input_schema: obj(json!({}), &[]),
        },
        ToolDef {
            name: "graphcraft_get_visual",
            title: "Get visual",
            description: "One visual with its resolved DataView, format objects and layout summary.",
            input_schema: obj(json!({ "visual_id": s("Visual id") }), &["visual_id"]),
        },
        ToolDef {
            name: "graphcraft_create_visual",
            title: "Create visual",
            description: "Create a visual from field wells. Fields are validated against the model; a missing position is auto-placed without overlap.",
            input_schema: obj(
                json!({
                    "kind": s("column|bar|line|area|combo|scatter|pie|donut|treemap|waterfall|funnel|gauge|table|matrix|kpi|card|multi_row_card|slicer"),
                    "title": s("Title"),
                    "fields": {
                        "type": "object",
                        "description": "Wells: {category:[..], series:[..], values:[..], tooltip:[..], size:[..]}",
                        "additionalProperties": true
                    },
                    "objects": { "type": "object", "description": "Power BI shaped format objects" },
                    "x": { "type": "number" }, "y": { "type": "number" },
                    "w": { "type": "number" }, "h": { "type": "number" },
                    "note": s("Optional note stored with the visual")
                }),
                &["kind"],
            ),
        },
        ToolDef {
            name: "graphcraft_add_visual",
            title: "Add a visual",
            description: "Add an empty visual (column, table, text box, …) with no fields yet. Useful for text boxes and for building a layout before binding data.",
            input_schema: obj(
                json!({
                    "kind": s("column|bar|line|area|combo|scatter|pie|donut|treemap|waterfall|funnel|gauge|table|matrix|kpi|card|multi_row_card|slicer|text"),
                    "title": s("Title or text box content"),
                    "w": { "type": "number" }, "h": { "type": "number" }
                }),
                &["kind"],
            ),
        },
        ToolDef {
            name: "graphcraft_set_encoding",
            title: "Set field well",
            description: "Replace the fields in one well (category, series, values, tooltip, size).",
            input_schema: obj(
                json!({ "visual_id": s("Visual id"), "role": s("category|series|values|tooltip|size"), "fields": field_list() }),
                &["visual_id", "role", "fields"],
            ),
        },
        ToolDef {
            name: "graphcraft_set_format",
            title: "Set format",
            description: "Patch format objects (title, categoryAxis, valueAxis, labels, legend, dataColors, sort {mode,topN,others,byField}, stacking, numberFormat, plotArea, line).",
            input_schema: obj(
                json!({ "visual_id": s("Visual id"), "objects": { "type": "object" } }),
                &["visual_id", "objects"],
            ),
        },
        ToolDef {
            name: "graphcraft_set_visual_kind",
            title: "Change chart type",
            description: "Switch a visual to another chart type while keeping its wells.",
            input_schema: obj(
                json!({ "visual_id": s("Visual id"), "kind": s("Visual kind") }),
                &["visual_id", "kind"],
            ),
        },
        ToolDef {
            name: "graphcraft_move_visual",
            title: "Move or resize",
            description: "Set x/y/w/h in canvas coordinates.",
            input_schema: obj(
                json!({
                    "visual_id": s("Visual id"),
                    "x": { "type": "number" }, "y": { "type": "number" },
                    "w": { "type": "number" }, "h": { "type": "number" }
                }),
                &["visual_id"],
            ),
        },
        ToolDef {
            name: "graphcraft_delete_visual",
            title: "Delete visual",
            description: "Remove a visual. Undoable.",
            input_schema: obj(json!({ "visual_id": s("Visual id") }), &["visual_id"]),
        },
        ToolDef {
            name: "graphcraft_duplicate_visual",
            title: "Duplicate visual",
            description: "Copy a visual, offset it and keep the same wells.",
            input_schema: obj(json!({ "visual_id": s("Visual id") }), &["visual_id"]),
        },
        ToolDef {
            name: "graphcraft_auto_layout",
            title: "Auto layout",
            description: "Pack the visuals into a clean grid, biggest first.",
            input_schema: obj(json!({ "gap": { "type": "number" } }), &[]),
        },
        ToolDef {
            name: "graphcraft_suggest_visual",
            title: "Suggest a visual",
            description: "Recommend a chart type for a set of fields, with a rationale and alternatives. Intent: compare, trend, composition, distribution, relationship, detail.",
            input_schema: obj(
                json!({ "fields": field_list(), "intent": s("Optional intent") }),
                &["fields"],
            ),
        },
        ToolDef {
            name: "graphcraft_audit",
            title: "Audit dashboard",
            description: "Design review grounded in the data: too many slices, unreadable bars, truncated axes, duplicate visuals, overlaps, contrast.",
            input_schema: obj(
                json!({ "visual_id": s("Optional visual to scope the audit") }),
                &[],
            ),
        },
        ToolDef {
            name: "graphcraft_render",
            title: "Render",
            description: "Render the dashboard or one visual to PNG (returned as image content) or SVG. This is how an agent checks its own work.",
            input_schema: obj(
                json!({
                    "visual_id": s("Optional visual id; omit for the whole dashboard"),
                    "format": s("png (default) or svg"),
                    "scale": { "type": "number", "description": "Pixel scale, default 2" },
                    "width": { "type": "number" }, "height": { "type": "number" }
                }),
                &[],
            ),
        },
        ToolDef {
            name: "graphcraft_export",
            title: "Export",
            description: "Write a PNG, SVG or the project JSON to an absolute path.",
            input_schema: obj(
                json!({
                    "path": s("Absolute output path"),
                    "format": s("png|svg|json"),
                    "visual_id": s("Optional visual id"),
                    "scale": { "type": "number" }
                }),
                &["path"],
            ),
        },
        ToolDef {
            name: "graphcraft_set_theme",
            title: "Set theme",
            description: "Change the dashboard palette: powerbi, graphcraft, editorial, mono, vivid.",
            input_schema: obj(json!({ "theme": s("Palette name") }), &["theme"]),
        },
        ToolDef {
            name: "graphcraft_select",
            title: "Cross-filter",
            description: "Select a category on a visual. Other visuals receive highlights, exactly like Power BI's cross-highlighting.",
            input_schema: obj(
                json!({ "visual_id": s("Source visual id"), "category": s("Category value") }),
                &["visual_id", "category"],
            ),
        },
        ToolDef {
            name: "graphcraft_clear_selection",
            title: "Clear cross-filter",
            description: "Remove the active selection.",
            input_schema: obj(json!({}), &[]),
        },
        ToolDef {
            name: "graphcraft_set_visual_filter",
            title: "Filter a visual",
            description: "Replace the filter on one field of a visual with an IN list (Power BI's Filters on this visual).",
            input_schema: obj(
                json!({ "visual_id": s("Visual id"), "field": s("Table.Column"), "values": field_list() }),
                &["visual_id", "field", "values"],
            ),
        },
        ToolDef {
            name: "graphcraft_set_page_filter",
            title: "Filter the page",
            description: "Replace the page filter on one field; every visual on the page is queried with it.",
            input_schema: obj(
                json!({ "field": s("Table.Column"), "values": field_list() }),
                &["field", "values"],
            ),
        },
        ToolDef {
            name: "graphcraft_clear_filters",
            title: "Clear filters",
            description: "Clear page filters, a visual's filters, or both.",
            input_schema: obj(
                json!({ "scope": s("page|visual|all (default all)"), "visual_id": s("Required for scope=visual") }),
                &[],
            ),
        },
        ToolDef {
            name: "graphcraft_set_cross_filter",
            title: "Edit interactions",
            description: "Turn cross-filter highlighting on or off for the report.",
            input_schema: obj(json!({ "enabled": { "type": "boolean" } }), &["enabled"]),
        },
        ToolDef {
            name: "graphcraft_add_page",
            title: "Add page",
            description: "Add a report page and make it active.",
            input_schema: obj(json!({ "name": s("Page name") }), &["name"]),
        },
        ToolDef {
            name: "graphcraft_set_page",
            title: "Activate page",
            description: "Switch the active page by index.",
            input_schema: obj(
                json!({ "index": { "type": "integer", "minimum": 0 } }),
                &["index"],
            ),
        },
        ToolDef {
            name: "graphcraft_rename_page",
            title: "Rename page",
            description: "Rename a report page.",
            input_schema: obj(
                json!({ "index": { "type": "integer", "minimum": 0 }, "name": s("New name") }),
                &["index", "name"],
            ),
        },
        ToolDef {
            name: "graphcraft_delete_page",
            title: "Delete page",
            description: "Delete a report page (the last page cannot be removed).",
            input_schema: obj(
                json!({ "index": { "type": "integer", "minimum": 0 } }),
                &["index"],
            ),
        },
        ToolDef {
            name: "graphcraft_create_measure",
            title: "New measure",
            description: "Create a named measure from a column and an aggregation, then expose it in the field list.",
            input_schema: obj(
                json!({
                    "name": s("Measure name, e.g. Total Margin"),
                    "table": s("Home table"),
                    "column": s("Table.Column of the numeric column"),
                    "agg": s("sum|avg|min|max|count|count_distinct|median"),
                    "format": s("Optional format string")
                }),
                &["name", "table", "column"],
            ),
        },
        ToolDef {
            name: "graphcraft_history",
            title: "Action history",
            description: "Recent changes with actor, tool, summary and rationale. Provenance for every agent edit.",
            input_schema: obj(json!({ "limit": { "type": "integer", "minimum": 1 } }), &[]),
        },
        ToolDef {
            name: "graphcraft_undo",
            title: "Undo",
            description: "Undo the last change.",
            input_schema: obj(json!({}), &[]),
        },
        ToolDef {
            name: "graphcraft_redo",
            title: "Redo",
            description: "Redo the last undone change.",
            input_schema: obj(json!({}), &[]),
        },
        ToolDef {
            name: "graphcraft_load_csv",
            title: "Load CSV",
            description: "Load a CSV as a new dataset with inferred types and make it active.",
            input_schema: obj(
                json!({ "path": s("Absolute CSV path"), "name": s("Dataset name") }),
                &["path"],
            ),
        },
        ToolDef {
            name: "graphcraft_save",
            title: "Save project",
            description: "Save the workspace (data, dashboard, history) as JSON.",
            input_schema: obj(json!({ "path": s("Absolute path") }), &["path"]),
        },
        ToolDef {
            name: "graphcraft_open",
            title: "Open project",
            description: "Open a workspace JSON file, replacing the current one.",
            input_schema: obj(json!({ "path": s("Absolute path") }), &["path"]),
        },
        ToolDef {
            name: "graphcraft_plan",
            title: "Local plan",
            description: "Turn a short instruction into tool calls with the deterministic local planner (no model needed).",
            input_schema: obj(
                json!({ "instruction": s("e.g. revenue by continent as a bar chart"), "visual_id": s("Optional selection context") }),
                &["instruction"],
            ),
        },
    ];
    defs.extend(model_tools::defs());
    defs
}

mod model_tools;

fn arg_str(args: &J, key: &str) -> Result<String, String> {
    args.get(key)
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
        .ok_or_else(|| format!("missing required string argument '{key}'"))
}

fn arg_f32(args: &J, key: &str) -> Option<f32> {
    args.get(key).and_then(|v| v.as_f64()).map(|v| v as f32)
}

fn visual_id(ws: &Workspace, args: &J) -> Result<String, String> {
    let id = arg_str(args, "visual_id")?;
    if id == "@last" {
        return ws
            .dashboard
            .visuals
            .last()
            .map(|v| v.id.clone())
            .ok_or("there are no visuals yet".into());
    }
    if ws.dashboard.get(&id).is_none() {
        return Err(format!(
            "no visual {id:?}; call graphcraft_list_visuals for ids"
        ));
    }
    Ok(id)
}

fn requested_fields(args: &J) -> Vec<String> {
    let mut out = Vec::new();
    let Some(fields) = args.get("fields") else {
        return out;
    };
    match fields {
        J::Array(a) => {
            for v in a {
                if let Some(s) = v.as_str() {
                    out.push(s.to_string());
                }
            }
        }
        J::Object(o) => {
            // {category:[..], values:[..]}
            let mut keys: Vec<&String> = o.keys().collect();
            keys.sort();
            for k in keys {
                if let J::Array(a) = &o[k] {
                    for v in a {
                        if let Some(s) = v.as_str() {
                            out.push(s.to_string());
                        }
                    }
                } else if let Some(s) = o[k].as_str() {
                    out.push(s.to_string());
                }
            }
        }
        J::String(s) => out.push(s.clone()),
        _ => {}
    }
    out
}

pub fn call(ws: &mut Workspace, tool: &str, args: &J, actor: &str) -> Result<ToolOutcome, String> {
    match tool {
        "graphcraft_get_workspace" => Ok(get_workspace(ws)),
        "graphcraft_describe_dataset" => Ok(describe_dataset(ws, args)),
        "graphcraft_query" => query_tool(ws, args),
        "graphcraft_list_visuals" => Ok(list_visuals(ws)),
        "graphcraft_get_visual" => get_visual(ws, args),
        "graphcraft_create_visual" => create_visual(ws, args, actor),
        "graphcraft_add_visual" => add_blank_visual(ws, args, actor),
        "graphcraft_set_encoding" => set_encoding(ws, args, actor),
        "graphcraft_set_format" => set_format(ws, args, actor),
        "graphcraft_set_visual_kind" => set_kind(ws, args, actor),
        "graphcraft_move_visual" => move_visual(ws, args, actor),
        "graphcraft_delete_visual" => delete_visual(ws, args, actor),
        "graphcraft_duplicate_visual" => duplicate_visual(ws, args, actor),
        "graphcraft_auto_layout" => auto_layout(ws, args, actor),
        "graphcraft_suggest_visual" => suggest_tool(ws, args),
        "graphcraft_audit" => audit_tool(ws, args),
        "graphcraft_render" => render_tool(ws, args),
        "graphcraft_export" => export_tool(ws, args),
        "graphcraft_set_theme" => set_theme(ws, args, actor),
        "graphcraft_select" => select_tool(ws, args, actor),
        "graphcraft_set_visual_filter" => set_visual_filter(ws, args, actor),
        "graphcraft_set_page_filter" => set_page_filter(ws, args, actor),
        "graphcraft_clear_filters" => clear_filters(ws, args, actor),
        "graphcraft_set_cross_filter" => set_cross_filter(ws, args, actor),
        "graphcraft_add_page" => add_page(ws, args, actor),
        "graphcraft_set_page" => set_page(ws, args, actor),
        "graphcraft_rename_page" => rename_page(ws, args, actor),
        "graphcraft_delete_page" => delete_page(ws, args, actor),
        "graphcraft_create_measure" => create_measure(ws, args, actor),
        "graphcraft_clear_selection" => {
            ws.set_selection(None);
            Ok(ToolOutcome {
                text: "Selection cleared.".into(),
                structured: Some(json!({ "selection": null, "revision": ws.revision })),
                ..Default::default()
            })
        }
        "graphcraft_history" => {
            let limit = args.get("limit").and_then(|v| v.as_u64()).unwrap_or(30) as usize;
            let items: Vec<J> = ws
                .actions
                .iter()
                .rev()
                .take(limit)
                .map(|a| serde_json::to_value(a).unwrap_or(J::Null))
                .collect();
            Ok(ToolOutcome {
                text: ws
                    .actions
                    .iter()
                    .rev()
                    .take(limit)
                    .map(|a| format!("#{} {} · {} · {}", a.seq, a.actor_name, a.tool, a.summary))
                    .collect::<Vec<_>>()
                    .join("\n"),
                structured: Some(json!({ "actions": items, "revision": ws.revision })),
                ..Default::default()
            })
        }
        "graphcraft_undo" => {
            let msg = ws.undo()?;
            Ok(ToolOutcome {
                text: msg,
                structured: Some(json!({ "revision": ws.revision })),
                ..Default::default()
            })
        }
        "graphcraft_redo" => {
            let msg = ws.redo()?;
            Ok(ToolOutcome {
                text: msg,
                structured: Some(json!({ "revision": ws.revision })),
                ..Default::default()
            })
        }
        "graphcraft_load_csv" => load_csv(ws, args, actor),
        "graphcraft_save" => {
            let path = PathBuf::from(arg_str(args, "path")?);
            ws.save(&path)?;
            Ok(ToolOutcome {
                text: format!("Saved {}", path.display()),
                structured: Some(json!({ "path": path })),
                files: vec![path.to_string_lossy().to_string()],
                ..Default::default()
            })
        }
        "graphcraft_open" => {
            let path = PathBuf::from(arg_str(args, "path")?);
            let loaded = Workspace::load(&path)?;
            *ws = loaded;
            Ok(get_workspace(ws))
        }
        "graphcraft_plan" => {
            let instruction = arg_str(args, "instruction")?;
            let selected = args.get("visual_id").and_then(|v| v.as_str());
            let plan = agent::plan(ws, &instruction, selected)?;
            let mut notes = Vec::new();
            for call in &plan.calls {
                match call_tool_checked(ws, &call.tool, &call.args, "agent") {
                    Ok(o) => notes.push(o.text),
                    Err(e) => notes.push(format!("{} failed: {e}", call.tool)),
                }
            }
            Ok(ToolOutcome {
                text: format!("{}\n{}", plan.message, notes.join("\n")),
                structured: Some(json!({ "plan": plan, "results": notes })),
                ..Default::default()
            })
        }
        other => model_tools::call(ws, other, args, actor)
            .unwrap_or_else(|| Err(format!("unknown tool {other:?}"))),
    }
}

fn call_tool_checked(
    ws: &mut Workspace,
    tool: &str,
    args: &J,
    actor: &str,
) -> Result<ToolOutcome, String> {
    call(ws, tool, args, actor)
}

// ---------------------------------------------------------------------------

fn get_workspace(ws: &Workspace) -> ToolOutcome {
    let ds = ws.ds();
    let visuals: Vec<J> = ws
        .dashboard
        .visuals
        .iter()
        .map(|v| {
            json!({
                "id": v.id,
                "kind": v.kind.slug(),
                "title": v.title,
                "x": v.x, "y": v.y, "w": v.w, "h": v.h,
                "wells": v.bindings.iter().map(|b| json!({
                    "role": b.role.label(),
                    "field": b.bound.query_ref(),
                    "display": b.bound.display(),
                })).collect::<Vec<_>>(),
            })
        })
        .collect();
    let structured = json!({
        "name": ws.name,
        "revision": ws.revision,
        "theme": ws.dashboard.theme,
        "canvas": { "width": ws.dashboard.canvas_width, "height": ws.dashboard.canvas_height },
        "dataset": {
            "name": ds.name,
            "tables": ds.tables.iter().map(|t| json!({"name": t.name, "rows": t.rows.len(), "columns": t.columns.len()})).collect::<Vec<_>>(),
            "measures": ds.measures.iter().map(|m| m.name.clone()).collect::<Vec<_>>(),
            "relationships": ds.relationships.len(),
        },
        "selection": ws.dashboard.selection,
        "page_filters": ws.dashboard.filters,
        "cross_filter_enabled": ws.dashboard.cross_filter_enabled,
        "pages": ws.dashboard.items.iter().enumerate().map(|(i, p)| json!({
            "index": i,
            "name": p.name,
            "active": i == ws.dashboard.active,
            "visuals": p.visuals.len(),
        })).collect::<Vec<_>>(),
        "active_page": ws.dashboard.active,
        "visuals": visuals,
        "palettes": crate::theme::palette_names(),
    });
    let text = format!(
        "{} · revision {}\nDataset: {} ({} rows, {} measures)\nPage {} of {}: \"{}\" · {} visuals: {}\nTheme: {}\nNext: graphcraft_describe_dataset, graphcraft_audit, graphcraft_render",
        ws.name,
        ws.revision,
        ds.name,
        ds.row_count(),
        ds.measures.len(),
        ws.dashboard.active + 1,
        ws.dashboard.items.len(),
        ws.dashboard.name,
        ws.dashboard.visuals.len(),
        ws.dashboard
            .visuals
            .iter()
            .map(|v| format!("{} ({})", v.title, v.id))
            .collect::<Vec<_>>()
            .join(", "),
        ws.dashboard.theme
    );
    ToolOutcome {
        text,
        structured: Some(structured),
        ..Default::default()
    }
}

fn describe_dataset(ws: &Workspace, args: &J) -> ToolOutcome {
    let ds = ws.ds();
    let only = args.get("table").and_then(|v| v.as_str());
    let mut text = String::new();
    for t in &ds.tables {
        if let Some(name) = only {
            if !t.name.eq_ignore_ascii_case(name) {
                continue;
            }
        }
        text.push_str(&format!(
            "\n{} ({} rows){}\n",
            t.name,
            t.rows.len(),
            if t.date_column.is_some() { " · date table" } else { "" }
        ));
        for c in &t.columns {
            if c.hidden {
                continue;
            }
            let samples = t.distinct_values(&c.name, 4);
            text.push_str(&format!(
                "  {}.{} : {}{}{}{}\n",
                t.name,
                c.name,
                c.data_type.label(),
                c.expression
                    .as_ref()
                    .map(|e| format!(" · calculated = {e}"))
                    .unwrap_or_default(),
                c.format
                    .as_ref()
                    .map(|f| format!(" · format {f}"))
                    .unwrap_or_default(),
                if samples.is_empty() {
                    String::new()
                } else {
                    format!(" · e.g. {}", samples.join(", "))
                }
            ));
        }
        for (i, s) in t.steps.iter().enumerate() {
            text.push_str(&format!("  step {i}: {} ({})\n", s.describe(), s.m_function()));
        }
    }
    if !ds.relationships.is_empty() {
        let idx = ds.index();
        text.push_str("\nRelationships\n");
        for (i, r) in ds.relationships.iter().enumerate() {
            let card = idx
                .rel_for_source(i)
                .map(|x| x.cardinality.label().to_string())
                .unwrap_or_else(|| {
                    if r.active { "not used: many-to-many".into() } else { "inactive".into() }
                });
            text.push_str(&format!("  [{i}] {} · {card}\n", r.describe()));
        }
    }
    if !ds.measures.is_empty() {
        text.push_str("\nMeasures\n");
        for m in &ds.measures {
            text.push_str(&format!(
                "  {} = {} · {}{}\n",
                m.name,
                m.expr.to_dax(),
                m.description.clone().unwrap_or_else(|| "measure".into()),
                m.format
                    .as_ref()
                    .map(|f| format!(" · format {f}"))
                    .unwrap_or_default()
            ));
        }
    }
    let structured = json!({
        "dataset": ds.name,
        "tables": ds.tables.iter().map(|t| json!({
            "name": t.name,
            "rows": t.rows.len(),
            "columns": t.columns.iter().map(|c| json!({
                "name": c.name,
                "ref": format!("{}.{}", t.name, c.name),
                "type": c.data_type.label(),
                "format": c.format,
                "description": c.description,
                "expression": c.expression,
                "samples": t.distinct_values(&c.name, 5),
            })).collect::<Vec<_>>(),
            "steps": t.steps,
            "date_table": t.date_column.is_some(),
        })).collect::<Vec<_>>(),
        "measures": ds.measures,
        "relationships": ds.relationships,
    });
    ToolOutcome {
        text: format!("Dataset {}{}", ds.name, text),
        structured: Some(structured),
        ..Default::default()
    }
}

fn parse_measure(spec: &str, ds: &Dataset) -> Result<MeasureRef, String> {
    match parse_bound(spec, Role::Values, ds)? {
        Bound::Measure { measure } => Ok(measure),
        Bound::Field { field } => {
            let col = ds.column(&field).ok_or("unknown field")?;
            Ok(MeasureRef::Inline(InlineMeasure {
                field,
                agg: if col.data_type.is_numeric() {
                    crate::query::Agg::Sum
                } else {
                    crate::query::Agg::Count
                },
                format: col.format.clone(),
            }))
        }
    }
}

fn query_tool(ws: &Workspace, args: &J) -> Result<ToolOutcome, String> {
    let ds = ws.ds();
    let mut group_by = Vec::new();
    if let Some(arr) = args.get("group_by").and_then(|v| v.as_array()) {
        for g in arr {
            if let Some(s) = g.as_str() {
                group_by.push(resolve_field(s, ds)?);
            }
        }
    }
    let mut values = Vec::new();
    for v in
        requested_fields(&json!({ "fields": args.get("values").cloned().unwrap_or(json!([])) }))
    {
        values.push(parse_measure(&v, ds)?);
    }
    if values.is_empty() {
        return Err("provide at least one value (measure or numeric field)".into());
    }
    let mut filters = Vec::new();
    if let Some(arr) = args.get("filters").and_then(|v| v.as_array()) {
        for f in arr {
            filters.push(parse_filter(f, ds)?);
        }
    }
    let order_by = args
        .get("order_by")
        .and_then(|v| v.as_str())
        .unwrap_or("value_desc");
    let order = match order_by {
        "value_asc" => Some(crate::query::OrderBy::Measure {
            index: 0,
            dir: crate::query::SortDir::Asc,
        }),
        "category_asc" => Some(crate::query::OrderBy::Category {
            index: 0,
            dir: crate::query::SortDir::Asc,
        }),
        "category_desc" => Some(crate::query::OrderBy::Category {
            index: 0,
            dir: crate::query::SortDir::Desc,
        }),
        "natural" => None,
        _ => Some(crate::query::OrderBy::Measure {
            index: 0,
            dir: crate::query::SortDir::Desc,
        }),
    };
    let q = Query {
        group_by,
        values,
        filters,
        order_by: order,
        top_n: args
            .get("top_n")
            .and_then(|v| v.as_u64())
            .map(|v| v as usize),
        others: args
            .get("others")
            .and_then(|v| v.as_bool())
            .unwrap_or(false),
    };
    let dv = execute(ds, &q, None)?;
    Ok(ToolOutcome {
        text: dataview_to_text(&dv, 60),
        structured: Some(serde_json::to_value(&dv).map_err(|e| e.to_string())?),
        ..Default::default()
    })
}

fn parse_filter(v: &J, ds: &Dataset) -> Result<Filter, String> {
    let op = v.get("op").and_then(|x| x.as_str()).unwrap_or("eq");
    let field = resolve_field(
        v.get("field")
            .and_then(|x| x.as_str())
            .ok_or("filter needs a field")?,
        ds,
    )?;
    let value = v.get("value").cloned().unwrap_or(J::Null);
    let to_value = |j: &J| -> Value {
        if let Some(s) = j.as_str() {
            Value::Text(s.to_string())
        } else if let Some(n) = j.as_f64() {
            Value::Number(n)
        } else if let Some(b) = j.as_bool() {
            Value::Bool(b)
        } else {
            Value::Null
        }
    };
    Ok(match op {
        "eq" => Filter::Eq {
            field,
            value: to_value(&value),
        },
        "in" => Filter::In {
            field,
            values: value
                .as_array()
                .map(|a| a.iter().map(to_value).collect())
                .unwrap_or_default(),
        },
        "gt" => Filter::Gt {
            field,
            value: value.as_f64().ok_or("gt needs a number")?,
        },
        "lt" => Filter::Lt {
            field,
            value: value.as_f64().ok_or("lt needs a number")?,
        },
        "between" => Filter::Between {
            field,
            min: v
                .get("min")
                .and_then(|x| x.as_f64())
                .ok_or("between needs min")?,
            max: v
                .get("max")
                .and_then(|x| x.as_f64())
                .ok_or("between needs max")?,
        },
        "contains" => Filter::Contains {
            field,
            text: value.as_str().unwrap_or("").to_string(),
        },
        "not_null" => Filter::NotNull { field },
        other => return Err(format!("unknown filter op {other:?}")),
    })
}

fn list_visuals(ws: &Workspace) -> ToolOutcome {
    let text = ws
        .dashboard
        .visuals
        .iter()
        .map(|v| {
            format!(
                "{}  {:<8} {:<26} {:.0},{:.0} {:.0}x{:.0}  {}",
                v.id,
                v.kind.slug(),
                v.title,
                v.x,
                v.y,
                v.w,
                v.h,
                v.bindings
                    .iter()
                    .map(|b| format!("{}={}", b.role.label(), b.bound.display()))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    ToolOutcome {
        text: if text.is_empty() {
            "No visuals.".into()
        } else {
            text
        },
        structured: Some(json!({
            "visuals": ws.dashboard.visuals,
            "revision": ws.revision,
        })),
        ..Default::default()
    }
}

fn get_visual(ws: &Workspace, args: &J) -> Result<ToolOutcome, String> {
    let id = visual_id(ws, args)?;
    let v = ws.dashboard.get(&id).unwrap().clone();
    let dv = v
        .data_view(ws.ds(), ws.dashboard.selection.as_ref())
        .map_err(|e| format!("query failed: {e}"))?;
    let text = format!(
        "{} · {}\n{}\n\n{}\nformat: {}",
        v.title,
        v.kind.label(),
        v.describe(),
        dataview_to_text(&dv, 25),
        serde_json::to_string_pretty(&v.format).unwrap_or_default()
    );
    Ok(ToolOutcome {
        text,
        structured: Some(json!({
            "visual": v,
            "dataView": dv,
        })),
        ..Default::default()
    })
}

fn create_visual(ws: &mut Workspace, args: &J, actor: &str) -> Result<ToolOutcome, String> {
    let kind = VisualKind::parse(&arg_str(args, "kind")?)
        .ok_or_else(|| format!("unknown visual kind {:?}", args.get("kind")))?;
    let title = args
        .get("title")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    let fields = args.get("fields").cloned().unwrap_or(json!({}));
    let objects = args.get("objects").cloned().unwrap_or(json!({}));
    let ds = ws.ds().clone();

    // Resolve wells before mutating, so a bad tool call changes nothing.
    let mut bindings = Vec::new();
    if let Some(o) = fields.as_object() {
        for (role_name, list) in o {
            let role = Role::parse(role_name).ok_or_else(|| {
                format!("unknown well {role_name:?}; use category, series, values, tooltip, size")
            })?;
            let arr: Vec<String> = match list {
                J::Array(a) => a
                    .iter()
                    .filter_map(|v| v.as_str().map(|s| s.to_string()))
                    .collect(),
                J::String(s) => vec![s.clone()],
                _ => return Err(format!("well {role_name} must be a list of fields")),
            };
            for spec in arr {
                bindings.push(crate::visual::Binding {
                    role,
                    bound: parse_bound(&spec, role, &ds)?,
                });
            }
        }
    }
    if bindings.is_empty() {
        return Err("provide at least one field in `fields`".into());
    }
    if !bindings.iter().any(|b| b.role == Role::Values) && !kind.values_optional() {
        if let Some(first) = bindings.iter().position(|b| b.role == Role::Category) {
            if let Bound::Field { field } = bindings[first].bound.clone() {
                bindings.push(crate::visual::Binding {
                    role: Role::Values,
                    bound: Bound::Measure {
                        measure: MeasureRef::Inline(InlineMeasure {
                            field,
                            agg: crate::query::Agg::Count,
                            format: Some("#,0".into()),
                        }),
                    },
                });
            }
        }
    }

    // Validate the query up front.
    let probe = Visual {
        id: "__probe".into(),
        kind,
        title: title.clone().unwrap_or_else(|| kind.label().into()),
        bindings: bindings.clone(),
        format: Default::default(),
        x: 0.0,
        y: 0.0,
        w: 400.0,
        h: 300.0,
        note: None,
        filters: vec![],
    };
    probe
        .data_view(&ds, None)
        .map_err(|e| format!("those fields cannot be plotted: {e}"))?;

    let (x, y, w, h) = if args.get("x").is_some() && args.get("y").is_some() {
        (
            arg_f32(args, "x").unwrap_or(16.0),
            arg_f32(args, "y").unwrap_or(16.0),
            arg_f32(args, "w").unwrap_or(420.0),
            arg_f32(args, "h").unwrap_or(280.0),
        )
    } else {
        let w = arg_f32(args, "w").unwrap_or(420.0);
        let h = arg_f32(args, "h").unwrap_or(280.0);
        let (x, y) = ws.dashboard.free_rect(w, h);
        // Grow the canvas instead of letting the new visual fall off it.
        if y + h + 16.0 > ws.dashboard.canvas_height {
            ws.dashboard.canvas_height = y + h + 16.0;
        }
        (x, y, w, h)
    };

    let mut format = crate::visual::Format::default();
    // Lines and scatter plots follow the model order; ranking charts sort by value.
    if matches!(
        kind,
        VisualKind::Line | VisualKind::Area | VisualKind::Scatter
    ) {
        format.sort = crate::visual::SortMode::Natural;
    }
    if kind == VisualKind::Table {
        format.sort = crate::visual::SortMode::Natural;
    }
    let changed = apply_objects(&mut format, &objects)?;
    let title_text = title.unwrap_or_else(|| default_title(&probe));
    let note = args
        .get("note")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    let mut created = Visual {
        id: String::new(),
        kind,
        title: title_text,
        bindings,
        format,
        x,
        y,
        w,
        h,
        note,
        filters: vec![],
    };
    let mut new_id = String::new();
    ws.apply(
        actor,
        "graphcraft_create_visual",
        format!("Created {} \"{}\"", kind.label(), created.title),
        args.get("note")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string()),
        |w| {
            new_id = w.dashboard.new_id();
            created.id = new_id.clone();
            w.dashboard.visuals.push(created.clone());
            Ok(())
        },
    )?;
    let dv = ws
        .dashboard
        .get(&new_id)
        .unwrap()
        .data_view(ws.ds(), None)
        .map_err(|e| e.to_string())?;
    Ok(ToolOutcome {
        text: format!(
            "Created {} {} at {:.0},{:.0} ({:.0}x{:.0}).{} fields: {}.\n{}",
            kind.label(),
            new_id,
            x,
            y,
            w,
            h,
            if changed.is_empty() {
                String::new()
            } else {
                format!(" Format set: {}.", changed.join(", "))
            },
            dv.columns.len(),
            dataview_to_text(&dv, 8)
        ),
        structured: Some(json!({
            "visual_id": new_id,
            "visual": ws.dashboard.get(&new_id),
            "dataView": dv,
            "revision": ws.revision,
        })),
        ..Default::default()
    })
}

fn add_blank_visual(ws: &mut Workspace, args: &J, actor: &str) -> Result<ToolOutcome, String> {
    let kind = VisualKind::parse(&arg_str(args, "kind")?)
        .ok_or_else(|| format!("unknown visual kind {:?}", args.get("kind")))?;
    let title = args
        .get("title")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
        .unwrap_or_else(|| match kind {
            VisualKind::Text => "Add your text here".into(),
            _ => "New visual".into(),
        });
    let w = arg_f32(args, "w").unwrap_or(if kind == VisualKind::Text {
        320.0
    } else {
        420.0
    });
    let h = arg_f32(args, "h").unwrap_or(if kind == VisualKind::Text {
        120.0
    } else {
        280.0
    });
    let mut new_id = String::new();
    let summary = format!("Added {}", kind.label());
    ws.apply(
        actor,
        "graphcraft_add_visual",
        summary.clone(),
        None,
        |w2| {
            let (x, y) = w2.dashboard.free_rect(w, h);
            if y + h + 16.0 > w2.dashboard.canvas_height {
                w2.dashboard.canvas_height = y + h + 16.0;
            }
            let id = w2.dashboard.new_id();
            let mut format = crate::visual::Format::default();
            if kind == VisualKind::Text {
                format.show_title = false;
                format.show_background = false;
                format.title_size = 24.0;
            }
            w2.dashboard.visuals.push(Visual {
                id: id.clone(),
                kind,
                title: title.clone(),
                bindings: vec![],
                format,
                x,
                y,
                w,
                h,
                note: None,
                filters: vec![],
            });
            new_id = id;
            Ok(())
        },
    )?;
    Ok(ToolOutcome {
        text: format!("{summary} ({new_id}). Add fields to it from the field list."),
        structured: Some(json!({
            "visual_id": new_id,
            "visual": ws.dashboard.get(&new_id),
            "revision": ws.revision
        })),
        ..Default::default()
    })
}

fn default_title(v: &Visual) -> String {
    let value = v
        .bindings_of(Role::Values)
        .map(|b| b.bound.display())
        .collect::<Vec<_>>()
        .join(", ");
    let cat = v
        .bindings_of(Role::Category)
        .map(|b| b.bound.display())
        .collect::<Vec<_>>()
        .join(", ");
    match (value.is_empty(), cat.is_empty()) {
        (false, false) => format!("{value} by {cat}"),
        (false, true) => value,
        (true, false) => cat,
        (true, true) => v.kind.label().into(),
    }
}

fn set_encoding(ws: &mut Workspace, args: &J, actor: &str) -> Result<ToolOutcome, String> {
    let id = visual_id(ws, args)?;
    let role = Role::parse(&arg_str(args, "role")?)
        .ok_or_else(|| "role must be category, series, values, tooltip or size".to_string())?;
    let specs = requested_fields(args);
    let ds = ws.ds().clone();
    let ds_for_check = ds.clone();
    let mut new_bindings = Vec::new();
    for spec in &specs {
        new_bindings.push(crate::visual::Binding {
            role,
            bound: parse_bound(spec, role, &ds)?,
        });
    }
    let summary = format!(
        "Set {} to {}",
        role.label(),
        if specs.is_empty() {
            "(empty)".to_string()
        } else {
            specs.join(", ")
        }
    );
    ws.apply(
        actor,
        "graphcraft_set_encoding",
        summary.clone(),
        None,
        |w| {
            if let Some(v) = w.dashboard.get_mut(&id) {
                v.bindings.retain(|b| b.role != role);
                v.bindings.extend(new_bindings.clone());
                v.data_view(&ds_for_check, None)
                    .map_err(|e| e.to_string())?;
                Ok(())
            } else {
                Err(format!("no visual {id}"))
            }
        },
    )?;
    Ok(ToolOutcome {
        text: summary,
        structured: Some(json!({
            "visual": ws.dashboard.get(&id),
            "revision": ws.revision,
        })),
        ..Default::default()
    })
}

fn set_format(ws: &mut Workspace, args: &J, actor: &str) -> Result<ToolOutcome, String> {
    let id = visual_id(ws, args)?;
    let objects = args.get("objects").cloned().unwrap_or(json!({}));
    let mut changed = Vec::new();
    ws.apply(
        actor,
        "graphcraft_set_format",
        "Updated formatting",
        None,
        |w| {
            let v = w.dashboard.get_mut(&id).ok_or("visual disappeared")?;
            changed = apply_objects(&mut v.format, &objects)?;
            Ok(())
        },
    )?;
    Ok(ToolOutcome {
        text: format!("{}: {}", id, changed.join(", ")),
        structured: Some(json!({
            "visual_id": id,
            "changed": changed,
            "format": ws.dashboard.get(&id).map(|v| v.format.clone()),
            "revision": ws.revision,
        })),
        ..Default::default()
    })
}

fn set_kind(ws: &mut Workspace, args: &J, actor: &str) -> Result<ToolOutcome, String> {
    let id = visual_id(ws, args)?;
    let kind = VisualKind::parse(&arg_str(args, "kind")?)
        .ok_or_else(|| format!("unknown kind {:?}", args.get("kind")))?;
    let ds = ws.ds().clone();
    ws.apply(
        actor,
        "graphcraft_set_visual_kind",
        format!("Changed {id} to {}", kind.label()),
        None,
        |w| {
            let v = w.dashboard.get_mut(&id).ok_or("visual disappeared")?;
            let old = v.kind;
            v.kind = kind;
            if let Err(e) = v.data_view(&ds, None) {
                v.kind = old;
                return Err(format!("{} cannot plot these fields: {e}", kind.label()));
            }
            Ok(())
        },
    )?;
    Ok(ToolOutcome {
        text: format!("{id} is now a {}", kind.label()),
        structured: Some(json!({ "visual_id": id, "kind": kind.slug(), "revision": ws.revision })),
        ..Default::default()
    })
}

fn move_visual(ws: &mut Workspace, args: &J, actor: &str) -> Result<ToolOutcome, String> {
    let id = visual_id(ws, args)?;
    let x = arg_f32(args, "x");
    let y = arg_f32(args, "y");
    let w = arg_f32(args, "w");
    let h = arg_f32(args, "h");
    ws.apply(
        actor,
        "graphcraft_move_visual",
        format!("Moved {id}"),
        None,
        |ws| {
            let v = ws.dashboard.get_mut(&id).ok_or("visual disappeared")?;
            if let Some(v2) = x {
                v.x = v2;
            }
            if let Some(v2) = y {
                v.y = v2;
            }
            if let Some(v2) = w {
                v.w = v2.max(120.0);
            }
            if let Some(v2) = h {
                v.h = v2.max(90.0);
            }
            Ok(())
        },
    )?;
    let v = ws.dashboard.get(&id).unwrap();
    Ok(ToolOutcome {
        text: format!("{id} at {:.0},{:.0} {:.0}x{:.0}", v.x, v.y, v.w, v.h),
        structured: Some(json!({ "visual": v, "revision": ws.revision })),
        ..Default::default()
    })
}

fn delete_visual(ws: &mut Workspace, args: &J, actor: &str) -> Result<ToolOutcome, String> {
    let id = visual_id(ws, args)?;
    let title = ws
        .dashboard
        .get(&id)
        .map(|v| v.title.clone())
        .unwrap_or_default();
    ws.apply(
        actor,
        "graphcraft_delete_visual",
        format!("Deleted \"{title}\""),
        None,
        |w| {
            w.dashboard.visuals.retain(|v| v.id != id);
            if w.dashboard
                .selection
                .as_ref()
                .map(|s| s.source_visual == id)
                .unwrap_or(false)
            {
                w.dashboard.selection = None;
            }
            Ok(())
        },
    )?;
    Ok(ToolOutcome {
        text: format!("Deleted {id} ({title})"),
        structured: Some(json!({ "deleted": id, "revision": ws.revision })),
        ..Default::default()
    })
}

fn duplicate_visual(ws: &mut Workspace, args: &J, actor: &str) -> Result<ToolOutcome, String> {
    let id = visual_id(ws, args)?;
    let mut new_id = String::new();
    ws.apply(
        actor,
        "graphcraft_duplicate_visual",
        format!("Duplicated {id}"),
        None,
        |w| {
            let src = w.dashboard.get(&id).cloned().ok_or("visual disappeared")?;
            let mut copy = src;
            copy.id = w.dashboard.new_id();
            copy.x += 24.0;
            copy.y += 24.0;
            new_id = copy.id.clone();
            w.dashboard.visuals.push(copy);
            Ok(())
        },
    )?;
    Ok(ToolOutcome {
        text: format!("Duplicated {id} as {new_id}"),
        structured: Some(json!({ "visual_id": new_id, "revision": ws.revision })),
        ..Default::default()
    })
}

fn auto_layout(ws: &mut Workspace, args: &J, actor: &str) -> Result<ToolOutcome, String> {
    let gap = arg_f32(args, "gap").unwrap_or(16.0);
    ws.apply(
        actor,
        "graphcraft_auto_layout",
        "Packed visuals into a grid",
        None,
        |w| {
            let canvas_w = w.dashboard.canvas_width;
            let mut x = gap;
            let mut y = gap;
            let mut row_h = 0.0f32;
            let mut max_w = 0.0f32;
            for v in w.dashboard.visuals.iter_mut() {
                max_w = max_w.max(v.w);
                if x + v.w > canvas_w - gap && x > gap {
                    x = gap;
                    y += row_h + gap;
                    row_h = 0.0;
                }
                v.x = x;
                v.y = y;
                x += v.w + gap;
                row_h = row_h.max(v.h);
            }
            let bottom = y + row_h + gap;
            if bottom > w.dashboard.canvas_height {
                w.dashboard.canvas_height = bottom;
            }
            Ok(())
        },
    )?;
    Ok(ToolOutcome {
        text: format!("Layout packed ({} visuals).", ws.dashboard.visuals.len()),
        structured: Some(json!({ "revision": ws.revision, "visuals": ws.dashboard.visuals })),
        ..Default::default()
    })
}

fn suggest_tool(ws: &Workspace, args: &J) -> Result<ToolOutcome, String> {
    let ds = ws.ds();
    let mut bounds = Vec::new();
    for spec in requested_fields(args) {
        let bound = if ds.measure(&spec).is_some() {
            parse_bound(&spec, Role::Values, ds)?
        } else {
            parse_bound(&spec, Role::Category, ds)?
        };
        bounds.push(bound);
    }
    let intent = args
        .get("intent")
        .and_then(|v| v.as_str())
        .and_then(Intent::parse);
    let s = suggest::suggest(ds, &bounds, intent)?;
    let text = format!(
        "{} — {}\nWells: {}\nAlternatives: {}{}",
        s.kind.label(),
        s.rationale,
        s.bindings
            .iter()
            .map(|b| format!("{}={}", b.role.label(), b.bound.display()))
            .collect::<Vec<_>>()
            .join(", "),
        s.alternatives.join(", "),
        if s.warnings.is_empty() {
            String::new()
        } else {
            format!("\nWarnings: {}", s.warnings.join("; "))
        }
    );
    Ok(ToolOutcome {
        text,
        structured: Some(serde_json::to_value(&s).map_err(|e| e.to_string())?),
        ..Default::default()
    })
}

fn audit_tool(ws: &Workspace, args: &J) -> Result<ToolOutcome, String> {
    let mut findings = ws.audit();
    if let Some(id) = args.get("visual_id").and_then(|v| v.as_str()) {
        findings.retain(|f| f.visual_id.as_deref() == Some(id) || f.visual_id.is_none());
    }
    Ok(ToolOutcome {
        text: audit_to_text(&findings),
        structured: Some(json!({
            "findings": findings,
            "revision": ws.revision,
        })),
        ..Default::default()
    })
}

fn resolve_optional_visual(ws: &Workspace, args: &J) -> Result<Option<String>, String> {
    match args.get("visual_id").and_then(|v| v.as_str()) {
        None => Ok(None),
        Some("@last") => Ok(ws.dashboard.visuals.last().map(|v| v.id.clone())),
        Some(id) => {
            if ws.dashboard.get(id).is_none() {
                return Err(format!("no visual {id}; call graphcraft_list_visuals"));
            }
            Ok(Some(id.to_string()))
        }
    }
}

fn render_tool(ws: &Workspace, args: &J) -> Result<ToolOutcome, String> {
    let format = args
        .get("format")
        .and_then(|v| v.as_str())
        .unwrap_or("png")
        .to_lowercase();
    let scale = arg_f32(args, "scale").unwrap_or(2.0);
    let target = resolve_optional_visual(ws, args)?;
    let scene = match target.as_deref() {
        Some(id) => {
            let v = ws
                .dashboard
                .get(id)
                .ok_or_else(|| format!("no visual {id}"))?;
            ws.visual_scene(
                id,
                arg_f32(args, "width").unwrap_or(v.w),
                arg_f32(args, "height").unwrap_or(v.h),
            )?
        }
        None => ws.scene(
            arg_f32(args, "width").unwrap_or(ws.dashboard.canvas_width),
            arg_f32(args, "height").unwrap_or(ws.dashboard.canvas_height),
        ),
    };
    if format == "svg" {
        let svg = scene.to_svg();
        Ok(ToolOutcome {
            text: format!(
                "Rendered SVG {}x{} ({} items).",
                scene.width,
                scene.height,
                scene.items.len()
            ),
            structured: Some(
                json!({ "width": scene.width, "height": scene.height, "items": scene.items.len() }),
            ),
            svg: Some(svg),
            ..Default::default()
        })
    } else {
        let png = raster::scene_to_png(&scene, scale)?;
        Ok(ToolOutcome {
            text: format!(
                "Rendered PNG {}x{} at {}x ({} bytes, {} items).",
                (scene.width * scale) as i32,
                (scene.height * scale) as i32,
                scale,
                png.len(),
                scene.items.len()
            ),
            structured: Some(
                json!({ "width": scene.width, "height": scene.height, "scale": scale, "items": scene.items.len(), "hits": scene.hits.len() }),
            ),
            png: Some(png),
            ..Default::default()
        })
    }
}

fn export_tool(ws: &mut Workspace, args: &J) -> Result<ToolOutcome, String> {
    let path = PathBuf::from(arg_str(args, "path")?);
    let format = args
        .get("format")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
        .unwrap_or_else(|| {
            path.extension()
                .and_then(|e| e.to_str())
                .unwrap_or("png")
                .to_string()
        })
        .to_lowercase();
    if format == "json" {
        ws.save(&path)?;
        return Ok(ToolOutcome {
            text: format!("Wrote project {}", path.display()),
            structured: Some(json!({ "path": path })),
            files: vec![path.to_string_lossy().to_string()],
            ..Default::default()
        });
    }
    let target = resolve_optional_visual(ws, args)?;
    let scene = match target.as_deref() {
        Some(id) => {
            let v = ws
                .dashboard
                .get(id)
                .ok_or_else(|| format!("no visual {id}"))?;
            ws.visual_scene(id, v.w, v.h)?
        }
        None => ws.scene(ws.dashboard.canvas_width, ws.dashboard.canvas_height),
    };
    let scale = arg_f32(args, "scale").unwrap_or(2.0);
    let written = if format == "svg" {
        raster::write_svg(&scene, &path)?
    } else {
        raster::write_png(&scene, &path, scale)?
    };
    Ok(ToolOutcome {
        text: format!("Wrote {written}"),
        structured: Some(json!({ "path": written, "format": format })),
        files: vec![written],
        ..Default::default()
    })
}

fn set_theme(ws: &mut Workspace, args: &J, actor: &str) -> Result<ToolOutcome, String> {
    let theme = arg_str(args, "theme")?;
    if !crate::theme::palette_names()
        .iter()
        .any(|p| p.eq_ignore_ascii_case(&theme))
    {
        return Err(format!(
            "unknown theme {theme:?}; available: {}",
            crate::theme::palette_names().join(", ")
        ));
    }
    ws.apply(
        actor,
        "graphcraft_set_theme",
        format!("Theme set to {theme}"),
        None,
        |w| {
            w.dashboard.theme = theme.to_lowercase();
            Ok(())
        },
    )?;
    Ok(ToolOutcome {
        text: format!("Theme: {theme}"),
        structured: Some(json!({ "theme": theme, "revision": ws.revision })),
        ..Default::default()
    })
}

fn select_tool(ws: &mut Workspace, args: &J, actor: &str) -> Result<ToolOutcome, String> {
    let id = visual_id(ws, args)?;
    let category = arg_str(args, "category")?;
    let v = ws.dashboard.get(&id).cloned().ok_or("visual disappeared")?;
    let sel = ws
        .dashboard
        .selection_for(&v, &category)
        .ok_or("that visual has no category field to select")?;
    ws.apply(
        actor,
        "graphcraft_select",
        format!("Selected {category} on {id}"),
        None,
        |w| {
            w.dashboard.selection = Some(sel.clone());
            Ok(())
        },
    )?;
    Ok(ToolOutcome {
        text: format!(
            "Selected {category} on {id}. Other visuals now show highlighted values (DataView.series[].highlights)."
        ),
        structured: Some(json!({
            "selection": ws.dashboard.selection,
            "revision": ws.revision,
        })),
        ..Default::default()
    })
}

fn filter_values(args: &J) -> Vec<Value> {
    args.get("values")
        .and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .map(|x| {
                    if let Some(s) = x.as_str() {
                        Value::Text(s.to_string())
                    } else if let Some(n) = x.as_f64() {
                        Value::Number(n)
                    } else if let Some(b) = x.as_bool() {
                        Value::Bool(b)
                    } else {
                        Value::Null
                    }
                })
                .collect()
        })
        .unwrap_or_default()
}

fn upsert_in_filter(list: &mut Vec<Filter>, field: FieldRef, values: Vec<Value>) {
    list.retain(|f| !matches!(f, Filter::In { field: ef, .. } if *ef == field));
    if !values.is_empty() {
        list.push(Filter::In { field, values });
    }
}

fn set_visual_filter(ws: &mut Workspace, args: &J, actor: &str) -> Result<ToolOutcome, String> {
    let id = visual_id(ws, args)?;
    let field = resolve_field(&arg_str(args, "field")?, ws.ds())?;
    let values = filter_values(args);
    let summary = if values.is_empty() {
        format!("Cleared the {} filter on {id}", field.column)
    } else {
        format!(
            "Filtered {id} to {} values of {}",
            values.len(),
            field.column
        )
    };
    let f2 = field.clone();
    let v2 = values.clone();
    ws.apply(
        actor,
        "graphcraft_set_visual_filter",
        summary.clone(),
        None,
        |w| {
            let v = w.dashboard.get_mut(&id).ok_or("visual disappeared")?;
            upsert_in_filter(&mut v.filters, f2.clone(), v2.clone());
            Ok(())
        },
    )?;
    Ok(ToolOutcome {
        text: summary,
        structured: Some(json!({
            "visual_id": id,
            "field": field,
            "values": values,
            "revision": ws.revision
        })),
        ..Default::default()
    })
}

fn set_page_filter(ws: &mut Workspace, args: &J, actor: &str) -> Result<ToolOutcome, String> {
    let field = resolve_field(&arg_str(args, "field")?, ws.ds())?;
    let values = filter_values(args);
    let summary = if values.is_empty() {
        format!("Cleared the page filter on {}", field.column)
    } else {
        format!(
            "Page filtered to {} values of {}",
            values.len(),
            field.column
        )
    };
    let f2 = field.clone();
    let v2 = values.clone();
    ws.apply(
        actor,
        "graphcraft_set_page_filter",
        summary.clone(),
        None,
        |w| {
            upsert_in_filter(&mut w.dashboard.filters, f2.clone(), v2.clone());
            Ok(())
        },
    )?;
    Ok(ToolOutcome {
        text: summary,
        structured: Some(json!({
            "field": field,
            "values": values,
            "revision": ws.revision
        })),
        ..Default::default()
    })
}

fn clear_filters(ws: &mut Workspace, args: &J, actor: &str) -> Result<ToolOutcome, String> {
    let scope = args
        .get("scope")
        .and_then(|v| v.as_str())
        .unwrap_or("all")
        .to_lowercase();
    let id = args
        .get("visual_id")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    if scope != "all" && scope != "page" && scope != "visual" {
        return Err("scope must be page, visual or all".into());
    }
    if scope == "visual" && id.is_none() {
        return Err("scope=visual needs visual_id".into());
    }
    let id2 = id.clone();
    ws.apply(
        actor,
        "graphcraft_clear_filters",
        format!("Cleared {scope} filters"),
        None,
        |w| {
            if scope == "all" || scope == "page" {
                w.dashboard.filters.clear();
            }
            if scope == "all" || scope == "visual" {
                if let Some(id) = &id2 {
                    if let Some(v) = w.dashboard.get_mut(id) {
                        v.filters.clear();
                    }
                } else {
                    for v in w.dashboard.visuals.iter_mut() {
                        v.filters.clear();
                    }
                }
            }
            Ok(())
        },
    )?;
    Ok(ToolOutcome {
        text: format!("Cleared {scope} filters."),
        structured: Some(json!({ "scope": scope, "revision": ws.revision })),
        ..Default::default()
    })
}

fn set_cross_filter(ws: &mut Workspace, args: &J, actor: &str) -> Result<ToolOutcome, String> {
    let enabled = args
        .get("enabled")
        .and_then(|v| v.as_bool())
        .ok_or("enabled must be a boolean")?;
    ws.apply(
        actor,
        "graphcraft_set_cross_filter",
        format!(
            "Cross-filter highlighting {}",
            if enabled { "on" } else { "off" }
        ),
        None,
        |w| {
            w.dashboard.cross_filter_enabled = enabled;
            Ok(())
        },
    )?;
    Ok(ToolOutcome {
        text: format!(
            "Cross-filter highlighting is now {}.",
            if enabled { "on" } else { "off" }
        ),
        structured: Some(json!({ "enabled": enabled, "revision": ws.revision })),
        ..Default::default()
    })
}

fn add_page(ws: &mut Workspace, args: &J, actor: &str) -> Result<ToolOutcome, String> {
    let name = args
        .get("name")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
        .unwrap_or_else(|| format!("Page {}", ws.dashboard.items.len() + 1));
    let mut index = 0usize;
    let summary = format!("Added page \"{name}\"");
    ws.apply(actor, "graphcraft_add_page", summary.clone(), None, |w| {
        index = w.dashboard.add(&name);
        w.dashboard.set_active(index)?;
        w.dashboard.selection = None;
        Ok(())
    })?;
    Ok(ToolOutcome {
        text: format!("{summary}. It is now the active page."),
        structured: Some(json!({
            "index": index,
            "pages": ws.dashboard.names(),
            "revision": ws.revision
        })),
        ..Default::default()
    })
}

fn set_page(ws: &mut Workspace, args: &J, actor: &str) -> Result<ToolOutcome, String> {
    let index = args
        .get("index")
        .and_then(|v| v.as_u64())
        .ok_or("index is required")? as usize;
    let name = ws
        .dashboard
        .items
        .get(index)
        .map(|p| p.name.clone())
        .ok_or_else(|| format!("no page at index {index}"))?;
    ws.apply(
        actor,
        "graphcraft_set_page",
        format!("Switched to page \"{name}\""),
        None,
        |w| {
            w.dashboard.set_active(index)?;
            w.dashboard.selection = None;
            Ok(())
        },
    )?;
    Ok(ToolOutcome {
        text: format!("Active page: {name} ({index})."),
        structured: Some(json!({ "index": index, "name": name, "revision": ws.revision })),
        ..Default::default()
    })
}

fn rename_page(ws: &mut Workspace, args: &J, actor: &str) -> Result<ToolOutcome, String> {
    let index = args
        .get("index")
        .and_then(|v| v.as_u64())
        .ok_or("index is required")? as usize;
    let name = arg_str(args, "name")?;
    if ws.dashboard.items.get(index).is_none() {
        return Err(format!("no page at index {index}"));
    }
    ws.apply(
        actor,
        "graphcraft_rename_page",
        format!("Renamed page {index} to \"{name}\""),
        None,
        |w| {
            if let Some(p) = w.dashboard.items.get_mut(index) {
                p.name = name.clone();
            }
            Ok(())
        },
    )?;
    Ok(ToolOutcome {
        text: format!("Page {index} is now \"{name}\"."),
        structured: Some(json!({ "index": index, "name": name, "revision": ws.revision })),
        ..Default::default()
    })
}

fn delete_page(ws: &mut Workspace, args: &J, actor: &str) -> Result<ToolOutcome, String> {
    let index = args
        .get("index")
        .and_then(|v| v.as_u64())
        .ok_or("index is required")? as usize;
    let name = ws
        .dashboard
        .items
        .get(index)
        .map(|p| p.name.clone())
        .ok_or_else(|| format!("no page at index {index}"))?;
    ws.apply(
        actor,
        "graphcraft_delete_page",
        format!("Deleted page \"{name}\""),
        None,
        |w| w.dashboard.remove(index),
    )?;
    Ok(ToolOutcome {
        text: format!("Deleted page \"{name}\"."),
        structured: Some(json!({ "pages": ws.dashboard.names(), "revision": ws.revision })),
        ..Default::default()
    })
}

fn create_measure(ws: &mut Workspace, args: &J, actor: &str) -> Result<ToolOutcome, String> {
    use crate::dataset::{Measure, MeasureExpr};
    use crate::query::Agg;
    let name = arg_str(args, "name")?;
    if let Some(expr) = args.get("expression").and_then(|v| v.as_str()) {
        return model_tools::create_dax_measure(ws, &name, args, expr, actor);
    }
    let table = arg_str(args, "table")?;
    let field = resolve_field(&arg_str(args, "column")?, ws.ds())?;
    let agg = match args
        .get("agg")
        .and_then(|v| v.as_str())
        .unwrap_or("sum")
        .to_lowercase()
        .as_str()
    {
        "sum" => Agg::Sum,
        "avg" | "average" => Agg::Avg,
        "min" => Agg::Min,
        "max" => Agg::Max,
        "count" => Agg::Count,
        "count_distinct" | "distinct" => Agg::CountDistinct,
        "median" => Agg::Median,
        other => return Err(format!("unknown aggregation {other:?}")),
    };
    let numeric = ws
        .ds()
        .column(&field)
        .map(|c| c.data_type.is_numeric())
        .unwrap_or(false);
    if !numeric && !matches!(agg, Agg::Count | Agg::CountDistinct) {
        return Err(format!(
            "{} is not numeric; use count or count_distinct",
            field.query_ref()
        ));
    }
    let qualified = if name.contains('.') {
        name.clone()
    } else {
        format!("{table}.{name}")
    };
    if ws.ds().measure(&qualified).is_some() {
        return Err(format!("a measure named {qualified} already exists"));
    }
    let expr = match agg {
        Agg::Sum => MeasureExpr::Sum {
            field: field.clone(),
        },
        Agg::Avg => MeasureExpr::Avg {
            field: field.clone(),
        },
        Agg::Min => MeasureExpr::Min {
            field: field.clone(),
        },
        Agg::Max => MeasureExpr::Max {
            field: field.clone(),
        },
        Agg::Count => MeasureExpr::Count {
            field: field.clone(),
        },
        Agg::CountDistinct => MeasureExpr::CountDistinct {
            field: field.clone(),
        },
        Agg::Median => MeasureExpr::Median {
            field: field.clone(),
        },
    };
    let format = args
        .get("format")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
        .or_else(|| {
            Some(match agg {
                Agg::Count | Agg::CountDistinct => "#,0".to_string(),
                _ if numeric => "#,0.00".to_string(),
                _ => "#,0".to_string(),
            })
        });
    let measure = Measure {
        name: qualified.clone(),
        description: Some(format!("{} of {}", agg.label(), field.query_ref())),
        format,
        expr,
    };
    ws.apply_model(
        actor,
        "graphcraft_create_measure",
        format!("Created measure {qualified}"),
        None,
        |w| {
            w.ds_mut().measures.push(measure.clone());
            Ok(())
        },
    )?;
    Ok(ToolOutcome {
        text: format!(
            "Created measure {qualified} ({} of {}). It is now in the field list.",
            agg.label(),
            field.column
        ),
        structured: Some(json!({
            "measure": qualified,
            "revision": ws.revision
        })),
        ..Default::default()
    })
}

fn load_csv(ws: &mut Workspace, args: &J, actor: &str) -> Result<ToolOutcome, String> {
    let path = PathBuf::from(arg_str(args, "path")?);
    let name = args
        .get("name")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
        .unwrap_or_else(|| {
            path.file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("CSV")
                .to_string()
        });
    let ds = Dataset::from_csv(&path, &name)?;
    let tables = ds.tables.len();
    let cols = ds.tables.first().map(|t| t.columns.len()).unwrap_or(0);
    let rows = ds.tables.first().map(|t| t.rows.len()).unwrap_or(0);
    ws.apply_model(
        actor,
        "graphcraft_load_csv",
        format!("Loaded {name} ({rows} rows)"),
        None,
        |w| {
            w.datasets.push(ds);
            w.active_dataset = w.datasets.len() - 1;
            w.dashboard.selection = None;
            Ok(())
        },
    )?;
    Ok(ToolOutcome {
        text: format!(
            "Loaded {name}: {tables} table(s), {cols} columns, {rows} rows. It is now the active dataset."
        ),
        structured: Some(
            json!({ "dataset": name, "rows": rows, "columns": cols, "revision": ws.revision }),
        ),
        ..Default::default()
    })
}

pub fn to_json_defs() -> J {
    let tools: Vec<J> = tool_defs()
        .into_iter()
        .map(|t| {
            json!({
                "name": t.name,
                "title": t.title,
                "description": t.description,
                "inputSchema": t.input_schema,
            })
        })
        .collect();
    J::Array(tools)
}

/// Compact self-description returned by `graphcraft://schema`.
pub fn schema_manifest() -> J {
    json!({
        "name": "graphcraft",
        "version": env!("CARGO_PKG_VERSION"),
        "description": "Agent native data visualisation. Create visuals from field wells, query the model, audit the design and render PNGs you can look at.",
        "concepts": {
            "dataset": "Star schema of tables, relationships and measures. Query refs are 'Table.Column'.",
            "wells": ["category", "series", "values", "tooltip", "size"],
            "dataView": "categorical: categories[] + series[] with optional highlights[], plus columns[] metadata (display, queryRef, roles, format).",
            "formatObjects": "Power BI shaped: title, categoryAxis, valueAxis, labels, legend, dataColors, sort, stacking, numberFormat, plotArea, line.",
            "workflow": ["graphcraft_get_workspace", "graphcraft_describe_dataset", "graphcraft_suggest_visual", "graphcraft_create_visual", "graphcraft_render", "graphcraft_audit"]
        },
        "tools": to_json_defs(),
        "resources": ["graphcraft://workspace", "graphcraft://schema", "graphcraft://dataset"],
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_tool_has_a_schema() {
        for t in tool_defs() {
            assert!(t.input_schema.get("type").is_some(), "{}", t.name);
            assert!(!t.description.is_empty());
        }
    }

    #[test]
    fn create_visual_validates_and_places() {
        let mut ws = Workspace::demo();
        let out = call(
            &mut ws,
            "graphcraft_create_visual",
            &json!({
                "kind": "bar",
                "fields": {"category": ["Product.Product Category"], "values": ["Sales.Total Sales"]}
            }),
            "agent",
        )
        .unwrap();
        assert!(out.structured.unwrap()["visual_id"].as_str().is_some());
        assert_eq!(ws.actions.last().unwrap().actor, "agent");
    }

    #[test]
    fn bad_field_changes_nothing() {
        let mut ws = Workspace::demo();
        let before = ws.dashboard.visuals.len();
        let err = call(
            &mut ws,
            "graphcraft_create_visual",
            &json!({"kind":"bar","fields":{"values":["Nope.Nope"]}}),
            "agent",
        )
        .unwrap_err();
        assert!(err.contains("unknown field"));
        assert_eq!(ws.dashboard.visuals.len(), before);
    }

    #[test]
    fn query_tool_returns_rows() {
        let mut ws2 = Workspace::demo();
        let out = call(
            &mut ws2,
            "graphcraft_query",
            &json!({"group_by":["Territory.Continent"],"values":["Sales.Total Sales"]}),
            "agent",
        )
        .unwrap();
        assert!(out.text.contains("Europe"));
    }

    #[test]
    fn render_returns_png_bytes() {
        let mut ws = Workspace::demo();
        let out = call(
            &mut ws,
            "graphcraft_render",
            &json!({"visual_id":"v4"}),
            "agent",
        )
        .unwrap();
        let png = out.png.unwrap();
        assert_eq!(&png[1..4], b"PNG");
    }

    #[test]
    fn page_filters_and_visual_filters_via_tools() {
        let mut ws = Workspace::demo();
        let before = ws
            .view_map()
            .get("v4")
            .and_then(|dv| dv.series.first())
            .and_then(|s| {
                s.values
                    .iter()
                    .filter_map(|v| v.as_f64())
                    .sum::<f64>()
                    .into()
            })
            .unwrap();
        let out = call(
            &mut ws,
            "graphcraft_set_page_filter",
            &json!({"field":"Territory.Continent","values":["Europe"]}),
            "agent",
        )
        .unwrap();
        assert!(out.text.contains("Page filtered"));
        let after = ws
            .view_map()
            .get("v4")
            .and_then(|dv| dv.series.first())
            .and_then(|s| {
                s.values
                    .iter()
                    .filter_map(|v| v.as_f64())
                    .sum::<f64>()
                    .into()
            })
            .unwrap();
        assert!(after < before);

        let out = call(
            &mut ws,
            "graphcraft_set_visual_filter",
            &json!({"visual_id":"v4","field":"Territory.Country","values":["Germany","France"]}),
            "agent",
        )
        .unwrap();
        assert!(out.text.contains("Filtered v4"));
        call(
            &mut ws,
            "graphcraft_clear_filters",
            &json!({"scope":"all"}),
            "agent",
        )
        .unwrap();
        assert!(ws.dashboard.filters.is_empty());
        assert!(ws.dashboard.get("v4").unwrap().filters.is_empty());
    }

    #[test]
    fn create_measure_tool_adds_to_the_model() {
        let mut ws = Workspace::demo();
        let out = call(
            &mut ws,
            "graphcraft_create_measure",
            &json!({
                "name":"Average Line Item",
                "table":"Sales",
                "column":"Sales.Total Sales",
                "agg":"avg"
            }),
            "agent",
        )
        .unwrap();
        assert!(out.text.contains("Sales.Average Line Item"));
        assert!(ws.ds().measure("Sales.Average Line Item").is_some());
        let dv = crate::query::execute(
            ws.ds(),
            &crate::query::Query {
                values: vec![crate::query::MeasureRef::Named(
                    "Sales.Average Line Item".into(),
                )],
                ..Default::default()
            },
            None,
        )
        .unwrap();
        assert!(dv.series[0].values[0].as_f64().unwrap() > 0.0);
    }

    #[test]
    fn add_page_tool_switches_pages() {
        let mut ws = Workspace::demo();
        let out = call(
            &mut ws,
            "graphcraft_add_page",
            &json!({"name":"Details"}),
            "agent",
        )
        .unwrap();
        assert!(out.text.contains("Details"));
        assert_eq!(ws.dashboard.items.len(), 3);
        assert_eq!(ws.dashboard.active, 2);
        assert_eq!(ws.dashboard.name, "Details");
        let out = call(&mut ws, "graphcraft_set_page", &json!({"index":0}), "agent").unwrap();
        assert!(out.text.contains("Sales overview"));
        assert_eq!(ws.dashboard.active, 0);
        assert_eq!(
            call(
                &mut ws,
                "graphcraft_delete_page",
                &json!({"index":2}),
                "agent"
            )
            .unwrap()
            .text
            .contains("Deleted"),
            true
        );
    }

    #[test]
    fn audit_tool_is_serialisable() {
        let mut ws = Workspace::demo();
        let out = call(&mut ws, "graphcraft_audit", &json!({}), "agent").unwrap();
        assert!(out.structured.is_some());
        assert!(!out.text.is_empty());
    }
}
