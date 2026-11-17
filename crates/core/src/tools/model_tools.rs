//! Data-model tools: DAX measures and queries, calculated columns, Power
//! Query steps, relationships, date tables and bookmarks. Every mutation goes
//! through `Workspace::apply_model`, so it is attributed and undoable.

use super::{ToolDef, ToolOutcome, arg_str, obj, parse_filter, s};
use crate::dataset::{FieldRef, Measure, MeasureExpr};
use crate::query::{MeasureRef, Query, dataview_to_text, execute};
use crate::transform::Step;
use crate::visual::resolve_field;
use crate::workspace::Workspace;
use serde_json::{Value as J, json};

pub(super) fn defs() -> Vec<ToolDef> {
    vec![
        ToolDef {
            name: "graphcraft_evaluate_dax",
            title: "Evaluate DAX",
            description: "Run a DAX expression against the model, like Power BI's DAX query view. Without group_by it returns one value; with group_by it returns one row per group with the expression evaluated in each group's filter context. Supports CALCULATE, FILTER, ALL/ALLEXCEPT/ALLSELECTED, iterators (SUMX…), RELATED, VAR/RETURN, time intelligence (TOTALYTD, SAMEPERIODLASTYEAR, DATEADD…) and ~150 functions.",
            input_schema: obj(
                json!({
                    "expression": s("DAX, e.g. CALCULATE([Total Sales], 'Calendar'[Year] = 2024)"),
                    "group_by": { "type": "array", "items": { "type": "string" }, "description": "Optional Table.Column fields" },
                    "filters": { "type": "array", "items": { "type": "object" }, "description": "Same shape as graphcraft_query filters" },
                    "format": s("Optional format string for the result, e.g. \\$#,0")
                }),
                &["expression"],
            ),
        },
        ToolDef {
            name: "graphcraft_delete_measure",
            title: "Delete measure",
            description: "Remove a measure from the model. Fails if a visual still uses it.",
            input_schema: obj(json!({ "name": s("Measure name") }), &["name"]),
        },
        ToolDef {
            name: "graphcraft_add_calculated_column",
            title: "Add calculated column",
            description: "Add a DAX calculated column, evaluated per row (row context). RELATED() reads the one side of a relationship; measures referenced inside trigger context transition.",
            input_schema: obj(
                json!({
                    "table": s("Table name"),
                    "name": s("New column name"),
                    "expression": s("DAX, e.g. Sales[Total Sales] - Sales[Total Cost] or RELATED(Product[Product Category])")
                }),
                &["table", "name", "expression"],
            ),
        },
        ToolDef {
            name: "graphcraft_transform_table",
            title: "Power Query step",
            description: "Append a Power Query applied step to a table and replay the query. Step ops: rename_column{column,to}, remove_columns{columns}, keep_columns{columns}, change_type{column,to:text|integer|decimal|boolean|date}, filter_rows{column,condition:eq|ne|gt|ge|lt|le|contains|starts_with|ends_with|not_null|is_null|in,value|values}, replace_values{column,find,replace}, fill_down{column}, remove_duplicates{columns?}, remove_blank_rows, sort_rows{column,descending}, keep_top_rows{count}, split_column{column,delimiter,into?}, merge_columns{columns,separator,name}, text_transform{column,transform:upper|lower|trim|clean|proper}, add_column{name,expression(DAX row expression)}, add_index{name,start}, merge{table,left_key,right_key,columns,inner}, group_by{keys,aggregations:[{name,op:sum|avg|min|max|count|count_distinct|median,column?}]}, unpivot{columns,attribute,value}.",
            input_schema: obj(
                json!({
                    "table": s("Table name"),
                    "step": { "type": "object", "description": "{\"op\": \"filter_rows\", \"column\": \"Country\", \"condition\": \"eq\", \"value\": \"Germany\"}" }
                }),
                &["table", "step"],
            ),
        },
        ToolDef {
            name: "graphcraft_remove_step",
            title: "Remove applied step",
            description: "Delete one applied step (0-based index) and replay the rest of the query.",
            input_schema: obj(json!({ "table": s("Table name"), "index": { "type": "integer", "minimum": 0 } }), &["table", "index"]),
        },
        ToolDef {
            name: "graphcraft_list_steps",
            title: "List applied steps",
            description: "Applied steps of a table with their Power Query (M) function names.",
            input_schema: obj(json!({ "table": s("Table name") }), &["table"]),
        },
        ToolDef {
            name: "graphcraft_create_relationship",
            title: "Create relationship",
            description: "Relate two columns (many side -> one side). Cardinality is detected from key uniqueness; a new active relationship between the same tables deactivates the old one.",
            input_schema: obj(
                json!({
                    "from": s("Many side, Table.Column"),
                    "to": s("One side, Table.Column"),
                    "cross_filter": s("single (default) or both")
                }),
                &["from", "to"],
            ),
        },
        ToolDef {
            name: "graphcraft_delete_relationship",
            title: "Delete relationship",
            description: "Remove a relationship by index (see graphcraft_describe_dataset).",
            input_schema: obj(json!({ "index": { "type": "integer", "minimum": 0 } }), &["index"]),
        },
        ToolDef {
            name: "graphcraft_set_relationship",
            title: "Edit relationship",
            description: "Change a relationship's cross filter direction (single | both) or make it active/inactive. Activating one deactivates any other active relationship between the same two tables.",
            input_schema: obj(
                json!({ "index": { "type": "integer", "minimum": 0 }, "cross_filter": s("single | both"), "active": { "type": "boolean" } }),
                &["index"],
            ),
        },
        ToolDef {
            name: "graphcraft_create_date_table",
            title: "Create date table",
            description: "Generate a marked date table (Date, Year, Quarter, Month, Month Number, Day, Weekday, Year Month…) spanning every year of a date column, and relate it. Enables time intelligence.",
            input_schema: obj(
                json!({ "name": s("New table name, e.g. Dates"), "from": s("Date column, e.g. Sales.Order Date") }),
                &["name", "from"],
            ),
        },
        ToolDef {
            name: "graphcraft_set_slicer",
            title: "Set slicer selection",
            description: "Select values in a slicer visual. The slicer filters every other visual on the page (it is not filtered by itself). An empty list clears it.",
            input_schema: obj(
                json!({ "visual_id": s("Slicer visual id"), "values": { "type": "array", "items": {}, "description": "Values to select" } }),
                &["visual_id", "values"],
            ),
        },
        ToolDef {
            name: "graphcraft_drill",
            title: "Drill down / up",
            description: "Hierarchy drilling for a visual with several category fields (e.g. Year > Quarter > Month). action: enable | disable | down (needs value) | up | reset.",
            input_schema: obj(
                json!({ "visual_id": s("Visual id"), "action": s("enable | disable | down | up | reset"), "value": s("Member to drill into (for down)") }),
                &["visual_id", "action"],
            ),
        },
        ToolDef {
            name: "graphcraft_bookmark",
            title: "Bookmarks",
            description: "Save, apply, delete or list bookmarks. A bookmark captures the active page, page filters, visual filters and the selection.",
            input_schema: obj(
                json!({ "action": s("save | apply | delete | list"), "name": s("Bookmark name") }),
                &["action"],
            ),
        },
    ]
}

