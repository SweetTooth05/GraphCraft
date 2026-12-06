# GraphCraft Fabric — build contract

GraphCraft becomes a self-hosted, open, agent-first replacement for the parts of
Microsoft Fabric people actually use:

| Fabric | GraphCraft |
|---|---|
| OneLake + Delta tables | `graphcraft-lake`: a local warehouse whose tables are real Delta Lake tables (Parquet data files + `_delta_log` JSON commits), readable by Spark/DuckDB/etc. |
| Eventstream / Real-Time hub | `graphcraft-streams`: durable JSON event ingestion with WAL, micro-batch commit into Delta, live tail. |
| Data pipelines / Dataflows | `graphcraft-pipelines`: a DAG of inspectable, individually editable nodes (source, filter, select, derive, aggregate, join, dedupe, sort, limit, sink) executed over the lake. |
| Power BI | existing `graphcraft-core` report model, rendered to SVG in Studio and PNG for agents; the same `graphcraft_*` tools. |
| Copilot | `graphcraft-agent`: bring-your-own-key providers (OpenAI, Anthropic, Gemini, DeepSeek, OpenRouter, Groq, Mistral, Together, xAI, Ollama/LM Studio, any OpenAI-compatible endpoint), a real tool-calling loop. |
| Fabric workspace | `graphcraft-studio`: one local HTTP server + embedded web app (lakehouse browser, SQL console, pipeline canvas with per-node inspector, live streams, report viewer, agent chat). |

Everything runs on one machine with `graphcraft studio`. No cloud account, no
control plane, no telemetry. A user can point the app at any model endpoint with
their own token.

## Non-negotiables

- Tables are **real Delta Lake**: `_delta_log/00000000000000000000.json` etc,
  Parquet `add` files, protocol/metadata/commitInfo actions, schema string,
  append and overwrite. A reader like DuckDB's delta extension or Spark can read
  the directory without GraphCraft.
- Streams are durable: events are written to a WAL before acknowledgement and
  only removed from the pending set after the Delta commit succeeds.
- Pipelines are **not opaque SQL blobs**. Every node is a JSON object with its
  own id, kind, inputs, config, position and last-run stats; the UI can open any
  one node and edit it without regenerating the whole pipeline.
- Agent tools mutate the same objects the UI edits, and every tool result is
  grounded in the lake (no invented tables/columns).
- Secrets never leave the machine except as an `Authorization` header to the
  endpoint the user configured. The API masks keys.

## Workspace layout

```
<root>/
  warehouse/
    <database>/
      <table>/
        _delta_log/00000000000000000000.json
        part-<uuid>.snappy.parquet
  streams/
    <stream>/state.json          # spec + committed offset
    <stream>/wal.jsonl           # uncommitted events
  pipelines/
    <id>.json
  reports/
    contoso.json                 # graphcraft-core Workspace
  agent.json                     # provider config, no key material
  secrets.json                   # api keys, mode 0600, never returned
```

## `graphcraft-lake` public API

