//! Deterministic DAG execution for pipelines.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::time::Instant;

use graphcraft_lake::{ColumnDef, DataType, Lake, TableSchema, evaluate, truthy};
use serde_json::{Value, json};

use crate::util::{
    compare_values, expression_type, infer_type_from_values, now_ms, numeric, tuple_key, value_key,
};
use crate::{Node, NodeKind, NodeRun, Pipeline, PipelineRun};

#[derive(Clone)]
struct Frame {
    schema: TableSchema,
    rows: Vec<Vec<Value>>,
}

struct NodeOutput {
    frame: Frame,
    rows_in: usize,
    rows_out: usize,
}

/// Execute a pipeline in topological order, recording per-node stats and
/// previews. A failing node marks its downstream nodes `skipped`; independent
/// branches still run. The run status is `error` if any node failed.
pub fn run(lake: &Lake, pipeline: &Pipeline) -> PipelineRun {
    // Node JSON may arrive without an id (the Studio contract makes it
    // optional); assign stable ids before doing graph work.
    let normalized;
    let pipeline = if pipeline.nodes.iter().any(|node| node.id.trim().is_empty()) {
        normalized = assign_missing_ids(pipeline);
        &normalized
    } else {
        pipeline
    };
    let started_at = now_ms();
    let order = match topo_order(pipeline) {
        Ok(order) => order,
        Err(message) => {
            let nodes = pipeline
                .nodes
                .iter()
                .map(|node| skipped_run(node, None))
                .collect();
            return PipelineRun {
                pipeline_id: pipeline.id.clone(),
                status: "error".to_string(),
                started_at,
                finished_at: now_ms(),
                nodes,
                message: Some(message),
            };
        }
    };

    let mut frames: HashMap<String, Frame> = HashMap::new();
    let mut statuses: HashMap<String, String> = HashMap::new();
    let mut runs: HashMap<String, NodeRun> = HashMap::new();
    let mut errors: Vec<String> = Vec::new();

    for index in order {
        let node = &pipeline.nodes[index];
        let deps = dependencies(node);
        let failed_dep = deps.iter().find(|id| {
            statuses
                .get(id.as_str())
                .map(|status| status != "ok")
                .unwrap_or(true)
        });
        if let Some(dep_id) = failed_dep {
            let upstream = pipeline
                .nodes
                .iter()
                .find(|candidate| &candidate.id == dep_id)
                .map(Node::display_name)
                .unwrap_or(dep_id);
            let message = format!(
                "upstream node \"{upstream}\" did not succeed, so node \"{}\" was skipped",
                node.display_name()
            );
            statuses.insert(node.id.clone(), "skipped".to_string());
            runs.insert(node.id.clone(), skipped_run(node, Some(message)));
            continue;
        }

        let started = Instant::now();
        let rows_in = if node.kind == NodeKind::Source {
            0
        } else {
            dependencies(node)
                .iter()
                .filter_map(|id| frames.get(id))
                .map(|frame| frame.rows.len())
                .sum()
        };
        match execute_node(lake, node, &frames) {
            Ok(output) => {
                let ms = started.elapsed().as_millis() as u64;
                let preview = output.frame.rows.iter().take(20).cloned().collect();
                let run = NodeRun {
                    node_id: node.id.clone(),
                    name: node.display_name().to_string(),
                    kind: node.kind.slug().to_string(),
                    status: "ok".to_string(),
                    rows_in: output.rows_in,
                    rows_out: output.rows_out,
                    ms,
                    error: None,
                    preview,
                };
                frames.insert(node.id.clone(), output.frame);
                statuses.insert(node.id.clone(), "ok".to_string());
                runs.insert(node.id.clone(), run);
            }
            Err(message) => {
                let ms = started.elapsed().as_millis() as u64;
                let message = format!(
                    "node \"{}\" ({}): {}",
                    node.display_name(),
                    node.kind.slug(),
                    message
                );
                errors.push(message.clone());
                statuses.insert(node.id.clone(), "error".to_string());
                runs.insert(
                    node.id.clone(),
                    NodeRun {
                        node_id: node.id.clone(),
                        name: node.display_name().to_string(),
                        kind: node.kind.slug().to_string(),
                        status: "error".to_string(),
                        rows_in,
                        rows_out: 0,
                        ms,
                        error: Some(message),
                        preview: Vec::new(),
                    },
                );
            }
        }
    }

    let nodes = pipeline
        .nodes
        .iter()
        .map(|node| {
            runs.remove(&node.id)
                .unwrap_or_else(|| skipped_run(node, None))
        })
        .collect();
    PipelineRun {
        pipeline_id: pipeline.id.clone(),
        status: if errors.is_empty() { "ok" } else { "error" }.to_string(),
        started_at,
        finished_at: now_ms(),
        nodes,
        message: if errors.is_empty() {
            None
        } else {
            Some(errors.join("; "))
        },
    }
}