pub(super) fn call(ws: &mut Workspace, tool: &str, args: &J, actor: &str) -> Option<Result<ToolOutcome, String>> {
    Some(match tool {
        "graphcraft_evaluate_dax" => evaluate_dax(ws, args),
        "graphcraft_delete_measure" => delete_measure(ws, args, actor),
        "graphcraft_add_calculated_column" => add_calculated_column(ws, args, actor),
        "graphcraft_transform_table" => transform(ws, args, actor),
        "graphcraft_remove_step" => remove_step(ws, args, actor),
        "graphcraft_list_steps" => list_steps(ws, args),
        "graphcraft_create_relationship" => create_relationship(ws, args, actor),
        "graphcraft_delete_relationship" => delete_relationship(ws, args, actor),
        "graphcraft_set_relationship" => set_relationship(ws, args, actor),
        "graphcraft_create_date_table" => create_date_table(ws, args, actor),
        "graphcraft_bookmark" => bookmark(ws, args, actor),
        "graphcraft_set_slicer" => set_slicer(ws, args, actor),
        "graphcraft_drill" => drill(ws, args, actor),
        _ => return None,
    })
}

fn done(text: String, structured: J) -> Result<ToolOutcome, String> {
    Ok(ToolOutcome {
        text,
        structured: Some(structured),
        ..Default::default()
    })
}

