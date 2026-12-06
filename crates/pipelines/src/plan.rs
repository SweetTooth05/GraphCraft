//! Deterministic natural-language planner.
//!
//! This is deliberately a fallback, not a model: it only ever emits tables and
//! columns that exist in the lake catalog, and it fails with a clear error when
//! it cannot ground a request. The returned pipeline is **not** persisted and
//! no sink table is created; the caller (Studio or the agent) decides whether
//! to save it. If the prompt does not name an existing target table the sink
//! points at `<source-table>_summary`, which must be created before running.

use std::collections::{HashMap, HashSet};

use graphcraft_lake::{ColumnDef, DataType, Lake, TableInfo};
use serde_json::{Value, json};

use crate::util::{now_ms, slugify};
use crate::{Node, NodeKind, Pipeline, PipelineError};

/// Build a pipeline from a plain-English request using only catalog names.
pub fn plan(lake: &Lake, prompt: &str) -> Result<Pipeline, PipelineError> {
    let prompt = prompt.trim();
    if prompt.is_empty() {
        return Err(PipelineError::new("pipeline prompt must not be empty"));
    }
    let lower = prompt.to_lowercase();
    let catalog = load_catalog(lake)?;
    if catalog.is_empty() {
        return Err(PipelineError::new(
            "the lake has no tables to plan from; create a table first",
        ));
    }
    let source = pick_table(&catalog, &lower).ok_or_else(|| {
        let names = catalog
            .iter()
            .map(|table| format!("{}.{}", table.database, table.name))
            .collect::<Vec<_>>()
            .join(", ");
        PipelineError::new(format!(
            "could not match the prompt to a real table; available tables: {names}"
        ))
    })?;

    let schema = &source.schema;
    let filter = parse_filter(schema, prompt)?;
    let bucket = time_bucket(&lower);
    let date_column: Option<&ColumnDef> = if bucket.is_some() {
        Some(find_date_column(schema).ok_or_else(|| {
            PipelineError::new(format!(
                "the prompt asks for a {} bucket but table \"{}.{}\" has no date or timestamp column",
                bucket.unwrap(),
                source.database,
                source.name
            ))
        })?)
    } else {
        None
    };
    let groups = find_group_columns(
        schema,
        &lower,
        pick_metric(schema, &lower).map(|column| column.name.as_str()),
    );
    let metric = pick_metric(schema, &lower);
    let aggregate_requested = bucket.is_some() || !groups.is_empty() || wants_aggregate(&lower);
    let top = parse_top(&lower);
    let direction_desc = !(mentions_word(&lower, "lowest")
        || mentions_word(&lower, "bottom")
        || mentions_word(&lower, "ascending"));

    let mut nodes = Vec::new();
    let mut counter: HashMap<&'static str, usize> = HashMap::new();
    let mut push =
        |kind: NodeKind, name: &str, inputs: Vec<String>, config: Value, nodes: &mut Vec<Node>| {
            let count = counter.entry(kind.slug()).or_insert(0);
            *count += 1;
            let id = if *count == 1 {
                kind.slug().to_string()
            } else {
                format!("{}_{}", kind.slug(), count)
            };
            let position = nodes.len();
            nodes.push(Node::new(
                id,
                name,
                kind,
                inputs,
                config,
                40.0 + position as f32 * 200.0,
                90.0,
            ));
        };

    push(
        NodeKind::Source,
        "Source",
        Vec::new(),
        json!({
            "database": source.database.as_str(),
            "table": source.name.as_str(),
            "limit": 100000
        }),
        &mut nodes,
    );
    let mut last = vec!["source".to_string()];

    if let Some(expr) = &filter {
        push(
            NodeKind::Filter,
            "Filter",
            last.clone(),
            json!({ "expr": expr }),
            &mut nodes,
        );
        last = vec!["filter".to_string()];
    }

    let mut bucket_name = None;
    if let Some(bucket) = bucket
        && let Some(date) = date_column
    {
        let name = bucket;
        push(
            NodeKind::Derive,
            "Date bucket",
            last.clone(),
            json!({
                "name": name,
                "expr": format!("date_trunc('{bucket}', {})", date.name)
            }),
            &mut nodes,
        );
        last = vec!["derive".to_string()];
        bucket_name = Some(name.to_string());
    }

    let mut aggregate_name: Option<String> = None;
    if aggregate_requested {
        let func = aggregate_function(&lower);
        if func != "count" && metric.is_none() {
            return Err(PipelineError::new(format!(
                "table \"{}.{}\" has no numeric column to aggregate",
                source.database, source.name
            )));
        }
        let base_name = match metric {
            Some(metric) if func != "count" => aggregation_name(func, metric, &lower),
            _ => "count".to_string(),
        };
        let aggregation_name =
            unique_name(&base_name, groups.iter().map(|column| column.name.as_str()));
        let mut group_by: Vec<String> = Vec::new();
        if let Some(bucket_name) = &bucket_name {
            group_by.push(bucket_name.clone());
        }
        for column in &groups {
            if !group_by.iter().any(|name| name == &column.name) {
                group_by.push(column.name.clone());
            }
        }
        let expr = if func == "count" {
            "*".to_string()
        } else {
            metric
                .map(|column| column.name.clone())
                .expect("non-count aggregation checked above")
        };
        push(
            NodeKind::Aggregate,
            "Aggregate",
            last.clone(),
            json!({
                "group_by": group_by,
                "aggregations": [{
                    "name": aggregation_name,
                    "func": func,
                    "expr": expr
                }]
            }),
            &mut nodes,
        );
        last = vec!["aggregate".to_string()];
        aggregate_name = Some(aggregation_name);
    }

    if let Some(top_n) = top {
        let column = if let Some(name) = &aggregate_name {
            name.clone()
        } else if let Some(metric) = metric {
            metric.name.clone()
        } else {
            return Err(PipelineError::new(format!(
                "cannot plan top {top_n}: table \"{}.{}\" has no numeric column to rank by",
                source.database, source.name
            )));
        };
        push(
            NodeKind::Sort,
            "Sort",
            last.clone(),
            json!({
                "by": [{ "expr": column, "desc": direction_desc }]
            }),
            &mut nodes,
        );
        last = vec!["sort".to_string()];
        push(
            NodeKind::Limit,
            "Limit",
            last.clone(),
            json!({ "n": top_n }),
            &mut nodes,
        );
        last = vec!["limit".to_string()];
    }

    let target = existing_target(&catalog, &lower)
        .filter(|target| !(target.database == source.database && target.name == source.name));
    let (sink_database, sink_table) = match target {
        Some(table) => (table.database.clone(), table.name.clone()),
        None => (source.database.clone(), format!("{}_summary", source.name)),
    };
    push(
        NodeKind::Sink,
        "Sink",
        last,
        json!({
            "database": sink_database,
            "table": sink_table,
            "mode": "overwrite",
            "auto_create": true
        }),
        &mut nodes,
    );

    let now = now_ms();
    let id = format!(
        "{}-{}",
        slugify(prompt),
        &uuid::Uuid::new_v4().simple().to_string()[..6]
    );
    Ok(Pipeline {
        id,
        name: truncate(prompt, 80),
        description: format!("Generated from: {prompt}"),
        nodes,
        created_at: now,
        updated_at: now,
    })
}

