# GraphCraft

**Data visualisation that an agent can actually use.** A Rust desktop app built
on GPUI, shaped like Power BI Desktop — ribbon, view rail, Filters /
Visualizations / Fields panes, page tabs, zoom status bar — with a Power BI
styled field/well model, cross-filtering, and an MCP server that exposes the
same tools the UI calls.

![GraphCraft](docs/screenshots/pbi-home.png)

Power BI's core idea is simple and excellent: a chart is a *declarative
container* (visual type + field wells + query + format objects), not a program.
A host resolves the query against a model and hands the visual a shaped
`DataView`. GraphCraft adopts that contract, then makes the whole surface
addressable over MCP — so an agent can create, format, filter, cross-filter,
audit and **look at** a visual instead of guessing.

See [docs/powerbi-evidence.md](docs/powerbi-evidence.md) for the shipped-artifact
evidence behind the design (report package schema, `DataView`/`IVisualHost`
typings, the real D3 axis implementation and theme cascade).

---

## GraphCraft Platform: self-hosted, agent-native, extensible

Fabric is four products wearing one shell: a lake, a real-time hub, pipelines,
and Power BI. GraphCraft now ships all four locally, with an agent that can
operate every one of them through the same typed tools the UI uses.

```powershell
cargo run -p graphcraft -- studio --root .\workspace --open
```

`studio` starts one process on `127.0.0.1:8790` and serves a web workspace:

| Fabric concept | GraphCraft Studio |
|---|---|
| OneLake | `warehouse/<db>/<table>/` — **real Delta Lake**: Parquet data files plus `_delta_log` JSON commits, readable by DuckDB, Spark and anything else that speaks Delta |
| SQL warehouse | a built-in SQL console over the local Delta tables (`SELECT`, `WHERE`, `GROUP BY`, `HAVING`, `ORDER BY`, `LIMIT`, aggregates) |
| Eventstream | durable JSON event ingestion: WAL before acknowledgement, micro-batch commits into Delta, live tail and counters |
| Data pipeline | a DAG of individual nodes (source, filter, select, derive, aggregate, join, dedupe, sort, limit, sink); inspect and edit **one node** without regenerating the pipeline |
| Power BI | the same `graphcraft-core` report model and renderer: pages, field wells, format objects, SVG/PNG |
| Copilot | bring your own key: OpenAI, Anthropic, Gemini, DeepSeek, OpenRouter, Groq, Mistral, Together, xAI, Ollama/LM Studio, or any OpenAI-compatible endpoint with a custom base URL |
| Workspace | one platform folder: `workspaces/<id>/warehouse/`, `streams/`, `pipelines/`, `reports/`, `agent.json`, `secrets.json` (0600), plus platform-level `jobs.json`, `plugins/`, `backups/` and `audit.jsonl` |

The agent is not a chat sidebar bolted onto a dashboard. It gets tools for SQL,
table creation, pipeline node edits, stream ingestion and report authoring, and
every edit lands in the same store the web UI edits. Keys stay on the machine;
`agent.json` never contains key material and the API returns masked config.

First run seeds a working Contoso warehouse (4 Delta tables, 3,603 sales line
items), a `Daily revenue` pipeline with per-node stats, a `live_orders` stream,
and the two-page Power BI report. Try in the Studio agent:

> Build a pipeline that shows revenue by region for 2024 by day and writes it to
> sales.region_daily. Then add a column chart of that result to the report.

![Studio home](docs/screenshots/studio-home.png)

| Lakehouse | Editable pipeline |
|---|---|
| ![Lakehouse](docs/screenshots/studio-lakehouse.png) | ![Pipelines](docs/screenshots/studio-pipelines.png) |
| **Streams** | **Reports** |
| ![Streams](docs/screenshots/studio-streams.png) | ![Reports](docs/screenshots/studio-reports.png) |

Every node opens into its own editor. The agent edits the same node object with
`pipeline_update_node`, so “change this filter to Europe” never regenerates the
graph:

![Pipeline node inspector](docs/screenshots/studio-pipeline-node.png)

![Agent settings](docs/screenshots/studio-agent.png)

### Studio API