pub(super) fn create_dax_measure(
    ws: &mut Workspace,
    name: &str,
    args: &J,
    expr: &str,
    actor: &str,
) -> Result<ToolOutcome, String> {
    crate::dax::parse(expr).map_err(|e| format!("DAX syntax error: {e}"))?;
    let table = args
        .get("table")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
        .or_else(|| ws.ds().tables.first().map(|t| t.name.clone()))
        .ok_or("the model has no tables")?;
    let qualified = if name.contains('.') { name.to_string() } else { format!("{table}.{name}") };
    if ws.ds().measure(&qualified).is_some() {
        return Err(format!("a measure named {qualified} already exists"));
    }
    let measure = Measure {
        name: qualified.clone(),
        description: args
            .get("description")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
            .or_else(|| Some(format!("= {expr}"))),
        format: args
            .get("format")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
            .or_else(|| Some("#,0.00".into())),
        expr: MeasureExpr::Dax { expression: expr.to_string() },
    };
    let value = ws.apply_model(actor, "graphcraft_create_measure", format!("Created DAX measure {qualified}"), None, |w| {
        w.ds_mut().measures.push(measure.clone());
        // Validate by evaluating once in the empty filter context.
        let ds = w.ds();
        let m = ds.measure(&qualified).ok_or("measure vanished")?;
        let idx = ds.index();
        let ev = crate::dax_eval::Eval::new(ds, &idx);
        ev.measure(m, &ev.ctx(vec![]))
    })?;
    let shown = crate::value::format_value(&value, measure.format.as_deref(), value.type_of());
    done(
        format!("Created measure {qualified} = {expr}. Grand total: {shown}. It is now in the field list."),
        json!({ "measure": qualified, "grand_total": value, "revision": ws.revision }),
    )
}

fn evaluate_dax(ws: &mut Workspace, args: &J) -> Result<ToolOutcome, String> {
    let expr = arg_str(args, "expression")?;
    crate::dax::parse(&expr).map_err(|e| format!("DAX syntax error: {e}"))?;
    let ds = ws.ds();
    let mut filters = Vec::new();
    if let Some(arr) = args.get("filters").and_then(|v| v.as_array()) {
        for f in arr {
            filters.push(parse_filter(f, ds)?);
        }
    }
    // Default to the measure's own format when the query is `[Measure]`.
    let format = args.get("format").and_then(|v| v.as_str()).map(|s| s.to_string()).or_else(|| {
        match crate::dax::parse(&expr).ok()? {
            crate::dax::Expr::Bracket(n) => ds.measure(&n).and_then(|m| m.format.clone()),
            crate::dax::Expr::Col { table, column } => ds.measure(&format!("{table}.{column}")).and_then(|m| m.format.clone()),
            _ => None,
        }
    });
    let group_by: Vec<FieldRef> = args
        .get("group_by")
        .and_then(|v| v.as_array())
        .map(|a| a.iter().filter_map(|x| x.as_str()).map(|s| resolve_field(s, ds)).collect::<Result<_, _>>())
        .transpose()?
        .unwrap_or_default();
    if group_by.is_empty() {
        let v = crate::dax_eval::evaluate(ds, &expr, &filters)?;
        let shown = crate::value::format_value(&v, format.as_deref(), v.type_of());
        return done(format!("{expr}\n= {shown}"), json!({ "value": v, "formatted": shown }));
    }
    // Grouped: run the expression as a temporary measure through the engine.
    let mut tmp = ds.clone();
    tmp.measures.push(Measure {
        name: "__query.Result".into(),
        description: None,
        format: format.clone(),
        expr: MeasureExpr::Dax { expression: expr.clone() },
    });
    let dv = execute(
        &tmp,
        &Query {
            group_by,
            values: vec![MeasureRef::Named("__query.Result".into())],
            filters,
            order_by: Some(crate::query::OrderBy::Category { index: 0, dir: crate::query::SortDir::Asc }),
            ..Default::default()
        },
        None,
    )?;
    if let Some(w) = dv.warnings.first() {
        return Err(w.clone());
    }
    done(dataview_to_text(&dv, 100), serde_json::to_value(&dv).map_err(|e| e.to_string())?)
}