fn assign_missing_ids(pipeline: &Pipeline) -> Pipeline {
    let mut clone = pipeline.clone();
    let mut used: HashSet<String> = clone
        .nodes
        .iter()
        .map(|node| node.id.clone())
        .filter(|id| !id.trim().is_empty())
        .collect();
    for (index, node) in clone.nodes.iter_mut().enumerate() {
        if node.id.trim().is_empty() {
            let mut id = format!("node_{}", index + 1);
            let mut counter = 2;
            while used.contains(&id) {
                id = format!("node_{}_{counter}", index + 1);
                counter += 1;
            }
            used.insert(id.clone());
            node.id = id;
        }
    }
    clone
}

fn skipped_run(node: &Node, error: Option<String>) -> NodeRun {
    NodeRun {
        node_id: node.id.clone(),
        name: node.display_name().to_string(),
        kind: node.kind.slug().to_string(),
        status: "skipped".to_string(),
        rows_in: 0,
        rows_out: 0,
        ms: 0,
        error,
        preview: Vec::new(),
    }
}

/// `inputs` plus the explicit join partner, in a stable order.
fn dependencies(node: &Node) -> Vec<String> {
    let mut deps = node.inputs.clone();
    if node.kind == NodeKind::Join
        && let Some(with) = node.config.get("with").and_then(Value::as_str)
        && !with.trim().is_empty()
        && !deps.iter().any(|id| id == with)
    {
        deps.push(with.to_string());
    }
    deps
}

/// Kahn topological sort, stable in the pipeline's node order. Every input must
/// name an existing node, and joins must name a real partner.
fn topo_order(pipeline: &Pipeline) -> Result<Vec<usize>, String> {
    let mut index_by_id: HashMap<&str, usize> = HashMap::new();
    for (index, node) in pipeline.nodes.iter().enumerate() {
        if node.id.trim().is_empty() {
            return Err(format!(
                "node \"{}\" (at position {index}) has no id",
                node.display_name()
            ));
        }
        if index_by_id.insert(node.id.as_str(), index).is_some() {
            return Err(format!("duplicate node id \"{}\"", node.id));
        }
    }

    let count = pipeline.nodes.len();
    let mut indegree = vec![0usize; count];
    let mut dependents: Vec<Vec<usize>> = vec![Vec::new(); count];
    for (index, node) in pipeline.nodes.iter().enumerate() {
        let mut seen = HashSet::new();
        for dep in dependencies(node) {
            if dep == node.id {
                return Err(format!(
                    "node \"{}\" ({}) cannot depend on itself",
                    node.display_name(),
                    node.kind.slug()
                ));
            }
            let Some(&dep_index) = index_by_id.get(dep.as_str()) else {
                return Err(format!(
                    "node \"{}\" ({}) references unknown input \"{dep}\"",
                    node.display_name(),
                    node.kind.slug()
                ));
            };
            if seen.insert(dep_index) {
                indegree[index] += 1;
                dependents[dep_index].push(index);
            }
        }
    }

    let mut ready: BTreeSet<usize> = indegree
        .iter()
        .enumerate()
        .filter(|(_, degree)| **degree == 0)
        .map(|(index, _)| index)
        .collect();
    let mut order = Vec::with_capacity(count);
    while let Some(index) = ready.pop_first() {
        order.push(index);
        for &dependent in &dependents[index] {
            indegree[dependent] -= 1;
            if indegree[dependent] == 0 {
                ready.insert(dependent);
            }
        }
    }
    if order.len() != count {
        let stuck = indegree
            .iter()
            .enumerate()
            .find(|(_, degree)| **degree > 0)
            .map(|(index, _)| index)
            .unwrap_or(0);
        return Err(format!(
            "pipeline contains a cycle involving node \"{}\"",
            pipeline.nodes[stuck].display_name()
        ));
    }
    Ok(order)
}