fn load_catalog(lake: &Lake) -> Result<Vec<TableInfo>, PipelineError> {
    let mut catalog = Vec::new();
    for database in lake.databases()? {
        for table in lake.tables(&database)? {
            catalog.push(table);
        }
    }
    Ok(catalog)
}

fn pick_table<'a>(catalog: &'a [TableInfo], lower: &str) -> Option<&'a TableInfo> {
    let toks = tokens(lower);
    let from_target = toks
        .iter()
        .position(|token| *token == "from")
        .and_then(|index| toks.get(index + 1))
        .copied();

    let mut best: Option<(&TableInfo, i32)> = None;
    for table in catalog {
        let name = table.name.to_ascii_lowercase();
        let mut score = 0i32;
        if let Some(target) = from_target
            && name_matches_token(&name, target)
        {
            score += 100;
        }
        if mentions_name(lower, &name) {
            score += 30 + name.len() as i32;
        }
        if mentions_name(lower, &table.database.to_ascii_lowercase()) {
            score += 4;
        }
        for column in &table.schema.columns {
            let column_name = column.name.to_ascii_lowercase();
            if column_name.len() > 2 && mentions_name(lower, &column_name) {
                score += 2;
            }
        }
        if score > 0 {
            match best {
                Some((_, best_score)) if best_score >= score => {}
                _ => best = Some((table, score)),
            }
        }
    }
    best.map(|(table, _)| table)
}