fn delete_measure(ws: &mut Workspace, args: &J, actor: &str) -> Result<ToolOutcome, String> {
    let name = arg_str(args, "name")?;
    let m = ws.ds().measure(&name).ok_or_else(|| format!("no measure {name:?}"))?.name.clone();
    let users: Vec<String> = ws
        .dashboard
        .items
        .iter()
        .flat_map(|p| p.visuals.iter())
        .filter(|v| v.bindings.iter().any(|b| b.bound.query_ref().eq_ignore_ascii_case(&m)))
        .map(|v| v.id.clone())
        .collect();
    if !users.is_empty() {
        return Err(format!("{m} is used by {}; remove it from those visuals first", users.join(", ")));
    }
    ws.apply_model(actor, "graphcraft_delete_measure", format!("Deleted measure {m}"), None, |w| {
        w.ds_mut().measures.retain(|x| x.name != m);
        Ok(())
    })?;
    done(format!("Deleted measure {m}."), json!({ "revision": ws.revision }))
}

fn add_calculated_column(ws: &mut Workspace, args: &J, actor: &str) -> Result<ToolOutcome, String> {
    let table = arg_str(args, "table")?;
    let name = arg_str(args, "name")?;
    let expr = arg_str(args, "expression")?;
    crate::dax::parse(&expr).map_err(|e| format!("DAX syntax error: {e}"))?;
    let ty = ws.apply_model(actor, "graphcraft_add_calculated_column", format!("Added calculated column {table}.{name}"), None, |w| {
        w.ds_mut().add_calculated_column(&table, &name, &expr)
    })?;
    let samples = ws.ds().table(&table).map(|t| t.distinct_values(&name, 5)).unwrap_or_default();
    done(
        format!("Added {table}.{name} ({}) = {expr}. e.g. {}", ty.label(), samples.join(", ")),
        json!({ "column": format!("{table}.{name}"), "type": ty.label(), "samples": samples, "revision": ws.revision }),
    )
}

fn transform(ws: &mut Workspace, args: &J, actor: &str) -> Result<ToolOutcome, String> {
    let table = arg_str(args, "table")?;
    let raw = args.get("step").cloned().unwrap_or_else(|| args.clone());
    let step: Step = serde_json::from_value(raw).map_err(|e| format!("invalid step: {e}"))?;
    let desc = step.describe();
    let m = step.m_function();
    let count = ws.apply_model(actor, "graphcraft_transform_table", format!("{table}: {desc}"), None, |w| {
        w.ds_mut().add_step(&table, step)
    })?;
    let t = ws.ds().table(&table).ok_or("table vanished")?;
    done(
        format!("{table}: {desc} ({m}). {count} applied step(s); now {} rows × {} columns.", t.rows.len(), t.columns.len()),
        json!({ "table": table, "steps": t.steps, "rows": t.rows.len(), "columns": t.columns.iter().map(|c| &c.name).collect::<Vec<_>>(), "revision": ws.revision }),
    )
}

fn remove_step(ws: &mut Workspace, args: &J, actor: &str) -> Result<ToolOutcome, String> {
    let table = arg_str(args, "table")?;
    let index = args.get("index").and_then(|v| v.as_u64()).ok_or("missing index")? as usize;
    let removed = ws.apply_model(actor, "graphcraft_remove_step", format!("{table}: removed step {index}"), None, |w| {
        w.ds_mut().remove_step(&table, index)
    })?;
    let rows = ws.ds().table(&table).map(|t| t.rows.len()).unwrap_or(0);
    done(
        format!("{table}: removed \"{}\". Now {rows} rows.", removed.describe()),
        json!({ "removed": removed, "rows": rows, "revision": ws.revision }),
    )
}

fn list_steps(ws: &mut Workspace, args: &J) -> Result<ToolOutcome, String> {
    let table = arg_str(args, "table")?;
    let t = ws.ds().table(&table).ok_or_else(|| format!("unknown table {table:?}"))?;
    let mut text = format!("{} applied steps\n  Source ({} columns)\n", t.name, t.source.as_ref().map(|s| s.columns.len()).unwrap_or(t.columns.len()));
    for (i, s) in t.steps.iter().enumerate() {
        text.push_str(&format!("  [{i}] {} · {}\n", s.describe(), s.m_function()));
    }
    done(text, json!({ "table": t.name, "steps": t.steps }))
}

fn create_relationship(ws: &mut Workspace, args: &J, actor: &str) -> Result<ToolOutcome, String> {
    let from = resolve_field(&arg_str(args, "from")?, ws.ds())?;
    let to = resolve_field(&arg_str(args, "to")?, ws.ds())?;
    let both = args.get("cross_filter").and_then(|v| v.as_str()).is_some_and(|s| s.eq_ignore_ascii_case("both"));
    let msg = ws.apply_model(actor, "graphcraft_create_relationship", format!("Related {from} -> {to}"), None, |w| {
        w.ds_mut().add_relationship(&from, &to, both)
    })?;
    done(format!("Created relationship {msg}."), json!({ "relationships": ws.ds().relationships, "revision": ws.revision }))
}