fn execute_node(
    lake: &Lake,
    node: &Node,
    frames: &HashMap<String, Frame>,
) -> Result<NodeOutput, String> {
    match node.kind {
        NodeKind::Source => source(lake, node),
        NodeKind::Filter => filter(node, frames),
        NodeKind::Select => select(node, frames),
        NodeKind::Derive => derive(node, frames),
        NodeKind::Aggregate => aggregate(node, frames),
        NodeKind::Join => join(node, frames),
        NodeKind::Dedupe => dedupe(node, frames),
        NodeKind::Sort => sort(node, frames),
        NodeKind::Limit => limit(node, frames),
        NodeKind::Sink => sink(lake, node, frames),
    }
}

fn one_input<'a>(node: &Node, frames: &'a HashMap<String, Frame>) -> Result<&'a Frame, String> {
    if node.inputs.len() != 1 {
        return Err(format!(
            "expects exactly one input node, got {}",
            node.inputs.len()
        ));
    }
    let id = &node.inputs[0];
    frames
        .get(id)
        .ok_or_else(|| format!("input node \"{id}\" has no frame"))
}

fn config_str<'a>(node: &'a Node, key: &str) -> Result<&'a str, String> {
    node.config
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| format!("config.{key} must be a non-empty string"))
}

fn config_usize(node: &Node, key: &str) -> Result<usize, String> {
    let value = node
        .config
        .get(key)
        .ok_or_else(|| format!("config.{key} is required"))?;
    if let Some(number) = value.as_u64() {
        return Ok(number as usize);
    }
    if let Some(text) = value.as_str()
        && let Ok(number) = text.trim().parse::<usize>()
    {
        return Ok(number);
    }
    Err(format!("config.{key} must be a non-negative integer"))
}

fn source(lake: &Lake, node: &Node) -> Result<NodeOutput, String> {
    let database = config_str(node, "database")?;
    let table = config_str(node, "table")?;
    if !lake.table_exists(database, table) {
        return Err(format!(
            "source table \"{database}.{table}\" does not exist"
        ));
    }
    let limit = node
        .config
        .get("limit")
        .and_then(Value::as_u64)
        .unwrap_or(0) as usize;
    let data = if limit > 0 {
        lake.read_limit(database, table, limit)
    } else {
        lake.read(database, table)
    }
    .map_err(|err| err.message())?;
    let rows_out = data.rows.len();
    Ok(NodeOutput {
        frame: Frame {
            schema: data.schema,
            rows: data.rows,
        },
        rows_in: 0,
        rows_out,
    })
}

fn filter(node: &Node, frames: &HashMap<String, Frame>) -> Result<NodeOutput, String> {
    let input = one_input(node, frames)?;
    let expr = config_str(node, "expr")?;
    let mut rows = Vec::new();
    for (index, row) in input.rows.iter().enumerate() {
        let value = evaluate(expr, &input.schema, row)
            .map_err(|err| format!("row {index}: {}", err.message()))?;
        if truthy(&value) {
            rows.push(row.clone());
        }
    }
    let rows_out = rows.len();
    Ok(NodeOutput {
        frame: Frame {
            schema: input.schema.clone(),
            rows,
        },
        rows_in: input.rows.len(),
        rows_out,
    })
}

fn select(node: &Node, frames: &HashMap<String, Frame>) -> Result<NodeOutput, String> {
    let input = one_input(node, frames)?;
    let specs = node
        .config
        .get("columns")
        .and_then(Value::as_array)
        .ok_or_else(|| "config.columns must be an array".to_string())?;
    if specs.is_empty() {
        return Err("config.columns must not be empty".to_string());
    }
    let mut columns = Vec::with_capacity(specs.len());
    for (position, spec) in specs.iter().enumerate() {
        let name = spec
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .ok_or_else(|| format!("columns[{position}].name must be a non-empty string"))?;
        let expr = spec
            .get("expr")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|expr| !expr.is_empty())
            .unwrap_or(name);
        columns.push((name.to_string(), expr.to_string()));
    }

    let mut rows = Vec::with_capacity(input.rows.len());
    for (row_index, row) in input.rows.iter().enumerate() {
        let mut out = Vec::with_capacity(columns.len());
        for (name, expr) in &columns {
            let value = evaluate(expr, &input.schema, row)
                .map_err(|err| format!("row {row_index}, column \"{name}\": {}", err.message()))?;
            out.push(value);
        }
        rows.push(out);
    }

    let schema = TableSchema::new(
        columns
            .iter()
            .enumerate()
            .map(|(index, (name, expr))| {
                let values: Vec<&Value> = rows.iter().map(|row| &row[index]).collect();
                let data_type = if values.iter().all(|value| value.is_null()) {
                    expression_type(expr, &input.schema)
                } else {
                    infer_type_from_values(values.iter().copied())
                };
                ColumnDef {
                    name: name.clone(),
                    data_type,
                    nullable: values.is_empty() || values.iter().any(|value| value.is_null()),
                }
            })
            .collect(),
    );
    let rows_out = rows.len();
    Ok(NodeOutput {
        frame: Frame { schema, rows },
        rows_in: input.rows.len(),
        rows_out,
    })
}