```rust
pub enum DataType { Boolean, Int64, Float64, String, Date, Timestamp, Json }
impl DataType {
    pub fn delta_name(self) -> &'static str;  // boolean/long/double/string/date/timestamp
    pub fn parse_delta(s: &str) -> Option<DataType>;
    pub fn from_sql(s: &str) -> Option<DataType>; // bigint/int/string/text/varchar/double...
    pub fn label(self) -> &'static str;
}

pub struct ColumnDef { pub name: String, pub data_type: DataType, pub nullable: bool }
pub struct TableSchema { pub columns: Vec<ColumnDef> }
impl TableSchema {
    pub fn new(columns: Vec<ColumnDef>) -> Self;
    pub fn column(&self, name: &str) -> Option<(usize, &ColumnDef)>; // case-insensitive
    pub fn names(&self) -> Vec<String>;
    pub fn to_delta_json(&self) -> serde_json::Value;
    pub fn from_delta_json(v: &serde_json::Value) -> Result<Self, LakeError>;
}

pub struct TableInfo {
    pub database: String, pub name: String,
    pub schema: TableSchema, pub version: u64,
    pub row_count: u64, pub size_bytes: u64,
    pub updated_at: i64, pub last_commit: Option<String>,
}
pub struct AppendResult { pub rows: usize, pub version: u64, pub files: usize }
pub struct TableData { pub schema: TableSchema, pub version: u64, pub rows: Vec<Vec<serde_json::Value>> }
pub struct ColumnInfo { pub name: String, pub data_type: DataType, pub nullable: bool }
pub struct QueryResult {
    pub columns: Vec<ColumnInfo>, pub rows: Vec<Vec<serde_json::Value>>,
    pub row_count: usize, pub truncated: bool, pub took_ms: u64,
}

pub struct Lake { /* root */ }
impl Lake {
    pub fn open(root: impl Into<PathBuf>) -> Result<Self, LakeError>;
    pub fn root(&self) -> &std::path::Path;
    pub fn databases(&self) -> Result<Vec<String>, LakeError>;
    pub fn create_database(&self, db: &str) -> Result<(), LakeError>;
    pub fn tables(&self, db: &str) -> Result<Vec<TableInfo>, LakeError>;
    pub fn table_exists(&self, db: &str, table: &str) -> bool;
    pub fn create_table(&self, db: &str, table: &str, schema: TableSchema) -> Result<TableInfo, LakeError>;
    pub fn drop_table(&self, db: &str, table: &str) -> Result<(), LakeError>;
    pub fn describe(&self, db: &str, table: &str) -> Result<TableSchema, LakeError>;
    pub fn info(&self, db: &str, table: &str) -> Result<TableInfo, LakeError>;
    pub fn version(&self, db: &str, table: &str) -> Result<u64, LakeError>;
    pub fn append(&self, db: &str, table: &str, rows: Vec<Vec<serde_json::Value>>) -> Result<AppendResult, LakeError>;
    pub fn overwrite(&self, db: &str, table: &str, rows: Vec<Vec<serde_json::Value>>) -> Result<AppendResult, LakeError>;
    pub fn read(&self, db: &str, table: &str) -> Result<TableData, LakeError>;
    pub fn read_limit(&self, db: &str, table: &str, limit: usize) -> Result<TableData, LakeError>;
    pub fn read_version(&self, db: &str, table: &str, version: u64) -> Result<TableData, LakeError>;
    pub fn query(&self, sql: &str, max_rows: usize) -> Result<QueryResult, LakeError>;
    pub fn table_path(&self, db: &str, table: &str) -> PathBuf;
}
```

`LakeError`: a simple enum or struct implementing `Display`; expose
`LakeError::message()`. No `anyhow` in public API. Values on the wire are
`serde_json::Value`; dates as `"YYYY-MM-DD"`, timestamps as RFC 3339 UTC.
Input values are coerced to the target column type (numbers, booleans, ISO date
strings). Nulls are `null`.

SQL subset for `query()`: single `SELECT` (`*` or expressions with `AS`),
`FROM db.table` (also bare `table`), optional `WHERE`, `GROUP BY`, `HAVING`,
`ORDER BY`, `LIMIT`, aggregates `count/sum/avg/min/max/count(DISTINCT ...)`,
scalar functions `lower/upper/trim/length/abs/round/coalesce/concat/cast`
plus `date_trunc`, `year/month/day`. `SHOW TABLES` and `DESCRIBE db.table`
return tabular results. `sqlparser` 0.64 is available. Error messages must name
the unknown table/column.

Expression API used by pipelines:

```rust
pub fn evaluate(expr: &str, schema: &TableSchema, row: &[serde_json::Value]) -> Result<serde_json::Value, LakeError>;
pub fn truthy(v: &serde_json::Value) -> bool;
```

## `graphcraft-streams` public API