fn delete_relationship(ws: &mut Workspace, args: &J, actor: &str) -> Result<ToolOutcome, String> {
    let index = args.get("index").and_then(|v| v.as_u64()).ok_or("missing index")? as usize;
    let removed = ws.apply_model(actor, "graphcraft_delete_relationship", format!("Deleted relationship {index}"), None, |w| {
        w.ds_mut().remove_relationship(index)
    })?;
    done(format!("Deleted relationship {}.", removed.describe()), json!({ "revision": ws.revision }))
}

fn set_relationship(ws: &mut Workspace, args: &J, actor: &str) -> Result<ToolOutcome, String> {
    use crate::dataset::CrossFilter;
    let index = args.get("index").and_then(|v| v.as_u64()).ok_or("missing index")? as usize;
    let cross = args.get("cross_filter").and_then(|v| v.as_str()).map(|s| s.to_lowercase());
    let active = args.get("active").and_then(|v| v.as_bool());
    let desc = ws.apply_model(actor, "graphcraft_set_relationship", format!("Edited relationship {index}"), None, |w| {
        let ds = w.ds_mut();
        let n = ds.relationships.len();
        let r = ds.relationships.get_mut(index).ok_or_else(|| format!("no relationship {index} (there are {n})"))?;
        match cross.as_deref() {
            Some("both") => r.cross_filter = CrossFilter::Both,
            Some("single") => r.cross_filter = CrossFilter::Single,
            Some(other) => return Err(format!("cross_filter must be single or both, got {other:?}")),
            None => {}
        }
        if let Some(a) = active {
            r.active = a;
        }
        let (ft, tt, on) = (r.from_table.clone(), r.to_table.clone(), r.active);
        if on {
            for (i, o) in ds.relationships.iter_mut().enumerate() {
                let same = (o.from_table.eq_ignore_ascii_case(&ft) && o.to_table.eq_ignore_ascii_case(&tt))
                    || (o.from_table.eq_ignore_ascii_case(&tt) && o.to_table.eq_ignore_ascii_case(&ft));
                if i != index && same {
                    o.active = false;
                }
            }
        }
        ds.invalidate();
        Ok(ds.relationships[index].describe())
    })?;
    done(format!("Relationship {index}: {desc}."), json!({ "relationships": ws.ds().relationships, "revision": ws.revision }))
}

fn create_date_table(ws: &mut Workspace, args: &J, actor: &str) -> Result<ToolOutcome, String> {
    let name = arg_str(args, "name")?;
    let from = resolve_field(&arg_str(args, "from")?, ws.ds())?;
    let rows = ws.apply_model(actor, "graphcraft_create_date_table", format!("Created date table {name}"), None, |w| {
        w.ds_mut().add_date_table(&name, &from)
    })?;
    done(
        format!("Created date table {name} ({rows} days), marked as a date table and related to {from}. Use '{name}'[Date] in time intelligence."),
        json!({ "table": name, "rows": rows, "revision": ws.revision }),
    )
}

fn set_slicer(ws: &mut Workspace, args: &J, actor: &str) -> Result<ToolOutcome, String> {
    let id = super::visual_id(ws, args)?;
    let v = ws.dashboard.get(&id).ok_or("visual vanished")?;
    if v.kind != crate::visual::VisualKind::Slicer {
        return Err(format!("{id} is a {}, not a slicer", v.kind.label()));
    }
    let values: Vec<String> = args
        .get("values")
        .and_then(|v| v.as_array())
        .ok_or("values must be an array")?
        .iter()
        .map(|v| v.as_str().map(|s| s.to_string()).unwrap_or_else(|| v.to_string()))
        .collect();
    let summary = if values.is_empty() { "Cleared slicer".to_string() } else { format!("Slicer {id} = {}", values.join(", ")) };
    ws.apply(actor, "graphcraft_set_slicer", summary.clone(), None, |w| {
        w.dashboard.get_mut(&id).ok_or("visual vanished")?.format.slicer_values = values.clone();
        Ok(())
    })?;
    done(format!("{summary}. Other visuals on the page are filtered."), json!({ "visual_id": id, "values": values, "revision": ws.revision }))
}