fn derive(node: &Node, frames: &HashMap<String, Frame>) -> Result<NodeOutput, String> {
    let input = one_input(node, frames)?;
    let name = config_str(node, "name")?;
    let expr = config_str(node, "expr")?;

    let existing = input
        .schema
        .column(name)
        .map(|(index, column)| (index, column.data_type));

    let mut rows = Vec::with_capacity(input.rows.len());
    let mut values = Vec::with_capacity(input.rows.len());
    for (row_index, row) in input.rows.iter().enumerate() {
        let value = evaluate(expr, &input.schema, row)
            .map_err(|err| format!("row {row_index}: {}", err.message()))?;
        values.push(value.clone());
        let mut out = row.clone();
        match existing.as_ref().map(|(index, _)| *index) {
            Some(index) => out[index] = value,
            None => out.push(value),
        }
        rows.push(out);
    }

    let data_type = if values.iter().all(Value::is_null) {
        existing
            .as_ref()
            .map(|(_, data_type)| *data_type)
            .unwrap_or_else(|| expression_type(expr, &input.schema))
    } else {
        infer_type_from_values(values.iter())
    };
    let nullable = values.is_empty() || values.iter().any(Value::is_null);

    let mut columns = input.schema.columns.clone();
    match existing.as_ref().map(|(index, _)| *index) {
        Some(index) => {
            columns[index].data_type = data_type;
            columns[index].nullable = nullable;
        }
        None => columns.push(ColumnDef {
            name: name.to_string(),
            data_type,
            nullable,
        }),
    }
    let rows_out = rows.len();
    Ok(NodeOutput {
        frame: Frame {
            schema: TableSchema::new(columns),
            rows,
        },
        rows_in: input.rows.len(),
        rows_out,
    })
}

#[derive(Clone)]
struct Aggregation {
    name: String,
    func: String,
    expr: String,
}