```rust
pub struct NewStream {
    pub name: String,
    pub database: String,
    pub table: String,
    pub schema: TableSchema,       // event fields (without metadata)
    pub flush_interval_ms: u64,    // default 750
    pub max_batch: usize,          // default 500
}
pub struct StreamSpec {
    pub name: String, pub database: String, pub table: String,
    pub schema: TableSchema, pub flush_interval_ms: u64, pub max_batch: usize,
    pub created_at: i64,
}
pub struct StreamStatus {
    pub spec: StreamSpec, pub pending: usize, pub total_events: u64,
    pub committed_events: u64, pub last_flush_at: Option<i64>,
    pub last_error: Option<String>, pub target_version: u64,
}
pub struct StreamEvent { pub seq: u64, pub at: i64, pub event: serde_json::Value }
pub struct PushResult { pub accepted: usize, pub pending: usize, pub seq_from: u64, pub seq_to: u64 }

pub struct StreamRuntime { /* Arc inner */ }
impl StreamRuntime {
    pub fn open(lake: Lake) -> Result<Self, StreamError>;   // spawns flusher thread
    pub fn lake(&self) -> &Lake;
    pub fn list(&self) -> Result<Vec<StreamStatus>, StreamError>;
    pub fn create(&self, spec: NewStream) -> Result<StreamStatus, StreamError>;
    pub fn status(&self, name: &str) -> Result<StreamStatus, StreamError>;
    pub fn push(&self, name: &str, events: Vec<serde_json::Value>) -> Result<PushResult, StreamError>;
    pub fn recent(&self, name: &str, after_seq: u64, limit: usize) -> Result<Vec<StreamEvent>, StreamError>;
    pub fn flush(&self, name: &str) -> Result<AppendResult, StreamError>;
    pub fn delete(&self, name: &str) -> Result<(), StreamError>;
}
```

Target table is created if missing, with the event schema plus
`_ingest_ts` (Timestamp, nullable) and `_stream` (String). The WAL is
`streams/<name>/wal.jsonl`; on push, append `{seq, at, event}` to WAL and only
then acknowledge. Flusher batches up to `max_batch`, appends to Delta with
`_ingest_ts`, then rewrites the WAL with events after the committed watermark
(or truncates for simplicity). Keep the last 500 events in memory for the live
tail, and reload up to 500 from the WAL on open. `drop(runtime)` stops the
thread.

## `graphcraft-pipelines` public API

```rust
pub enum NodeKind { Source, Filter, Select, Derive, Aggregate, Join, Dedupe, Sort, Limit, Sink }
impl NodeKind { pub fn slug(self) -> &'static str; pub fn parse(s: &str) -> Option<Self>; }

pub struct Node {
    pub id: String, pub name: String, pub kind: NodeKind,
    pub inputs: Vec<String>, pub config: serde_json::Value,
    pub x: f32, pub y: f32,
}
pub struct Pipeline {
    pub id: String, pub name: String, pub description: String,
    pub nodes: Vec<Node>, pub created_at: i64, pub updated_at: i64,
}
pub struct PipelineSummary { pub id, pub name, pub description, pub node_count, pub updated_at, pub last_run: Option<String> }

pub struct PipelineStore { /* root */ }
impl PipelineStore {
    pub fn open(root: impl Into<PathBuf>) -> Result<Self, PipelineError>;
    pub fn list(&self) -> Result<Vec<PipelineSummary>, PipelineError>;
    pub fn get(&self, id: &str) -> Result<Pipeline, PipelineError>;
    pub fn save(&self, p: &Pipeline) -> Result<(), PipelineError>;
    pub fn create(&self, name: &str, description: &str) -> Result<Pipeline, PipelineError>;
    pub fn delete(&self, id: &str) -> Result<(), PipelineError>;
    pub fn record_run(&self, id: &str, run: &PipelineRun) -> Result<(), PipelineError>;
}

pub struct NodeRun {
    pub node_id: String, pub name: String, pub kind: String,
    pub status: String,             // ok | error | skipped
    pub rows_in: usize, pub rows_out: usize, pub ms: u64,
    pub error: Option<String>, pub preview: Vec<Vec<serde_json::Value>>,
}
pub struct PipelineRun {
    pub pipeline_id: String, pub status: String,
    pub started_at: i64, pub finished_at: i64,
    pub nodes: Vec<NodeRun>, pub message: Option<String>,
}
impl PipelineRun { pub fn to_json(&self) -> serde_json::Value; }

pub fn run(lake: &Lake, pipeline: &Pipeline) -> PipelineRun;
pub fn plan(lake: &Lake, prompt: &str) -> Result<Pipeline, PipelineError>; // deterministic fallback
```