fn drill(ws: &mut Workspace, args: &J, actor: &str) -> Result<ToolOutcome, String> {
    let id = super::visual_id(ws, args)?;
    let action = arg_str(args, "action")?.to_lowercase();
    let v = ws.dashboard.get(&id).ok_or("visual vanished")?;
    let levels: Vec<String> = v.category_fields().iter().map(|f| f.column.clone()).collect();
    if levels.len() < 2 {
        return Err(format!("{id} needs at least two category fields to form a hierarchy"));
    }
    let value = args.get("value").map(|v| v.as_str().map(|s| s.to_string()).unwrap_or_else(|| v.to_string()));
    ws.apply(actor, "graphcraft_drill", format!("Drill {action} on {id}"), None, |w| {
        let f = &mut w.dashboard.get_mut(&id).ok_or("visual vanished")?.format;
        match action.as_str() {
            "enable" => f.hierarchy = true,
            "disable" => {
                f.hierarchy = false;
                f.drill_path.clear();
            }
            "down" => {
                f.hierarchy = true;
                let v = value.clone().ok_or("drill down needs a value")?;
                if f.drill_path.len() + 1 >= levels.len() {
                    return Err("already at the lowest level".into());
                }
                f.drill_path.push(v);
            }
            "up" => {
                if f.drill_path.pop().is_none() {
                    return Err("already at the top level".into());
                }
            }
            "reset" => f.drill_path.clear(),
            other => return Err(format!("unknown drill action {other:?}")),
        }
        Ok(())
    })?;
    let v = ws.dashboard.get(&id).ok_or("visual vanished")?;
    let level = v.drill_level().map(|l| levels[l].clone()).unwrap_or_else(|| levels.join(" > "));
    done(
        format!("{id} now shows {level}{}.", if v.format.drill_path.is_empty() { String::new() } else { format!(" within {}", v.format.drill_path.join(" > ")) }),
        json!({ "visual_id": id, "level": level, "path": v.format.drill_path, "revision": ws.revision }),
    )
}

fn bookmark(ws: &mut Workspace, args: &J, actor: &str) -> Result<ToolOutcome, String> {
    let action = arg_str(args, "action")?.to_lowercase();
    let list = |ws: &Workspace| ws.dashboard.bookmarks.iter().map(|b| b.name.clone()).collect::<Vec<_>>();
    match action.as_str() {
        "list" => {
            let names = list(ws);
            done(
                if names.is_empty() { "No bookmarks yet.".into() } else { format!("Bookmarks: {}", names.join(", ")) },
                json!({ "bookmarks": ws.dashboard.bookmarks }),
            )
        }
        "save" | "add" | "capture" => {
            let name = arg_str(args, "name")?;
            ws.apply(actor, "graphcraft_bookmark", format!("Saved bookmark \"{name}\""), None, |w| {
                w.dashboard.capture_bookmark(&name);
                Ok(())
            })?;
            done(format!("Saved bookmark \"{name}\"."), json!({ "bookmarks": list(ws), "revision": ws.revision }))
        }
        "apply" | "open" => {
            let name = arg_str(args, "name")?;
            ws.apply(actor, "graphcraft_bookmark", format!("Applied bookmark \"{name}\""), None, |w| {
                w.dashboard.apply_bookmark(&name)
            })?;
            done(
                format!("Applied bookmark \"{name}\" (page \"{}\").", ws.dashboard.name),
                json!({ "page": ws.dashboard.active, "revision": ws.revision }),
            )
        }
        "delete" | "remove" => {
            let name = arg_str(args, "name")?;
            ws.apply(actor, "graphcraft_bookmark", format!("Deleted bookmark \"{name}\""), None, |w| {
                let before = w.dashboard.bookmarks.len();
                w.dashboard.bookmarks.retain(|b| !b.name.eq_ignore_ascii_case(&name));
                if w.dashboard.bookmarks.len() == before {
                    Err(format!("no bookmark named {name:?}"))
                } else {
                    Ok(())
                }
            })?;
            done(format!("Deleted bookmark \"{name}\"."), json!({ "bookmarks": list(ws), "revision": ws.revision }))
        }
        other => Err(format!("unknown bookmark action {other:?} (save, apply, delete, list)")),
    }
}

#[cfg(test)]
mod tests {
    use crate::tools::call;
    use crate::workspace::Workspace;
    use serde_json::json;