fn aggregate(node: &Node, frames: &HashMap<String, Frame>) -> Result<NodeOutput, String> {
    let input = one_input(node, frames)?;
    let group_by: Vec<String> = match node.config.get("group_by") {
        Some(Value::Array(values)) => {
            let mut group_by = Vec::with_capacity(values.len());
            for value in values {
                group_by.push(
                    value
                        .as_str()
                        .map(str::trim)
                        .filter(|value| !value.is_empty())
                        .ok_or_else(|| {
                            "config.group_by entries must be non-empty strings".to_string()
                        })?
                        .to_string(),
                );
            }
            group_by
        }
        Some(Value::Null) | None => Vec::new(),
        Some(_) => return Err("config.group_by must be an array of column names".to_string()),
    };

    let specs = node
        .config
        .get("aggregations")
        .and_then(Value::as_array)
        .ok_or_else(|| "config.aggregations must be an array".to_string())?;
    if specs.is_empty() {
        return Err("config.aggregations must not be empty".to_string());
    }
    let mut aggregations = Vec::with_capacity(specs.len());
    for (position, spec) in specs.iter().enumerate() {
        let name = spec
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .ok_or_else(|| format!("aggregations[{position}].name must be a non-empty string"))?;
        let func = spec
            .get("func")
            .and_then(Value::as_str)
            .map(|func| func.trim().to_ascii_lowercase())
            .filter(|func| !func.is_empty())
            .ok_or_else(|| format!("aggregations[{position}].func must be a non-empty string"))?;
        let expr = spec
            .get("expr")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|expr| !expr.is_empty())
            .unwrap_or("*")
            .to_string();
        aggregations.push(Aggregation {
            name: name.to_string(),
            func,
            expr,
        });
    }

    struct Group {
        key_values: Vec<Value>,
        rows: Vec<usize>,
    }

    let mut order: Vec<String> = Vec::new();
    let mut groups: HashMap<String, Group> = HashMap::new();
    for (row_index, row) in input.rows.iter().enumerate() {
        let mut key_values = Vec::with_capacity(group_by.len());
        for expr in &group_by {
            let value = evaluate(expr, &input.schema, row).map_err(|err| {
                format!("row {row_index}, group by \"{expr}\": {}", err.message())
            })?;
            key_values.push(value);
        }
        let key = tuple_key(&key_values);
        let entry = groups.entry(key.clone()).or_insert_with(|| {
            order.push(key);
            Group {
                key_values,
                rows: Vec::new(),
            }
        });
        entry.rows.push(row_index);
    }

    let aggregation_count = aggregations.len();
    let mut agg_values: Vec<Vec<Value>> = vec![Vec::new(); aggregation_count];
    let mut group_values: Vec<Vec<Value>> = vec![Vec::new(); group_by.len()];
    let mut rows = Vec::with_capacity(groups.len());
    for key in &order {
        let group = groups
            .remove(key)
            .ok_or_else(|| "internal aggregation group disappeared".to_string())?;
        let mut row = group.key_values.clone();
        for (position, key_value) in group.key_values.iter().enumerate() {
            group_values[position].push(key_value.clone());
        }
        for (position, aggregation) in aggregations.iter().enumerate() {
            let value = aggregate_value(aggregation, &group.rows, input)?;
            agg_values[position].push(value.clone());
            row.push(value);
        }
        rows.push(row);
    }

    let mut columns = Vec::with_capacity(group_by.len() + aggregation_count);
    for (position, expr) in group_by.iter().enumerate() {
        let values = &group_values[position];
        let data_type = if values.iter().all(Value::is_null) {
            expression_type(expr, &input.schema)
        } else {
            infer_type_from_values(values.iter())
        };
        columns.push(ColumnDef {
            name: expr.clone(),
            data_type,
            nullable: values.is_empty() || values.iter().any(Value::is_null),
        });
    }
    for (position, aggregation) in aggregations.iter().enumerate() {
        let values = &agg_values[position];
        let data_type = if values.iter().all(Value::is_null) {
            fallback_aggregate_type(&aggregation.func, &aggregation.expr, &input.schema)
        } else {
            infer_type_from_values(values.iter())
        };
        columns.push(ColumnDef {
            name: aggregation.name.clone(),
            data_type,
            nullable: values.is_empty() || values.iter().any(Value::is_null),
        });
    }

    let rows_out = rows.len();
    Ok(NodeOutput {
        frame: Frame {
            schema: TableSchema::new(columns),
            rows,
        },
        rows_in: input.rows.len(),
        rows_out,
    })
}

fn fallback_aggregate_type(func: &str, expr: &str, schema: &TableSchema) -> DataType {
    match func {
        "count" | "count_distinct" => DataType::Int64,
        "avg" => DataType::Float64,
        "sum" => match schema.column(expr.trim().trim_matches('"')) {
            Some((_, column))
                if matches!(column.data_type, DataType::Int64 | DataType::Float64) =>
            {
                column.data_type
            }
            _ => DataType::Float64,
        },
        _ => expression_type(expr, schema),
    }
}