fn name_matches_token(name: &str, token: &str) -> bool {
    let name = name.replace('_', " ");
    let token = token.replace('_', " ");
    name == token
        || name == format!("{token}s")
        || format!("{name}s") == token
        || (name.ends_with('s') && name[..name.len() - 1] == token)
}

fn mentions_name(hay: &str, name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    let plural = format!("{name}s");
    mentions(hay, &name)
        || mentions(hay, &plural)
        || (name.ends_with('s') && mentions(hay, &name[..name.len() - 1]))
}

fn mentions(hay: &str, needle: &str) -> bool {
    if needle.trim().is_empty() {
        return false;
    }
    word_mentions(hay, needle) || word_mentions(&hay.replace('_', " "), &needle.replace('_', " "))
}

fn word_mentions(hay: &str, needle: &str) -> bool {
    hay.match_indices(needle).any(|(index, _)| {
        let before = hay[..index].chars().next_back();
        let after = hay[index + needle.len()..].chars().next();
        let is_word = |ch: char| ch.is_alphanumeric() || ch == '_';
        before.map(|ch| !is_word(ch)).unwrap_or(true)
            && after.map(|ch| !is_word(ch)).unwrap_or(true)
    })
}

fn mentions_word(hay: &str, word: &str) -> bool {
    mentions(hay, word)
}

fn tokens(text: &str) -> Vec<&str> {
    text.split(|ch: char| !(ch.is_alphanumeric() || ch == '_'))
        .filter(|token| !token.is_empty())
        .collect()
}

fn pick_metric<'a>(schema: &'a graphcraft_lake::TableSchema, lower: &str) -> Option<&'a ColumnDef> {
    let prompt_tokens: HashSet<&str> = tokens(lower).into_iter().collect();
    let synonyms: &[(&str, &[&str])] = &[
        ("revenue", &["revenue", "sales", "amount", "total"]),
        ("sales", &["sales", "revenue", "amount", "total"]),
        ("total", &["total", "amount", "sum"]),
        ("amount", &["amount", "total", "value"]),
        ("price", &["price", "cost"]),
        ("cost", &["cost", "price"]),
        ("profit", &["profit", "margin"]),
        ("margin", &["margin", "profit"]),
        ("quantity", &["quantity", "qty", "units"]),
        ("qty", &["qty", "quantity", "units"]),
    ];

    let mut best: Option<(&ColumnDef, i32)> = None;
    for (position, column) in schema.columns.iter().enumerate() {
        if !matches!(&column.data_type, DataType::Int64 | DataType::Float64) {
            continue;
        }
        let name = column.name.to_ascii_lowercase();
        if name == "id"
            || name.ends_with("_id")
            || name == "key"
            || name.ends_with("_key")
            || name.ends_with("_index")
            || name == "version"
        {
            continue;
        }
        let mut score = 0i32;
        if mentions_name(lower, &name) {
            score += 12;
        }
        for token in name.split('_') {
            if prompt_tokens.contains(token) {
                score += 3;
            }
        }
        for (keyword, synonyms) in synonyms {
            if prompt_tokens.contains(keyword)
                && synonyms.iter().any(|synonym| name.contains(synonym))
            {
                score += 6;
            }
        }
        // Prefer earlier real measures over later ids and housekeeping columns.
        score += (8i32).saturating_sub(position as i32);
        match best {
            Some((_, best_score)) if best_score >= score => {}
            _ => best = Some((column, score)),
        }
    }
    best.map(|(column, _)| column)
}

fn find_group_columns<'a>(
    schema: &'a graphcraft_lake::TableSchema,
    lower: &str,
    metric: Option<&str>,
) -> Vec<&'a ColumnDef> {
    let toks = tokens(lower);
    let stop = [
        "where", "limit", "top", "order", "group", "into", "from", "with",
    ];
    let mut wanted: Vec<&str> = Vec::new();
    for (index, token) in toks.iter().enumerate() {
        if *token == "by" || *token == "per" {
            for (scanned, candidate) in toks.iter().skip(index + 1).enumerate() {
                if stop.contains(candidate) || scanned >= 4 {
                    break;
                }
                if *candidate != "the" && *candidate != "a" {
                    wanted.push(candidate);
                }
            }
        }
    }
    let mut groups: Vec<&ColumnDef> = Vec::new();
    for wanted_name in wanted {
        if let Some((_, column)) = schema.column(wanted_name) {
            if Some(column.name.as_str()) != metric
                && !groups.iter().any(|existing| existing.name == column.name)
            {
                groups.push(column);
            }
            continue;
        }
        // Tolerate plural / underscore variants, but still only real columns.
        for column in &schema.columns {
            let name = column.name.to_ascii_lowercase();
            if Some(column.name.as_str()) != metric
                && (name.replace('_', " ") == wanted_name.replace('_', " ")
                    || format!("{name}s") == *wanted_name)
                && !groups.iter().any(|existing| existing.name == column.name)
            {
                groups.push(column);
            }
        }
    }
    groups
}