The web app is a client of a small, documented HTTP API — so scripts and other
agents can use the workspace without the UI. See
[docs/fabric-architecture.md](docs/fabric-architecture.md) for the full contract.
Highlights:

```
POST /api/lake/query              { "sql": "SELECT ..." }
POST /api/streams/{name}/events   { "events": [ { ... } ] }
POST /api/pipelines/{id}/run
PATCH /api/pipelines/{id}/nodes/{node}  { "config": { ... } }
POST /api/agent/chat              { "message": "...", "history": [...] }
```

### Self-hosting

`graphcraft-studio` is a headless binary (no GPUI) and the repo ships a
`Dockerfile` that serves the workspace from `/data`:

```powershell
cargo run -p graphcraft-studio -- --root .\workspace --port 8790
docker build -t graphcraft-studio . ; docker run -p 8790:8790 -v ${PWD}/workspace:/data graphcraft-studio
```

It binds loopback by default. In `local` mode it seeds a developer workspace and
signs every request in as the local admin. Set `GRAPHCRAFT_AUTH=oidc` (or
`auth.mode` in `platform.json`) to turn on Okta, Microsoft Entra or Google
Identity, workspace-scoped RBAC, member administration, the durable job queue,
audit and plugins. Use TLS at the proxy and set
`GRAPHCRAFT_COOKIE_SECURE=true`.

### Identity, workspaces and RBAC

Start the server once to create the platform root, then copy
`platform.example.json` to `<root>/platform.json`, set the issuer/client ids, and
put client secrets in environment variables (`OKTA_CLIENT_SECRET`,
`AZURE_CLIENT_SECRET`, `GOOGLE_CLIENT_SECRET`). The login screen uses OIDC
discovery, Authorization Code + PKCE, ID-token signature/issuer/audience/nonce
validation and a server-side session cookie. Group claims map to roles; the
first bootstrap admin is `GRAPHCRAFT_ADMIN_EMAIL`.

Roles are per workspace: **admin** (manage members/plugins/platform, write, run,
agent), **editor** (write/run/agent), **operator** (run/agent, read-only data)
and **viewer** (read only). Workspaces live under `workspaces/<id>/`, with
separate lakehouse, pipelines, streams, reports, agent config and audit log.
Every request is checked before it reaches the existing Studio router.

```
GET  /api/auth/me
GET  /auth/login?provider=okta&next=/
GET  /auth/callback
POST /api/platform/select-workspace   { "workspace": "finance" }
GET  /api/platform/members
POST /api/platform/members            { "email, subject, name, workspace, role" }
```

![Single sign-on](docs/screenshots/studio-login.png)

![Members](docs/screenshots/studio-members.png)

### Plugins that agents can build

Extensions are out-of-process JSON-RPC programs, not dynamic libraries. A plugin
is a directory with a strict `manifest.json` and an entrypoint; the host starts
one process per call, passes only declared secrets and a workspace context, and
enforces a timeout. Every enabled plugin contributes an agent tool named
`plugin__<id>__<tool>`.

The Studio agent has `plugin_guide`, `plugin_scaffold`, `plugin_write_file`,
`plugin_install` and `plugin_enable`. A user can ask “build me a connector for
SAP OData”; the agent reads the guide, scaffolds a Python plugin, writes it,
installs it and calls `ping`. The same instructions ship as a reusable skill at
[`skills/graphcraft-plugin-builder/SKILL.md`](skills/graphcraft-plugin-builder/SKILL.md),
with the full specification in [`crates/plugins/GUIDE.md`](crates/plugins/GUIDE.md).

![Plugins](docs/screenshots/studio-plugins.png)

Plugins are trusted local code today. Capabilities such as `network`,
`lake.write` and `secrets:<name>` are declared, shown in the UI and audited, but
process sandboxing is the next hardening step. Install only plugins the user
asked for.

### Jobs, audit, lineage and backups

Pipeline runs can be queued in a durable JSON-backed queue (`jobs.json`), claimed
by a background worker, retried and inspected. Every mutating request, auth event
and plugin lifecycle action is appended to `workspaces/<id>/audit.jsonl`.
`/api/lineage` derives table edges from pipeline source/sink nodes, `/metrics`
exports Prometheus counters/gauges, and `/api/platform/backup` copies a workspace
to `backups/`.