Node configs (each is a JSON object; UI renders a form over these keys):

- source: `{"database":"sales","table":"sales","limit":100000}`
- filter: `{"expr":"region = 'Europe' and total_sales > 100"}`
- select: `{"columns":[{"name":"order_id","expr":"order_id"},{"name":"total","expr":"total_sales"}]}`
- derive: `{"name":"day","expr":"date_trunc('day', order_date)"}`
- aggregate: `{"group_by":["day"],"aggregations":[{"name":"revenue","func":"sum","expr":"total_sales"}]}`
- join: `{"with":"n2","on":[{"left":"product_key","right":"product_key"}],"how":"inner"}`
- dedupe: `{"keys":["order_id"]}` (keeps first)
- sort: `{"by":[{"expr":"revenue","desc":true}]}`
- limit: `{"n":100}`
- sink: `{"database":"sales","table":"daily_revenue","mode":"overwrite","auto_create":true}`
  (`auto_create` is optional and lets a planned pipeline materialise its target
  from the exact output schema; without it a missing table is an error)

`run()` topologically orders nodes, executes each, and fills per-node stats and
up to 20 preview rows. If a node fails, downstream nodes are `skipped`; the run
status is `error`. The sink writes only if its node succeeded.

`plan()` maps natural language to the node list without a model, e.g.
"daily revenue from sales by region" → source → aggregate → sink. It should
match real tables/columns from the catalog and fail clearly otherwise. The
agent can always produce a better plan through tools.

## `graphcraft-agent` public API

```rust
pub enum ProviderKind { OpenAi, Anthropic, Gemini, OpenAiCompatible }
pub struct Preset {
    pub id: &'static str, pub label: &'static str, pub kind: ProviderKind,
    pub base_url: &'static str, pub default_model: &'static str,
    pub env_var: &'static str, pub needs_key: bool, pub notes: &'static str,
}
pub fn presets() -> &'static [Preset];

pub struct ProviderConfig {
    pub id: String, pub label: String, pub kind: ProviderKind,
    pub base_url: String, pub model: String,
    pub api_key_env: Option<String>,
    pub api_key: Option<String>,      // only ever held in memory/secrets file
    pub headers: Vec<(String, String)>,
}
pub struct AgentConfig {
    pub active_provider: Option<String>,
    pub providers: Vec<ProviderConfig>,
    pub max_steps: usize,
    pub temperature: f32,
}
impl AgentConfig {
    pub fn load(root: &Path) -> Result<AgentConfig, AgentError>;
    pub fn save(&self, root: &Path) -> Result<(), AgentError>; // strips keys
    pub fn masked(&self) -> serde_json::Value;
    pub fn resolve_key(&self, root: &Path) -> Option<String>;
}

pub struct ToolDef { pub name: String, pub description: String, pub parameters: serde_json::Value }
pub struct ChatMessage { pub role: String, pub content: String, pub tool_calls: Vec<ToolCall>, pub tool_call_id: Option<String>, pub name: Option<String> }
pub struct ToolCall { pub id: String, pub name: String, pub arguments: serde_json::Value }
pub struct Usage { pub prompt_tokens: u64, pub completion_tokens: u64 }

pub struct ChatRequest {
    pub system: String, pub messages: Vec<ChatMessage>,
    pub tools: Vec<ToolDef>, pub temperature: f32, pub max_tokens: u32,
}
pub struct ChatResponse { pub text: String, pub tool_calls: Vec<ToolCall>, pub usage: Usage, pub finish: String }
pub enum Delta { Text(String), Thinking(String), ToolCall(ToolCall), Usage(Usage) }

pub fn chat(cfg: &ProviderConfig, key: Option<&str>, req: ChatRequest, on: &mut dyn FnMut(Delta)) -> Result<ChatResponse, AgentError>;
pub fn test(cfg: &ProviderConfig, key: Option<&str>) -> Result<String, AgentError>;

pub trait ToolExecutor { fn execute(&mut self, name: &str, args: &serde_json::Value) -> Result<serde_json::Value, String>; }
pub struct AgentEvent { /* Token{text}/Thinking/ToolStart{name,args}/ToolEnd{name,ok,preview}/Done{text,usage}/Error{message} */ }
pub struct AgentTurn { pub text: String, pub messages: Vec<ChatMessage>, pub usage: Usage, pub tool_calls: usize }
pub fn run(
    cfg: &ProviderConfig, key: Option<&str>, system: &str,
    history: &[ChatMessage], prompt: &str,
    tools: &[ToolDef], exec: &mut dyn ToolExecutor,
    max_steps: usize, temperature: f32,
    on: &mut dyn FnMut(AgentEvent),
) -> Result<AgentTurn, AgentError>;
```