fn aggregate_value(
    aggregation: &Aggregation,
    row_indexes: &[usize],
    frame: &Frame,
) -> Result<Value, String> {
    let func = aggregation.func.as_str();
    if func == "count" && (aggregation.expr == "*" || aggregation.expr.trim().is_empty()) {
        return Ok(json!(row_indexes.len() as u64));
    }

    let mut values = Vec::with_capacity(row_indexes.len());
    for row_index in row_indexes {
        let value =
            evaluate(&aggregation.expr, &frame.schema, &frame.rows[*row_index]).map_err(|err| {
                format!(
                    "aggregation \"{}\" row {row_index}: {}",
                    aggregation.name,
                    err.message()
                )
            })?;
        values.push(value);
    }
    let non_null: Vec<&Value> = values.iter().filter(|value| !value.is_null()).collect();

    match func {
        "count" => Ok(json!(non_null.len() as u64)),
        "count_distinct" => {
            let mut distinct = HashSet::new();
            for value in non_null {
                distinct.insert(value_key(value));
            }
            Ok(json!(distinct.len() as u64))
        }
        "sum" => {
            if non_null.is_empty() {
                return Ok(Value::Null);
            }
            let mut total = 0.0f64;
            let mut int_total = 0i64;
            let mut all_int = true;
            for value in &non_null {
                let (number, is_int) = numeric(value).ok_or_else(|| {
                    format!(
                        "aggregation \"{}\": sum expects numeric values, found {}",
                        aggregation.name, value
                    )
                })?;
                total += number;
                if is_int {
                    int_total += number as i64;
                } else {
                    all_int = false;
                }
            }
            if all_int {
                Ok(json!(int_total))
            } else {
                Ok(json!(total))
            }
        }
        "avg" => {
            if non_null.is_empty() {
                return Ok(Value::Null);
            }
            let mut total = 0.0f64;
            for value in &non_null {
                let (number, _) = numeric(value).ok_or_else(|| {
                    format!(
                        "aggregation \"{}\": avg expects numeric values, found {}",
                        aggregation.name, value
                    )
                })?;
                total += number;
            }
            Ok(json!(total / non_null.len() as f64))
        }
        "min" | "max" => {
            if non_null.is_empty() {
                return Ok(Value::Null);
            }
            let mut best = non_null[0];
            for value in non_null.iter().skip(1) {
                let ordering = compare_values(value, best);
                let better = if func == "min" {
                    ordering == std::cmp::Ordering::Less
                } else {
                    ordering == std::cmp::Ordering::Greater
                };
                if better {
                    best = value;
                }
            }
            Ok(best.clone())
        }
        other => Err(format!(
            "aggregation \"{}\" uses unknown function \"{other}\"",
            aggregation.name
        )),
    }
}

fn join(node: &Node, frames: &HashMap<String, Frame>) -> Result<NodeOutput, String> {
    if node.inputs.is_empty() {
        return Err("join requires a left input node".to_string());
    }
    let left_id = &node.inputs[0];
    let left = frames
        .get(left_id)
        .ok_or_else(|| format!("left input node \"{left_id}\" has no frame"))?;
    let right_id = node
        .config
        .get("with")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .or_else(|| node.inputs.get(1).cloned())
        .ok_or_else(|| {
            "join requires config.with naming the right node (or a second input)".to_string()
        })?;
    if &right_id == left_id {
        return Err("join cannot use the same node on both sides".to_string());
    }
    let right = frames
        .get(&right_id)
        .ok_or_else(|| format!("right input node \"{right_id}\" has no frame"))?;

    let how = node
        .config
        .get("how")
        .and_then(Value::as_str)
        .map(|how| how.trim().to_ascii_lowercase())
        .unwrap_or_else(|| "inner".to_string());
    let left_join = match how.as_str() {
        "inner" => false,
        "left" | "left outer" | "leftouter" => true,
        other => {
            return Err(format!(
                "join how \"{other}\" is not supported; use \"inner\" or \"left\""
            ));
        }
    };

    let on = node
        .config
        .get("on")
        .and_then(Value::as_array)
        .ok_or_else(|| "config.on must be an array of {left,right} pairs".to_string())?;
    if on.is_empty() {
        return Err("config.on must contain at least one equi-key pair".to_string());
    }
    let mut key_indexes = Vec::with_capacity(on.len());
    for (position, pair) in on.iter().enumerate() {
        let left_name = pair
            .get("left")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| format!("on[{position}].left must be a non-empty string"))?;
        let right_name = pair
            .get("right")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| format!("on[{position}].right must be a non-empty string"))?;
        let (left_index, _) = left.schema.column(left_name).ok_or_else(|| {
            format!("join key \"{left_name}\" is not a column of node \"{left_id}\"")
        })?;
        let (right_index, _) = right.schema.column(right_name).ok_or_else(|| {
            format!("join key \"{right_name}\" is not a column of node \"{right_id}\"")
        })?;
        key_indexes.push((left_index, right_index));
    }

    let mut right_rows: HashMap<String, Vec<usize>> = HashMap::new();
    for (row_index, row) in right.rows.iter().enumerate() {
        let key_values: Vec<&Value> = key_indexes
            .iter()
            .map(|(_, right_index)| &row[*right_index])
            .collect();
        right_rows
            .entry(tuple_key_values(&key_values))
            .or_default()
            .push(row_index);
    }

    let mut columns: Vec<ColumnDef> = left.schema.columns.clone();
    let mut used: HashSet<String> = columns
        .iter()
        .map(|column| column.name.to_ascii_lowercase())
        .collect();
    let mut right_columns: Vec<(usize, String)> = Vec::with_capacity(right.schema.columns.len());
    for (index, column) in right.schema.columns.iter().enumerate() {
        let mut name = column.name.clone();
        if used.contains(&name.to_ascii_lowercase()) {
            let base = format!("{}_right", column.name);
            name = base.clone();
            let mut counter = 2;
            while used.contains(&name.to_ascii_lowercase()) {
                name = format!("{base}{counter}");
                counter += 1;
            }
        }
        used.insert(name.to_ascii_lowercase());
        columns.push(ColumnDef {
            name: name.clone(),
            data_type: column.data_type,
            nullable: column.nullable || left_join,
        });
        right_columns.push((index, name));
    }

    let mut rows = Vec::new();
    for left_row in &left.rows {
        let key_values: Vec<&Value> = key_indexes
            .iter()
            .map(|(left_index, _)| &left_row[*left_index])
            .collect();
        let key = tuple_key_values(&key_values);
        match right_rows.get(&key) {
            Some(matches) if !matches.is_empty() => {
                for right_index in matches {
                    let mut out = left_row.clone();
                    let right_row = &right.rows[*right_index];
                    for (column_index, _) in &right_columns {
                        out.push(right_row[*column_index].clone());
                    }
                    rows.push(out);
                }
            }
            _ if left_join => {
                let mut out = left_row.clone();
                out.extend(right_columns.iter().map(|_| Value::Null));
                rows.push(out);
            }
            _ => {}
        }
    }

    let rows_out = rows.len();
    Ok(NodeOutput {
        frame: Frame {
            schema: TableSchema::new(columns),
            rows,
        },
        rows_in: left.rows.len() + right.rows.len(),
        rows_out,
    })
}