![Jobs](docs/screenshots/studio-jobs.png)
![Audit](docs/screenshots/studio-audit.png)

### Kubernetes

```powershell
helm install graphcraft .\charts\graphcraft -f .\charts\graphcraft\values.yaml
```

The chart runs one writer with a ReadWriteOnce PVC, probes `/api/health`, and
takes OIDC client secrets from an existing Secret. See
[docs/self-hosting-platform.md](docs/self-hosting-platform.md) and
[docs/platform-architecture.md](docs/platform-architecture.md).

---

## Quick start

```powershell
cargo run -p graphcraft                 # desktop app, demo dashboard
cargo run -p graphcraft -- studio       # local Fabric workspace + web UI
cargo run -p graphcraft -- tools        # print the MCP tool manifest
cargo test --workspace                  # all tests
```

> On this machine the MSVC C++ workload is absent, so builds use
> `cargo +stable-x86_64-pc-windows-gnu`. On a normal Windows Rust setup plain
> `cargo` works. The app targets Windows, macOS and Linux through GPUI.

The app opens with a seeded Contoso Sales model (four tables: one fact and three
dimensions, a marked date table, six classic measures plus four DAX measures
with time intelligence, Jan 2023–Dec 2024, 3,603 line items), two report pages,
and three working views of the model.

The second page, **Deep dive**, uses the rest of the core visual set — slicer,
multi-row card, gauge (2024 YTD vs `SAMEPERIODLASTYEAR`), funnel, line-and-column
combo, waterfall, matrix with a colour scale and evaluated totals, treemap:

![Deep dive](docs/screenshots/pbi-deep-dive.png)

### The shell

| area | what it does |
|---|---|
| **Title strip** | document name and revision, undo / redo, global field search, account chip |
| **Ribbon** | six tabs, grouped commands with icons, disabled commands greyed with a reason in the status bar |
| **View rail** | Report, Data and Model views |
| **Filters pane** | page filters as Power BI style `(All)` cards with expandable value checklists, the active cross-filter, and per-visual filters |
| **Visualizations pane** | chart gallery, field wells (`Category`, `Series`, `Values`, `Tooltip`), quick format, duplicate / delete |
| **Fields pane** | searchable table hierarchy with columns, types and `ƒx` measures; click to add to the active well |
| **Page tabs** | add pages, switch pages, page count, like a report footer |
| **Status bar** | hover hints, MCP address, zoom out / percentage / fit / zoom in |
| **Copilot** | agent drawer with a local planner, MCP setup and the action feed |

### Ribbon, tab by tab

Everything below is wired. Commands that this build does not implement are shown
disabled with an explanatory hint instead of pretending to work.

- **Home** — Paste / Cut / Copy / Format painter (real clipboard between visuals),
  Get data (CSV), Transform data (Data view), Refresh, Recent sources,
  New visual, Text box, More visuals, New measure, Publish (PNG), Copilot.
- **Insert** — Column / Bar / Line / Pie / Table, Text box, New page.
  Image / Shapes / Buttons are disabled in this build.
- **Modeling** — Manage relationships (Model view), New measure (DAX formula
  editor), Quick measure, New column (DAX calculated column), New date table,
  DAX query, Sort by column (e.g. Month by `Month Index`), Theme, Format pane,
  Edit interactions (toggles cross-filter highlighting), Refresh.
- **View** — five palettes, Fit to page, 50% / 100%, pane toggles for Filters /
  Fields / Visualizations, Bookmarks (add + apply), Reset layout, Auto layout,
  Audit page.
- **File** — Open, Save, Save as, Export PNG, Export SVG, Publish, About, Exit.
- **Help** — About, Shortcuts, Docs, MCP setup.

### Views

![Insert ribbon](docs/screenshots/pbi-insert.png)

The **Data view** doubles as the Power Query editor: select a column header and
apply steps (remove / keep, sort, remove blanks or duplicates, fill down, text
transforms, change type, add index). Steps are stored with the table's source
and replayed on refresh; the **Applied steps** pane lists each step with its M
function and deletes any of them. DAX calculated columns show as `ƒx`.

![Data view](docs/screenshots/pbi-data.png)