fn find_date_column(schema: &graphcraft_lake::TableSchema) -> Option<&ColumnDef> {
    schema
        .columns
        .iter()
        .find(|column| matches!(&column.data_type, DataType::Date | DataType::Timestamp))
        .or_else(|| {
            schema.columns.iter().find(|column| {
                let name = column.name.to_ascii_lowercase();
                name.contains("date")
                    || name.contains("time")
                    || name.ends_with("_at")
                    || name == "day"
            })
        })
}

fn time_bucket(lower: &str) -> Option<&'static str> {
    if mentions_word(lower, "daily")
        || lower.contains("per day")
        || lower.contains("each day")
        || lower.contains("by day")
    {
        Some("day")
    } else if mentions_word(lower, "weekly") || lower.contains("per week") {
        Some("week")
    } else if mentions_word(lower, "monthly") || lower.contains("per month") {
        Some("month")
    } else if mentions_word(lower, "yearly")
        || mentions_word(lower, "annual")
        || lower.contains("per year")
    {
        Some("year")
    } else if mentions_word(lower, "hourly") || lower.contains("per hour") {
        Some("hour")
    } else {
        None
    }
}

fn wants_aggregate(lower: &str) -> bool {
    lower.contains("group by")
        || mentions_word(lower, "sum")
        || mentions_word(lower, "average")
        || mentions_word(lower, "avg")
        || mentions_word(lower, "count")
        || mentions_word(lower, "revenue")
        || mentions_word(lower, "aggregate")
        || (mentions_word(lower, "total") && !lower.contains("where"))
}

fn aggregate_function(lower: &str) -> &'static str {
    if mentions_word(lower, "average") || mentions_word(lower, "avg") {
        "avg"
    } else if mentions_word(lower, "count") {
        "count"
    } else {
        "sum"
    }
}

fn aggregation_name(func: &str, metric: &ColumnDef, lower: &str) -> String {
    match func {
        "count" => "count".to_string(),
        "avg" => "average".to_string(),
        _ => {
            let mention_revenue = mentions_word(lower, "revenue");
            if mention_revenue
                || metric.name.to_ascii_lowercase().contains("revenue")
                || metric.name.to_ascii_lowercase().contains("sales")
            {
                "revenue".to_string()
            } else {
                format!("total_{}", metric.name)
            }
        }
    }
}

fn unique_name<'a>(base: &str, taken: impl Iterator<Item = &'a str>) -> String {
    let taken: HashSet<&str> = taken.collect();
    if !taken.contains(base) {
        return base.to_string();
    }
    let mut counter = 2;
    loop {
        let candidate = format!("{base}_{counter}");
        if !taken.contains(candidate.as_str()) {
            return candidate;
        }
        counter += 1;
    }
}

fn parse_top(lower: &str) -> Option<usize> {
    let toks = tokens(lower);
    for (index, token) in toks.iter().enumerate() {
        if *token == "top" {
            if let Some(next) = toks.get(index + 1)
                && let Ok(number) = next.parse::<usize>()
            {
                return Some(number);
            }
            return Some(10);
        }
    }
    if let Some(position) = lower.find("limit ") {
        let rest = &lower[position + 6..];
        if let Some(token) = tokens(rest).first()
            && let Ok(number) = token.parse::<usize>()
        {
            return Some(number);
        }
    }
    None
}