fn tuple_key_values(values: &[&Value]) -> String {
    values
        .iter()
        .map(|value| value_key(value))
        .collect::<Vec<_>>()
        .join("\u{1f}")
}

fn dedupe(node: &Node, frames: &HashMap<String, Frame>) -> Result<NodeOutput, String> {
    let input = one_input(node, frames)?;
    let keys: Vec<String> = match node.config.get("keys") {
        Some(Value::Array(values)) if !values.is_empty() => {
            let mut keys = Vec::with_capacity(values.len());
            for value in values {
                keys.push(
                    value
                        .as_str()
                        .map(str::trim)
                        .filter(|value| !value.is_empty())
                        .ok_or_else(|| "config.keys entries must be non-empty strings".to_string())?
                        .to_string(),
                );
            }
            keys
        }
        Some(Value::Array(_)) | Some(Value::Null) | None => input
            .schema
            .columns
            .iter()
            .map(|column| column.name.clone())
            .collect(),
        Some(_) => return Err("config.keys must be an array of column names".to_string()),
    };

    let mut seen = HashSet::new();
    let mut rows = Vec::new();
    for (row_index, row) in input.rows.iter().enumerate() {
        let mut values = Vec::with_capacity(keys.len());
        for key in &keys {
            let value = evaluate(key, &input.schema, row).map_err(|err| {
                format!("row {row_index}, dedupe key \"{key}\": {}", err.message())
            })?;
            values.push(value);
        }
        if seen.insert(tuple_key(&values)) {
            rows.push(row.clone());
        }
    }
    let rows_out = rows.len();
    Ok(NodeOutput {
        frame: Frame {
            schema: input.schema.clone(),
            rows,
        },
        rows_in: input.rows.len(),
        rows_out,
    })
}