The **Model view** draws the star schema and hosts **Manage relationships**:
detected cardinality (`*:1`, `1:1`, `*:*`), cross-filter direction
(single / both) and active / inactive, each one click.

![Model view](docs/screenshots/pbi-model.png)

### Building and filtering

Selecting a visual fills the wells and the Filters pane. Clicking a mark
cross-filters every related visual through the relationship graph — totals stay,
`highlights` carry the selection, bars/rows dim.

![Selected visual](docs/screenshots/pbi-selected.png)

![Cross-filter](docs/screenshots/pbi-crossfilter.png)

The Filters pane mirrors Power BI: page-level `(All)` cards expand into value
checklists, and the selected visual gets its own filter section.

### DAX

**New measure** opens a formula editor (DAX formula or quick aggregation),
**New column** adds a calculated column, and **DAX query** evaluates anything —
grouped results come back as a table. Field and measure chips insert references.

![DAX query](docs/screenshots/pbi-dax.png)

### Copilot

![Copilot](docs/screenshots/pbi-copilot.png)

The drawer runs a deterministic local planner (`revenue by month as a line
chart`, `top 5 products by revenue`, `show data labels`, `audit the dashboard`)
and shows how to attach an external MCP agent. Every agent edit lands in the
action feed, is attributed, and is undoable.

---

## Agent native, from the inside out

Three clients share one implementation (`crates/core/src/tools.rs`):

1. **The desktop UI** — every ribbon button and pane control is a tool call,
   recorded as a human action.
2. **A local planner** — offline, deterministic, no model required.
3. **MCP clients** — Claude Code, Codex, Cursor or a scripted agent.

### Connect an agent

```powershell
claude mcp add graphcraft -- "C:\path\to\graphcraft.exe" mcp
```

Or copy [`mcp.example.json`](mcp.example.json) into your client and fix the path.

While the desktop app is running it also serves:

- **TCP** `127.0.0.1:8787` — newline-delimited JSON-RPC
- **HTTP** `127.0.0.1:8788/mcp` — `POST` a JSON-RPC message, get JSON back

Agent edits appear in the UI within ~350 ms, are attributed in the action log,
and are undoable exactly like human edits.

### The tool surface (50 tools)

| group | tools |
|---|---|
| orient | `get_workspace`, `describe_dataset`, `query`, `list_visuals`, `get_visual` |
| build | `create_visual`, `add_visual`, `set_encoding`, `set_format`, `set_visual_kind`, `move_visual`, `duplicate_visual`, `delete_visual`, `auto_layout` |
| pages | `add_page`, `set_page`, `rename_page`, `delete_page` |
| filter | `set_page_filter`, `set_visual_filter`, `clear_filters`, `select`, `clear_selection`, `set_cross_filter` |
| model | `create_measure` (classic or DAX), `delete_measure`, `evaluate_dax`, `add_calculated_column`, `create_relationship`, `set_relationship`, `delete_relationship`, `create_date_table` |
| power query | `transform_table` (19 step kinds), `remove_step`, `list_steps` |
| interact | `set_slicer`, `drill`, `bookmark` |
| think | `suggest_visual`, `audit`, `plan` |
| see | `render` (PNG or SVG content), `export` |
| govern | `history`, `undo`, `redo`, `save`, `open`, `load_csv`, `set_theme` |

Field wells accept `Table.Column`, a measure name (`Sales.Total Margin %`), or
an aggregate (`Sum(Sales.Order Quantity)`). Format patches use Power BI's object
names:

```json
{ "objects": {
  "title":       { "text": "Revenue by month" },
  "valueAxis":   { "min": 0, "gridlines": true },
  "labels":      { "show": true, "position": "outside_end" },
  "legend":      { "position": "top" },
  "dataColors":  { "palette": "powerbi" },
  "sort":        { "mode": "value_desc", "topN": 10, "others": true },
  "stacking":    { "enabled": true }
} }
```

### What makes it better than a Copilot bolt-on

- **The agent can see.** `render` returns a PNG from the same `Scene` the GPU
  paints, so the model checks its work instead of describing it.
- **Ground truth in one call.** `get_workspace` returns revision, pages, theme,
  selection, page filters, dataset summary and every visual with its wells.