    #[test]
    fn dax_measure_tool_validates_and_undoes() {
        let mut ws = Workspace::demo();
        let out = call(&mut ws, "graphcraft_create_measure", &json!({"name": "Big Orders", "table": "Sales", "expression": "CALCULATE(COUNTROWS(Sales), Sales[Order Quantity] >= 10)"}), "agent").unwrap();
        assert!(out.text.contains("Grand total"), "{}", out.text);
        assert!(ws.ds().measure("Sales.Big Orders").is_some());
        let err = call(&mut ws, "graphcraft_create_measure", &json!({"name": "Bad", "expression": "SUM(Nope[x])"}), "agent").unwrap_err();
        assert!(err.contains("unknown column"), "{err}");
        assert!(ws.ds().measure("Bad").is_none());
        call(&mut ws, "graphcraft_undo", &json!({}), "agent").unwrap();
        assert!(ws.ds().measure("Sales.Big Orders").is_none(), "undo removes a model edit");
    }

    #[test]
    fn evaluate_dax_grouped() {
        let mut ws = Workspace::demo();
        let out = call(&mut ws, "graphcraft_evaluate_dax", &json!({"expression": "[Sales YoY %]", "group_by": ["Territory.Continent"], "filters": [{"op":"eq","field":"Calendar.Year","value":2024}]}), "agent").unwrap();
        assert!(out.text.contains("Europe"), "{}", out.text);
        let out = call(&mut ws, "graphcraft_evaluate_dax", &json!({"expression": "COUNTROWS(Product)"}), "agent").unwrap();
        assert!(out.text.contains("= 12"), "{}", out.text);
    }

    #[test]
    fn every_visual_kind_renders() {
        let mut ws = Workspace::demo();
        let specs = [
            ("combo", json!({"category":["Calendar.Month"],"values":["Sales.Total Sales","Sales.Total Margin %"]})),
            ("treemap", json!({"category":["Product.Product"],"values":["Sales.Total Sales"]})),
            ("waterfall", json!({"category":["Territory.Continent"],"values":["Sales.Total Margin"]})),
            ("funnel", json!({"category":["Product.Product Subcategory"],"values":["Sales.Order Quantity"]})),
            ("gauge", json!({"values":["Sales.Total Sales","Sales.Total Cost"]})),
            ("matrix", json!({"category":["Territory.Continent"],"series":["Calendar.Year"],"values":["Sales.Total Margin %"]})),
            ("multi_row_card", json!({"category":["Territory.Continent"],"values":["Sales.Total Sales","Sales.Sales YoY %"]})),
            ("slicer", json!({"category":["Territory.Continent"]})),
        ];
        for (kind, fields) in specs {
            let out = call(&mut ws, "graphcraft_create_visual", &json!({"kind": kind, "fields": fields}), "agent")
                .unwrap_or_else(|e| panic!("{kind}: {e}"));
            let id = out.structured.unwrap()["visual_id"].as_str().unwrap().to_string();
            let scene = ws.visual_scene(&id, 420.0, 300.0).unwrap();
            assert!(scene.items.len() > 3, "{kind} rendered {} items", scene.items.len());
            assert!(!scene.hits.is_empty(), "{kind} has no hit targets");
        }
        let png = call(&mut ws, "graphcraft_render", &json!({}), "agent").unwrap().png.unwrap();
        assert_eq!(&png[1..4], b"PNG");
    }

    #[test]
    fn slicer_filters_other_visuals_not_itself() {
        let mut ws = Workspace::demo();
        let out = call(&mut ws, "graphcraft_create_visual", &json!({"kind":"slicer","fields":{"category":["Territory.Continent"]}}), "agent").unwrap();
        let sid = out.structured.unwrap()["visual_id"].as_str().unwrap().to_string();
        let total = |ws: &Workspace| -> f64 {
            ws.view_map()["v4"].series[0].values.iter().filter_map(|v| v.as_f64()).sum()
        };
        let before = total(&ws);
        call(&mut ws, "graphcraft_set_slicer", &json!({"visual_id": sid, "values": ["Europe"]}), "agent").unwrap();
        let after = total(&ws);
        assert!(after < before * 0.6, "{after} vs {before}");
        assert_eq!(ws.view_map()[&sid].categories.len(), 4, "the slicer keeps every value");
        call(&mut ws, "graphcraft_set_slicer", &json!({"visual_id": sid, "values": []}), "agent").unwrap();
        assert!((total(&ws) - before).abs() < 1e-6);
    }