fn parse_filter(
    schema: &graphcraft_lake::TableSchema,
    prompt: &str,
) -> Result<Option<String>, PipelineError> {
    let lower = prompt.to_ascii_lowercase();
    let where_position = if lower.starts_with("where ") {
        Some(6)
    } else {
        lower.find(" where ").map(|index| index + 7)
    };
    let Some(start) = where_position else {
        return Ok(None);
    };
    let mut clause = prompt[start..].trim().to_string();
    let mut clause_lower = lower[start..].trim().to_string();
    for cut in [" group by", " order by", " limit ", " top ", " sort "] {
        if let Some(index) = clause_lower.find(cut) {
            clause.truncate(index);
            clause_lower.truncate(index);
        }
    }
    let clause = clause.trim().trim_end_matches([';', '.']).trim();
    let clause_lower = clause_lower.trim().trim_end_matches([';', '.']).trim();
    if clause.is_empty() {
        return Err(PipelineError::new(
            "the prompt contains \"where\" but no filter expression",
        ));
    }

    let mut operator_found: Option<(usize, &str)> = None;
    let symbolic = [">=", "<=", "!=", "<>", "=", ">", "<"];
    for operator in symbolic {
        if let Some(position) = clause_lower.find(operator) {
            let replace = match operator_found {
                None => true,
                Some((best_position, best_operator)) => {
                    position < best_position
                        || (position == best_position && operator.len() > best_operator.len())
                }
            };
            if replace {
                operator_found = Some((position, operator));
            }
        }
    }
    if operator_found.is_none() {
        let phrases = [
            (" greater than or equal to ", ">="),
            (" less than or equal to ", "<="),
            (" greater than ", ">"),
            (" less than ", "<"),
            (" equals ", "="),
            (" is not ", "!="),
            (" is ", "="),
        ];
        for (phrase, symbol) in phrases {
            if let Some(position) = clause_lower.find(phrase) {
                // Use the phrase length while slicing the original prompt.
                let left = clause[..position].trim();
                let right = clause[position + phrase.len()..].trim();
                return finish_filter(schema, clause, left, right, symbol);
            }
        }
    }
    let Some((position, operator)) = operator_found else {
        return Err(PipelineError::new(format!(
            "could not parse the filter \"{clause}\"; expected a comparison like region = Europe"
        )));
    };

    let left = clause[..position].trim();
    let right = clause[position + operator.len()..].trim();
    finish_filter(schema, clause, left, right, operator)
}

fn finish_filter(
    schema: &graphcraft_lake::TableSchema,
    clause: &str,
    left: &str,
    right: &str,
    operator: &str,
) -> Result<Option<String>, PipelineError> {
    if left.is_empty() || right.is_empty() {
        return Err(PipelineError::new(format!(
            "could not parse the filter \"{clause}\""
        )));
    }
    let candidate = left
        .rsplit('.')
        .next()
        .unwrap_or(left)
        .trim()
        .trim_matches(|ch| ch == '"' || ch == '\'' || ch == '`');
    let (_, column) = schema
        .column(candidate)
        .or_else(|| {
            schema
                .columns
                .iter()
                .find(|column| left.contains(&column.name.to_ascii_lowercase()))
                .map(|column| (0, column))
        })
        .ok_or_else(|| {
            PipelineError::new(format!(
                "filter column \"{left}\" does not exist in table; available columns: {}",
                schema.names().join(", ")
            ))
        })?;

    let raw = right
        .trim()
        .trim_end_matches([';', '.'])
        .trim()
        .trim_matches(|ch| ch == '"' || ch == '\'' || ch == '`');
    let literal = match &column.data_type {
        DataType::Boolean => match raw.to_ascii_lowercase().as_str() {
            "true" | "yes" | "1" => "true".to_string(),
            "false" | "no" | "0" => "false".to_string(),
            _ => {
                return Err(PipelineError::new(format!(
                    "filter value \"{raw}\" is not a boolean for column \"{}\"",
                    column.name
                )));
            }
        },
        DataType::Int64 | DataType::Float64 => {
            if raw.parse::<f64>().is_err() {
                return Err(PipelineError::new(format!(
                    "filter value \"{raw}\" is not numeric for column \"{}\"",
                    column.name
                )));
            }
            raw.to_string()
        }
        _ => format!("'{}'", raw.replace('\'', "''")),
    };
    let operator = if operator == "<>" { "!=" } else { operator };
    Ok(Some(format!("{} {} {}", column.name, operator, literal)))
}

fn existing_target<'a>(catalog: &'a [TableInfo], lower: &str) -> Option<&'a TableInfo> {
    let toks = tokens(lower);
    for (index, token) in toks.iter().enumerate() {
        if ["into", "to", "output", "table", "target"].contains(token)
            && let Some(candidate) = toks.get(index + 1)
        {
            for table in catalog {
                if name_matches_token(&table.name.to_ascii_lowercase(), candidate) {
                    return Some(table);
                }
            }
        }
    }
    None
}

fn truncate(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit {
        return text.to_string();
    }
    let mut out: String = text.chars().take(limit.saturating_sub(1)).collect();
    out.push('…');
    out
}