- **Design critique, not autocomplete.** `audit` is grounded in the actual
  DataView: slice counts, bar counts, truncated axes, duplicate visuals, overlap,
  contrast, tiny labels — each with a concrete fix call.
- **Recommendations explain themselves.** `suggest_visual` returns a rationale,
  alternatives and warnings; intent can be `compare`, `trend`, `composition`,
  `distribution`, `relationship` or `detail`.
- **Every edit is reversible and attributed.** Snapshots feed `undo`/`redo`; the
  action log records actor, tool, summary, rationale and revision.
- **Same surface offline.** The local planner exercises the identical tool path.

A real session is recorded in
[docs/agent-run/agent-session.md](docs/agent-run/agent-session.md):
`get_workspace → suggest_visual → create_visual → audit → render → save`.
Its output: ![agent-run](docs/agent-run/agent-chart.png)

---

## Architecture

```
crates/core     model + query engine + scene layout + audit + SVG/PNG + tools
crates/mcp      JSON-RPC server, stdio / TCP / HTTP transports
crates/app      GPUI shell (ribbon, rail, panes, canvas), icons, CLI
crates/lake     Delta Lake storage, catalog, SQL and expression engine
crates/streams  durable event WAL + micro-batch ingestion into Delta
crates/pipelines inspectable DAG nodes, execution and NL fallback planner
crates/agent    provider adapters (OpenAI/Anthropic/Gemini-compatible) + agent loop
crates/auth     OIDC discovery/PKCE/JWKS, sessions and workspace RBAC
crates/plugins  manifest, registry, JSON-RPC stdio host and plugin builder guide
crates/jobs     durable JSON-backed pipeline job queue
crates/studio   platform server, workspaces, auth/RBAC, audit, jobs, plugins, web app
```

**Data** is a star or snowflake schema: typed columns, relationships with
detected cardinality, cross-filter direction and an active flag, calculated
columns, Power Query steps, and measures that are either a classic expression
tree or **DAX**.

**Storage engine** (`model.rs`, `engine.rs`) — the VertiPaq analogue. Each
relationship is resolved once into a `many row → one row` map; columns are
dictionary encoded on first use; filters are evaluated once per *distinct
value* and pushed to the fact table as a bitmap; group-by runs on tuples of
dictionary codes; distinct count is a bitmap over codes. Nothing is joined or
cloned per query, and the index is cached on the dataset by fingerprint.
Queries the engine cannot plan (many-to-many) fall back to the relationship
join, so behaviour never regresses.

**Formula engine** (`dax.rs`, `dax_eval.rs`) — a DAX lexer, Pratt parser and
evaluator with real filter context and row context: context transition,
`CALCULATE` / `CALCULATETABLE` with filter-argument override semantics,
`ALL` / `ALLEXCEPT` / `ALLSELECTED` / `REMOVEFILTERS` / `KEEPFILTERS`,
iterators (`SUMX`, `AVERAGEX`, `RANKX`, `CONCATENATEX`, `TOPN`, `FILTER`),
`RELATED` / `RELATEDTABLE` / `EARLIER`, `VAR … RETURN`, `SWITCH(TRUE(), …)`,
text, math and date functions, and time intelligence (`TOTALYTD/QTD/MTD`,
`DATESYTD`, `SAMEPERIODLASTYEAR`, `DATEADD`, `PARALLELPERIOD`,
`PREVIOUS*/NEXT*`, `DATESBETWEEN`, `DATESINPERIOD`, `STARTOF*/ENDOF*`). Filters
flow one side → many side, and back across bidirectional relationships.
Marked date tables get Power BI's "replace every date filter" rule.

Measured on the demo model (release build, `bench_engine_vs_join`):

| path | per query |
|---|---|
| relationship join (previous engine) | 5.44 ms |
| storage engine, same query | **60 µs (90×)** |
| 7-visual page, cached DataViews | 13 µs |
| DAX `[Sales YoY %]` | 55 µs |

**Query** groups rows, evaluates measures per group (DAX measures in a proper
filter context per group), orders, applies Top N with an `Others` bucket, and
returns a Power BI shaped `DataView`; tables and matrices also carry totals
evaluated at their own grain:

```rust
DataView {
  kind, columns: Vec<DataViewColumn>,  // display, queryRef, roles, type, format
  categories: Vec<Vec<Value>>,
  series: Vec<Series>,                 // name, values, highlights
  reduction: Option<Reduction>,        // groups before/after limit, rows scanned
}
```

**Workspace caching** — DataViews are memoised per visual by a fingerprint of the
model, measures, page/slicer filters, selection and the visual's query inputs,
so dragging or resizing never re-runs a query; the canvas scene is shared via
`Arc`; undo is a bounded ring that also snapshots the model for model edits.

**Pages** are a `Pages { items, active }` wrapper that derefs to the active
`Dashboard`, so page switching does not complicate the tool or query layers.
Visuals carry their own `filters`; the active page carries `filters` and a
`cross_filter_enabled` flag.

**Scene** is the renderer boundary. Every visual becomes `Item::Rect`, `Line`,
`Poly`, `Arc`, `Circle` or `Text` plus hit regions:

```
Visual + DataView + Theme ──► layout.rs ──► Scene ──┬─► GPUI canvas (window)
                                                    ├─► SVG   (export / resource)
                                                    └─► PNG   (resvg, agent eyes)
```

Because layout is UI independent, the agent's PNG and the user's screen come
from the same numbers. Ticks, margins and label skipping are ported from
Power BI's shipped `chartutils` (3/5/8 tick density, ordinal step
`ceil(n / max_ticks)`, 2px label padding, 6px tick marks, measured margins).

**Cross-filter** stores `{ source visual, field, values }`; every other visual
whose query touches the field's table — or any table connected through the
relationship graph — receives a `highlights` array in addition to its totals.
Bars, lines, pie slices and table rows dim everything outside the selection.

---

## Fidelity to Power BI

| concept | Power BI evidence | GraphCraft |
|---|---|---|
| chart = visual type + wells + query + format | `visualContainer.config.singleVisual`, `query`, `dataTransforms` | `Visual { kind, bindings, format }` |
| shaped data contract | `DataView` / `DataViewCategorical` / `highlights` | same names and shape |
| visual ↔ host boundary | `IVisual.update`, `IVisualHost` services | `data_view()` + `Scene` + selection/tooltip services |
| format objects | `categoryAxis`, `valueAxis`, `labels`, `legend`, `dataColors` | same object names in `set_format` |
| theme cascade | `dataColors`, `textClasses`, `visualStyles[*][*][*]` | palettes + per-visual `Format` |
| page filters / visual filters | filter cards with `(All)` | page + visual `Filter` lists with value checklists |
| axis behaviour | D3 axis, 3/5/8 ticks, ordinal skipping, measured margins | ported rules in `scale.rs` |
| cross-filter/highlight | `values` + `highlights` | same, through the relationship graph |
| shell | ribbon, view rail, three panes, page tabs, zoom | same layout in GPUI |
| storage engine | VertiPaq: dictionary encoding, relationship indexes | `ModelIndex`, code-tuple group-by |
| formula language | DAX with filter/row context, context transition | `dax.rs` + `dax_eval.rs` |
| Power Query | source + applied steps (M functions) | `Table { source, steps }`, 19 step kinds |
| visuals | slicer, matrix, waterfall, funnel, gauge, treemap, combo, multi-row card | all present |
| interactions | slicers, drill down/up, bookmarks, conditional formatting | all present |

Not copied: the M language itself (steps are structured, not M text), the
Analysis Services wire protocol, the visual sandbox, the service renderer,
Copilot's ranking model. See the evidence doc's confidence section.

---

## Project files and commands

```powershell
graphcraft                        # desktop app (+ MCP on 8787/8788)
graphcraft studio                 # local Fabric workspace on 127.0.0.1:8790
graphcraft --copilot --select v4  # open the demo in a specific UI state
graphcraft mcp                    # MCP over stdio (headless)
graphcraft serve --port 8787      # MCP over TCP + HTTP, headless
graphcraft render --out view.png  # render a dashboard or --visual v4
graphcraft demo --out demo.json   # write the demo workspace
graphcraft tools                  # full tool manifest as JSON
graphcraft call graphcraft_evaluate_dax '{"expression":"[Sales YTD]"}'
graphcraft --view data|model      # open a view; --dialog dax --expr "..." --run
```