fn sort(node: &Node, frames: &HashMap<String, Frame>) -> Result<NodeOutput, String> {
    let input = one_input(node, frames)?;
    let specs = node
        .config
        .get("by")
        .and_then(Value::as_array)
        .ok_or_else(|| "config.by must be an array of {expr,desc} objects".to_string())?;
    if specs.is_empty() {
        return Err("config.by must not be empty".to_string());
    }
    let mut keys = Vec::with_capacity(specs.len());
    for (position, spec) in specs.iter().enumerate() {
        let expr = spec
            .get("expr")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| format!("by[{position}].expr must be a non-empty string"))?;
        let desc = spec.get("desc").and_then(Value::as_bool).unwrap_or(false);
        keys.push((expr.to_string(), desc));
    }

    let mut keyed: Vec<(Vec<Value>, usize)> = Vec::with_capacity(input.rows.len());
    for (row_index, row) in input.rows.iter().enumerate() {
        let mut values = Vec::with_capacity(keys.len());
        for (expr, _) in &keys {
            let value = evaluate(expr, &input.schema, row).map_err(|err| {
                format!("row {row_index}, sort key \"{expr}\": {}", err.message())
            })?;
            values.push(value);
        }
        keyed.push((values, row_index));
    }
    keyed.sort_by(|left, right| {
        for (position, (_, desc)) in keys.iter().enumerate() {
            let ordering = sort_compare(&left.0[position], &right.0[position], *desc);
            if ordering != std::cmp::Ordering::Equal {
                return ordering;
            }
        }
        left.1.cmp(&right.1)
    });
    let rows: Vec<Vec<Value>> = keyed
        .into_iter()
        .map(|(_, row_index)| input.rows[row_index].clone())
        .collect();
    let rows_out = rows.len();
    Ok(NodeOutput {
        frame: Frame {
            schema: input.schema.clone(),
            rows,
        },
        rows_in: input.rows.len(),
        rows_out,
    })
}

fn sort_compare(left: &Value, right: &Value, desc: bool) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    match (left.is_null(), right.is_null()) {
        (true, true) => Ordering::Equal,
        // Nulls always sort last, regardless of direction.
        (true, false) => Ordering::Greater,
        (false, true) => Ordering::Less,
        (false, false) => {
            let ordering = compare_values(left, right);
            if desc { ordering.reverse() } else { ordering }
        }
    }
}

fn limit(node: &Node, frames: &HashMap<String, Frame>) -> Result<NodeOutput, String> {
    let input = one_input(node, frames)?;
    let n = config_usize(node, "n")?;
    let mut rows = input.rows.clone();
    rows.truncate(n);
    let rows_out = rows.len();
    Ok(NodeOutput {
        frame: Frame {
            schema: input.schema.clone(),
            rows,
        },
        rows_in: input.rows.len(),
        rows_out,
    })
}

fn sink(lake: &Lake, node: &Node, frames: &HashMap<String, Frame>) -> Result<NodeOutput, String> {
    let input = one_input(node, frames)?;
    let database = config_str(node, "database")?;
    let table = config_str(node, "table")?;
    if !lake.table_exists(database, table) {
        let auto = node
            .config
            .get("auto_create")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if !auto {
            return Err(format!(
                "sink table \"{database}.{table}\" does not exist; create it before running the pipeline"
            ));
        }
        // A planned pipeline can materialise its own target from the exact
        // output schema, which keeps natural-language runs one click.
        lake.create_table(database, table, input.schema.clone())
            .map_err(|err| err.message())?;
    }
    let mode = node
        .config
        .get("mode")
        .and_then(Value::as_str)
        .unwrap_or("append")
        .trim()
        .to_ascii_lowercase();
    if mode != "append" && mode != "overwrite" {
        return Err(format!(
            "sink mode \"{mode}\" is not supported; use \"append\" or \"overwrite\""
        ));
    }

    let target = lake
        .describe(database, table)
        .map_err(|err| err.message())?;
    let mut mapping: Vec<Option<usize>> = Vec::with_capacity(target.columns.len());
    for column in &target.columns {
        match input.schema.column(&column.name) {
            Some((index, _)) => mapping.push(Some(index)),
            None if column.nullable => mapping.push(None),
            None => {
                return Err(format!(
                    "target table \"{database}.{table}\" column \"{}\" has no source column and is not nullable",
                    column.name
                ));
            }
        }
    }
    let rows: Vec<Vec<Value>> = input
        .rows
        .iter()
        .map(|row| {
            mapping
                .iter()
                .map(|index| index.map(|index| row[index].clone()).unwrap_or(Value::Null))
                .collect()
        })
        .collect();

    let rows_in = input.rows.len();
    let written = if mode == "overwrite" {
        let result = lake
            .overwrite(database, table, rows)
            .map_err(|err| err.message())?;
        result.rows
    } else if rows.is_empty() {
        0
    } else {
        let result = lake
            .append(database, table, rows)
            .map_err(|err| err.message())?;
        result.rows
    };

    Ok(NodeOutput {
        frame: input.clone(),
        rows_in,
        rows_out: written,
    })
}