    #[test]
    fn matrix_totals_are_evaluated_not_summed() {
        let mut ws = Workspace::demo();
        let out = call(&mut ws, "graphcraft_create_visual", &json!({"kind":"matrix","fields":{"category":["Territory.Continent"],"series":["Calendar.Year"],"values":["Sales.Total Margin %"]}}), "agent").unwrap();
        let id = out.structured.unwrap()["visual_id"].as_str().unwrap().to_string();
        let dv = ws.view_map()[&id].clone();
        let totals = dv.totals.expect("matrix has totals");
        let corner = totals.corner.unwrap().as_f64().unwrap();
        let overall = crate::dax_eval::evaluate(ws.ds(), "[Total Margin %]", &[]).unwrap().as_f64().unwrap();
        assert!((corner - overall).abs() < 1e-9, "corner {corner} vs {overall}");
        assert_eq!(totals.grand.len(), 2);
        assert_eq!(totals.rows.len(), dv.categories.len());
        assert!(totals.rows.iter().all(|v| v.as_f64().unwrap() < 1.0));
    }

    #[test]
    fn drill_down_and_up() {
        let mut ws = Workspace::demo();
        let out = call(&mut ws, "graphcraft_create_visual", &json!({"kind":"column","fields":{"category":["Calendar.Year","Calendar.Quarter","Calendar.Month"],"values":["Sales.Total Sales"]}}), "agent").unwrap();
        let id = out.structured.unwrap()["visual_id"].as_str().unwrap().to_string();
        call(&mut ws, "graphcraft_drill", &json!({"visual_id": id, "action": "enable"}), "agent").unwrap();
        assert_eq!(ws.view_map()[&id].categories.len(), 2);
        call(&mut ws, "graphcraft_drill", &json!({"visual_id": id, "action": "down", "value": "2024"}), "agent").unwrap();
        let dv = ws.view_map()[&id].clone();
        assert_eq!(dv.categories.len(), 4, "four quarters of 2024");
        let q_total: f64 = dv.series[0].values.iter().filter_map(|v| v.as_f64()).sum();
        let y = crate::dax_eval::evaluate(ws.ds(), "CALCULATE([Total Sales], 'Calendar'[Year] = 2024)", &[]).unwrap().as_f64().unwrap();
        assert!((q_total - y).abs() < 1e-3);
        call(&mut ws, "graphcraft_drill", &json!({"visual_id": id, "action": "down", "value": "Q1"}), "agent").unwrap();
        assert_eq!(ws.view_map()[&id].categories.len(), 3, "three months of Q1");
        assert!(call(&mut ws, "graphcraft_drill", &json!({"visual_id": id, "action": "down", "value": "Jan"}), "agent").is_err());
        call(&mut ws, "graphcraft_drill", &json!({"visual_id": id, "action": "up"}), "agent").unwrap();
        assert_eq!(ws.view_map()[&id].categories.len(), 4);
    }

    #[test]
    fn model_tools_round_trip() {
        let mut ws = Workspace::demo();
        call(&mut ws, "graphcraft_add_calculated_column", &json!({"table":"Sales","name":"Margin","expression":"Sales[Total Sales] - Sales[Total Cost]"}), "agent").unwrap();
        call(&mut ws, "graphcraft_transform_table", &json!({"table":"Territory","step":{"op":"text_transform","column":"Country","transform":"upper"}}), "agent").unwrap();
        let out = call(&mut ws, "graphcraft_list_steps", &json!({"table":"Territory"}), "agent").unwrap();
        assert!(out.text.contains("Table.TransformColumns"));
        let out = call(&mut ws, "graphcraft_query", &json!({"group_by":["Territory.Country"],"values":["Sum(Sales.Margin)"]}), "agent").unwrap();
        assert!(out.text.contains("GERMANY"), "{}", out.text);
        call(&mut ws, "graphcraft_remove_step", &json!({"table":"Territory","index":0}), "agent").unwrap();
        call(&mut ws, "graphcraft_bookmark", &json!({"action":"save","name":"All"}), "agent").unwrap();
        call(&mut ws, "graphcraft_set_page_filter", &json!({"field":"Territory.Continent","values":["Europe"]}), "agent").unwrap();
        call(&mut ws, "graphcraft_bookmark", &json!({"action":"apply","name":"All"}), "agent").unwrap();
        assert!(ws.dashboard.filters.is_empty());
        let out = call(&mut ws, "graphcraft_describe_dataset", &json!({}), "agent").unwrap();
        assert!(out.text.contains("calculated = ") && out.text.contains("*:1"), "{}", out.text);
    }
}