Streaming SSE for OpenAI-compatible (`data: {json}` + `[DONE]`), Anthropic
(`event: content_block_delta`), Gemini (`alt=sse`). Non-streaming server
responses must also work. Tool calls are reassembled across deltas. Errors
include HTTP status and the provider's error message; never log the key.

`run()` appends the system prompt, history and user prompt; loops up to
`max_steps`; executes tools; feeds `role: tool` results back in each provider's
native shape; emits `AgentEvent`s; returns the final text. If a provider does
not return a final text, synthesise a short summary of tool results.

## `graphcraft-studio` HTTP contract

All JSON unless noted. Bind `127.0.0.1:8790` by default. Root from
`--root` (default `<cwd>/graphcraft-workspace`). CORS not needed (same origin).
Every error: `{ "error": "message" }` with 4xx/5xx.

```
GET  /                              embedded web app
GET  /assets/app.css, /assets/app.js
GET  /api/state                     {root,lake:{databases,tables[]},streams[],pipelines[],report:{name,pages,visuals},agent:{active,providers}}
POST /api/lake/query                {sql} -> QueryResult
GET  /api/lake/tables?db=           -> TableInfo[]
POST /api/lake/tables               {database,table,columns:[{name,type,nullable}]} -> TableInfo
DELETE /api/lake/tables/{db}/{t}
GET  /api/lake/tables/{db}/{t}?limit=200 -> TableData
POST /api/lake/tables/{db}/{t}/rows {rows,mode:"append"|"overwrite"} -> AppendResult
GET  /api/lake/tables/{db}/{t}/csv  -> text/csv
POST /api/streams                   NewStream -> StreamStatus
GET  /api/streams                   -> StreamStatus[]
POST /api/streams/{name}/events     {events:[...]} -> PushResult
GET  /api/streams/{name}/events?after=0 -> {events,status}
POST /api/streams/{name}/flush      -> AppendResult
DELETE /api/streams/{name}
GET  /api/pipelines                 -> PipelineSummary[]
POST /api/pipelines                 {name,description} -> Pipeline
GET  /api/pipelines/{id}            -> Pipeline
PUT  /api/pipelines/{id}            Pipeline -> Pipeline
DELETE /api/pipelines/{id}
POST /api/pipelines/{id}/nodes      Node -> Pipeline
PATCH /api/pipelines/{id}/nodes/{node} {name?,config?,x?,y?} -> Pipeline
DELETE /api/pipelines/{id}/nodes/{node} -> Pipeline
POST /api/pipelines/{id}/run        -> PipelineRun
POST /api/pipelines/plan            {prompt} -> Pipeline (created)
GET  /api/report                    -> {name,pages:[{name,active,visuals:[{id,title,kind}]}]}
GET  /api/report.svg?page=0         -> image/svg+xml
GET  /api/report/visual/{id}.svg    -> image/svg+xml
GET  /api/agent/config              masked config + presets
PUT  /api/agent/config              accepts full config incl. key; returns masked
POST /api/agent/test                {provider?} -> {ok,model,latency_ms,error?}
POST /api/agent/chat                {message,history?} -> {job_id}
GET  /api/agent/jobs/{id}?after=0   -> {events:[...],done,error?}
GET  /api/tools                     -> ToolDef[]
POST /api/tools/{name}              args -> {result}
```

