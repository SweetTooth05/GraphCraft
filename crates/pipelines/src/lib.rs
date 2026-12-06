//! Inspectable data pipelines for GraphCraft.
//!
//! A pipeline is a DAG of small, individually editable JSON nodes. The executor
//! materialises a frame (schema plus JSON rows) at each node, records rows
//! in/out, wall time and a 20-row preview, and only writes a sink when its node
//! succeeded. Natural-language planning is a deterministic fallback that only
//! uses tables and columns that actually exist in the lake.

mod exec;
mod plan;
mod util;

pub use exec::run;
pub use plan::plan;

use std::fs;
use std::path::{Path, PathBuf};

use graphcraft_lake::LakeError;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Error returned by every fallible pipeline operation.
#[derive(Debug, Clone)]
pub struct PipelineError {
    message: String,
}

impl PipelineError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }

    /// A human-readable message. Stable and free of backtraces.
    pub fn message(&self) -> &str {
        &self.message
    }
}

impl std::fmt::Display for PipelineError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for PipelineError {}

impl From<std::io::Error> for PipelineError {
    fn from(value: std::io::Error) -> Self {
        Self::new(format!("I/O error: {value}"))
    }
}

impl From<serde_json::Error> for PipelineError {
    fn from(value: serde_json::Error) -> Self {
        Self::new(format!("JSON error: {value}"))
    }
}

impl From<LakeError> for PipelineError {
    fn from(value: LakeError) -> Self {
        Self::new(value.message())
    }
}

/// The kind of operation a node performs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NodeKind {
    Source,
    Filter,
    Select,
    Derive,
    Aggregate,
    Join,
    Dedupe,
    Sort,
    Limit,
    Sink,
}

impl NodeKind {
    pub fn slug(self) -> &'static str {
        match self {
            NodeKind::Source => "source",
            NodeKind::Filter => "filter",
            NodeKind::Select => "select",
            NodeKind::Derive => "derive",
            NodeKind::Aggregate => "aggregate",
            NodeKind::Join => "join",
            NodeKind::Dedupe => "dedupe",
            NodeKind::Sort => "sort",
            NodeKind::Limit => "limit",
            NodeKind::Sink => "sink",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "source" => Some(NodeKind::Source),
            "filter" => Some(NodeKind::Filter),
            "select" => Some(NodeKind::Select),
            "derive" => Some(NodeKind::Derive),
            "aggregate" => Some(NodeKind::Aggregate),
            "join" => Some(NodeKind::Join),
            "dedupe" => Some(NodeKind::Dedupe),
            "sort" => Some(NodeKind::Sort),
            "limit" => Some(NodeKind::Limit),
            "sink" => Some(NodeKind::Sink),
            _ => None,
        }
    }
}

/// One inspectable pipeline step. `config` is a kind-specific JSON object; the
/// Studio renders a form over its keys and the agent edits the same object.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Node {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    pub kind: NodeKind,
    #[serde(default)]
    pub inputs: Vec<String>,
    #[serde(default)]
    pub config: Value,
    #[serde(default)]
    pub x: f32,
    #[serde(default)]
    pub y: f32,
}