Projects are a single JSON file: datasets (including rows), pages, dashboard
state, theme, selection, action log and revision. `save` / `open` work over MCP,
so an agent can persist and hand back a complete report.

## Tests and evidence

```powershell
cargo test --workspace              # 250+ tests across the workspace
.\scripts\studio-smoke.ps1         # live Studio: SQL, pipeline run, stream commit, SVG
.\scripts\mcp-smoke.ps1            # real MCP stdio session + PNG artifact
.\scripts\capture.ps1              # capture the running window (Windows)
```

Studio coverage: real Delta create/append/overwrite/reopen, schema JSON, SQL
projection/filter/group/order/limit and errors, expression evaluation, WAL
durability across reopen, micro-batch commits, stream schema coercion and
delete, every pipeline node kind, per-node errors skipping downstream, append
vs overwrite sinks, NL planning, config masking and secret storage, SSE parsing
and tool-call reassembly for all three wire protocols, agent tool loop and
step guard, and the Studio HTTP contract end-to-end. Platform coverage adds OIDC
URL/PKCE/state/JWKS/JWT validation, the full role/capability matrix, session
expiry, workspace isolation, multi-claimant job safety and recovery, plugin
manifest/registry/host/timeout/secret filtering, a real stdio plugin round trip,
and the local/OIDC login flow against a mock identity provider.

Covered: relationships and joins, grouping/aggregation/ratios, Top N + Others,
filters, page and visual filter propagation, cross-highlight arrays, pivot of a
series dimension, pages add/switch/delete/undo, text visuals with wrapping,
D3 tick math, ordinal label skipping, band-scale hit testing, scene/SVG
determinism, PNG encoding, format-object validation, audit findings, undo/redo,
save/load (including date types), planner phrasing, measure creation, the MCP
JSON-RPC round trip, plus: storage engine ≡ join path, DAX operators, CALCULATE
override/ALL/iterators/context transition, time intelligence, calculated columns
with RELATED, every Power Query step kind and step removal, date tables,
bidirectional relationships, every new visual kind, slicer filtering, drill
down/up, matrix totals, squarified treemap geometry and undo of model edits.

## Known limits

- Identity is OIDC (Okta/Entra/Google/generic) with server-side sessions held in
  memory: a process restart asks users to sign in again. Provider definitions are
  file/env configuration, not a full IdP admin UI.
- Plugins are trusted local code. Capabilities are declared, shown and audited,
  but there is no process sandbox yet. The host is out-of-process and secret/env
  filtered, not a security boundary.
- The job queue is durable but single-process; there is no cron trigger yet.
  Workspace storage is single-writer, so the Helm chart runs one replica with an
  RWO volume.
- Row-level security policies, a semantic-model registry and SIEM export are not
  implemented. Audit is per-workspace JSONL with no rotation. Lineage is derived
  from pipeline source/sink nodes, not column-level.
- Entra group overage and Google's missing standard group claim are not resolved;
  use explicit memberships for those providers.
- Streams are at-least-once across a crash (WAL + Delta commit). A duplicate
  batch after a crash is possible; exactly-once needs a distributed transaction.
- Pipelines run on demand. There is no cron/scheduler in this build.
- SQL covers a practical single-table subset (plus one equi-join in pipelines),
  not the full T-SQL surface. Delta log checkpoints and partitioning are not
  written yet, so very large tables would need compaction.
- DAX coverage is broad but not complete: no `USERELATIONSHIP`, `CROSSFILTER`,
  `SUMMARIZECOLUMNS`/`ADDCOLUMNS` table construction or calculation groups.
- Power Query steps are structured operations, not free-form M.
- Text is measured with a deterministic estimate so layout is identical
  everywhere; very unusual fonts may clip differently.
- Excel/SQL/Dataverse connectors, images, shapes and buttons are visible ribbon
  commands but disabled in this build.
- No drill-through pages, row-level security, or report-level themes beyond the
  five palettes.
- The GPUI Windows backend reports physical pixels as the logical viewport at
  non-100% DPI; the app compensates by dividing by the scale factor.