Agent tools (server-side executor, names are stable):

```
lake_tables          {}                       -> databases + tables with schemas
lake_query           {"sql": "..."}           -> QueryResult
lake_append          {"database","table","rows"} -> AppendResult
lake_create_table    {"database","table","columns":[{"name","type"}]} -> TableInfo
pipeline_list        {}
pipeline_get         {"pipeline_id"}
pipeline_create      {"name","description","nodes":[...]}
pipeline_update_node {"pipeline_id","node_id","config","name"}
pipeline_add_node    {"pipeline_id","node":{...}}
pipeline_remove_node {"pipeline_id","node_id"}
pipeline_run         {"pipeline_id"}
stream_list          {}
stream_create        {"name","database","table","schema":[...]}
stream_push          {"name","events":[...]}
stream_status        {"name"}
report_state         {}
report_create_visual {"kind","fields","title"}
report_set_format    {"visual_id","objects"}
report_render        {"page":0}                -> {svg_url,png_url}
```

Pipeline node JSON uses `kind`, optional `id`, `name`, `inputs`, `config`,
optional `x`/`y`. The executor assigns an id when absent.

## Web app

Single-page, no build step, no CDN. Dark "workspace" shell with a left rail:
Home · Lakehouse · Pipelines · Streams · Reports · Agent. A collapsible
right-hand agent panel is available everywhere; it streams tokens and renders
tool calls as cards. Views:

- **Home**: counts, latest commits, recent runs, a big "Ask Fabric" composer.
- **Lakehouse**: database/table tree, schema, data preview, SQL editor +
  result grid, CSV copy, create table.
- **Pipelines**: list + canvas. Nodes are boxes on an SVG canvas with edges.
  Selecting a node opens the inspector; fields are generated from the node kind
  (`expr`, `columns`, `group_by`, `aggregations`, `with`, `on`, `keys`, `by`,
  `n`, `database`, `table`, `mode`) with a raw JSON tab. Save node, run, and
  per-node stats (rows in/out, ms) appear on the boxes. Natural-language box:
  "describe a pipeline…" creates one through `/api/pipelines/plan` (or the
  agent when a provider is configured).
- **Streams**: create stream, pending/committed counters, live tail table,
  sparkline chart, "Send test event" and a burst button.
- **Reports**: page tabs, report SVG, visual list with titles/kinds, refresh.
- **Agent**: provider preset cards, model/base URL/key fields, test connection,
  privacy note. Chat has suggested prompts ("Build a daily revenue pipeline",
  "Which region grew fastest last quarter?", "Add a bar chart of revenue by
  region to the report").

Design: dense, professional, legible at 1280–1600 px; system font stack;
background `#0b0f14`, panels `#111821`, borders `#1f2a37`, text `#e6edf5`,
muted `#8ba0b8`, accent `#4cc9f0` / `#7c5cff`; monospace for SQL/IDs.
No emoji as UI icons. Keyboard: Cmd/Ctrl+Enter runs SQL, Esc closes panels.

## Integration

- `graphcraft` CLI gains:
  - `graphcraft studio [--root DIR] [--port 8790] [--host 127.0.0.1]`
  - `graphcraft lake ...`? not required; Studio + REST is the surface.
- On first start Studio seeds the workspace: `sales` db with `sales`,
  `product`, `territory`, `calendar` from the core demo model (snake_case
  names), a `daily_revenue` pipeline, a `live_orders` stream, and the Contoso
  report.
- The desktop app remains unchanged and keeps its MCP tools. README documents
  both surfaces and the relationship (`core` = report engine; `studio` =
  Fabric-shape workspace).

## Scope boundaries for this build

Implement the APIs above for real, with tests. Authentication, workspaces, RBAC,
durable jobs, audit and plugins are specified in
[platform-architecture.md](platform-architecture.md). Still out of scope: HTTPS
termination (use a proxy), Spark connector, partitioning, Delta checkpoints, a
time-travel UI, cron triggers, exactly-once stream semantics across crashes
(WAL + at-least-once is the guarantee), arbitrary SQL joins beyond a single
equi-join, row-level security, and every scalar function.