impl Node {
    pub fn new(
        id: impl Into<String>,
        name: impl Into<String>,
        kind: NodeKind,
        inputs: Vec<String>,
        config: Value,
        x: f32,
        y: f32,
    ) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            kind,
            inputs,
            config,
            x,
            y,
        }
    }

    fn display_name(&self) -> &str {
        if self.name.trim().is_empty() {
            &self.id
        } else {
            &self.name
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Pipeline {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub nodes: Vec<Node>,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PipelineSummary {
    pub id: String,
    pub name: String,
    pub description: String,
    pub node_count: usize,
    pub updated_at: i64,
    pub last_run: Option<String>,
}

/// Per-node result of one pipeline run.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NodeRun {
    pub node_id: String,
    pub name: String,
    pub kind: String,
    /// `ok`, `error` or `skipped`.
    pub status: String,
    pub rows_in: usize,
    pub rows_out: usize,
    pub ms: u64,
    pub error: Option<String>,
    pub preview: Vec<Vec<Value>>,
}

/// Full result of one pipeline run.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PipelineRun {
    pub pipeline_id: String,
    pub status: String,
    pub started_at: i64,
    pub finished_at: i64,
    pub nodes: Vec<NodeRun>,
    pub message: Option<String>,
}

impl PipelineRun {
    pub fn to_json(&self) -> Value {
        serde_json::to_value(self).unwrap_or(Value::Null)
    }
}

/// File-backed pipeline repository. `open(root)` uses `<root>/pipelines/`.
#[derive(Debug, Clone)]
pub struct PipelineStore {
    root: PathBuf,
}

impl PipelineStore {
    pub fn open(root: impl Into<PathBuf>) -> Result<Self, PipelineError> {
        let root = root.into().join("pipelines");
        fs::create_dir_all(&root)?;
        Ok(Self { root })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn list(&self) -> Result<Vec<PipelineSummary>, PipelineError> {
        let mut summaries = Vec::new();
        for entry in fs::read_dir(&self.root)? {
            let entry = entry?;
            if !entry.file_type()?.is_file() {
                continue;
            }
            let file_name = entry.file_name().to_string_lossy().to_string();
            if !file_name.ends_with(".json") || file_name.ends_with(".run.json") {
                continue;
            }
            let raw = match fs::read_to_string(entry.path()) {
                Ok(raw) => raw,
                Err(_) => continue,
            };
            let pipeline: Pipeline = match serde_json::from_str(&raw) {
                Ok(pipeline) => pipeline,
                Err(_) => continue,
            };
            summaries.push(PipelineSummary {
                id: pipeline.id.clone(),
                name: pipeline.name.clone(),
                description: pipeline.description.clone(),
                node_count: pipeline.nodes.len(),
                updated_at: pipeline.updated_at,
                last_run: self.last_run_status(&pipeline.id),
            });
        }
        summaries.sort_by(|left, right| {
            right
                .updated_at
                .cmp(&left.updated_at)
                .then_with(|| left.id.cmp(&right.id))
        });
        Ok(summaries)
    }

    pub fn get(&self, id: &str) -> Result<Pipeline, PipelineError> {
        validate_id(id)?;
        let path = self.pipeline_path(id);
        let raw = fs::read_to_string(&path).map_err(|err| {
            if err.kind() == std::io::ErrorKind::NotFound {
                PipelineError::new(format!("unknown pipeline \"{id}\""))
            } else {
                PipelineError::from(err)
            }
        })?;
        Ok(serde_json::from_str(&raw)?)
    }

    pub fn save(&self, pipeline: &Pipeline) -> Result<(), PipelineError> {
        validate_id(&pipeline.id)?;
        let mut stored = pipeline.clone();
        stored.updated_at = util::now_ms();
        if stored.created_at == 0 {
            stored.created_at = stored.updated_at;
        }
        validate_nodes(&stored)?;
        write_json_atomic(&self.pipeline_path(&stored.id), &stored)
    }

    pub fn create(&self, name: &str, description: &str) -> Result<Pipeline, PipelineError> {
        let name = name.trim();
        if name.is_empty() {
            return Err(PipelineError::new("pipeline name must not be empty"));
        }
        let base = util::slugify(name);
        let mut id = String::new();
        for _ in 0..100 {
            let suffix = &uuid::Uuid::new_v4().simple().to_string()[..6];
            id = format!("{base}-{suffix}");
            if !self.pipeline_path(&id).exists() {
                break;
            }
        }
        if id.is_empty() || self.pipeline_path(&id).exists() {
            return Err(PipelineError::new(
                "could not allocate a unique pipeline id",
            ));
        }
        let now = util::now_ms();
        let pipeline = Pipeline {
            id: id.clone(),
            name: name.to_string(),
            description: description.to_string(),
            nodes: Vec::new(),
            created_at: now,
            updated_at: now,
        };
        write_json_atomic(&self.pipeline_path(&id), &pipeline)?;
        Ok(pipeline)
    }

    pub fn delete(&self, id: &str) -> Result<(), PipelineError> {
        validate_id(id)?;
        let path = self.pipeline_path(id);
        if !path.exists() {
            return Err(PipelineError::new(format!("unknown pipeline \"{id}\"")));
        }
        fs::remove_file(&path)?;
        let run_path = self.run_path(id);
        if run_path.exists() {
            fs::remove_file(run_path)?;
        }
        Ok(())
    }

    /// Persist the latest run as `<id>.run.json`; `list()` surfaces its status
    /// as `last_run`.
    pub fn record_run(&self, id: &str, run: &PipelineRun) -> Result<(), PipelineError> {
        validate_id(id)?;
        write_json_atomic(&self.run_path(id), &run.to_json())
    }

    fn pipeline_path(&self, id: &str) -> PathBuf {
        self.root.join(format!("{id}.json"))
    }

    fn run_path(&self, id: &str) -> PathBuf {
        self.root.join(format!("{id}.run.json"))
    }

    fn last_run_status(&self, id: &str) -> Option<String> {
        let raw = fs::read_to_string(self.run_path(id)).ok()?;
        let value: Value = serde_json::from_str(&raw).ok()?;
        value
            .get("status")
            .and_then(Value::as_str)
            .map(str::to_string)
    }
}

fn validate_id(id: &str) -> Result<(), PipelineError> {
    if id.is_empty() {
        return Err(PipelineError::new("pipeline id must not be empty"));
    }
    if id.len() > 128 {
        return Err(PipelineError::new(
            "pipeline id must be at most 128 characters",
        ));
    }
    if !id
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '-')
    {
        return Err(PipelineError::new(format!(
            "pipeline id \"{id}\" may only contain letters, digits, '_' and '-'"
        )));
    }
    Ok(())
}

fn validate_nodes(pipeline: &Pipeline) -> Result<(), PipelineError> {
    let mut seen = std::collections::HashSet::new();
    for node in &pipeline.nodes {
        if node.id.trim().is_empty() {
            return Err(PipelineError::new(format!(
                "pipeline \"{}\" has a node without an id",
                pipeline.id
            )));
        }
        if !seen.insert(node.id.as_str()) {
            return Err(PipelineError::new(format!(
                "pipeline \"{}\" has duplicate node id \"{}\"",
                pipeline.id, node.id
            )));
        }
    }
    Ok(())
}

fn write_json_atomic(path: &Path, value: &impl Serialize) -> Result<(), PipelineError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("tmp");
    let mut file = fs::File::create(&tmp)?;
    serde_json::to_writer_pretty(&mut file, value)?;
    file.sync_all()?;
    drop(file);
    fs::rename(&tmp, path)?;
    Ok(())
}
