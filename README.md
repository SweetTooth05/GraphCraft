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

## Quick start

```powershell
cargo run -p graphcraft                 # desktop app, demo dashboard
cargo run -p graphcraft -- tools        # print the MCP tool manifest
cargo test --workspace                  # 61 tests
```

> On this machine the MSVC C++ workload is absent, so builds use
> `cargo +stable-x86_64-pc-windows-gnu`. On a normal Windows Rust setup plain
> `cargo` works. The app targets Windows, macOS and Linux through GPUI.

The app opens with a seeded Contoso Sales model (four tables: one fact and three
dimensions, six measures, Jan 2023–Dec 2024, 3,603 line items), a seven-visual
dashboard, and three working views of the model.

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
- **Modeling** — Manage relationships (Model view), New measure, Sort by column
  (e.g. Month by `Month Index`), Theme, Format pane, Edit interactions
  (toggles cross-filter highlighting), Refresh.
- **View** — five palettes, Fit to page, 50% / 100%, pane toggles for Filters /
  Fields / Visualizations, Reset layout, Auto layout, Audit page.
- **File** — Open, Save, Save as, Export PNG, Export SVG, Publish, About, Exit.
- **Help** — About, Shortcuts, Docs, MCP setup.

### Views

![Insert ribbon](docs/screenshots/pbi-insert.png)

The **Data view** is a real table browser: table chips, typed columns, 200-row
page, right-aligned numerics.

![Data view](docs/screenshots/pbi-data.png)

The **Model view** draws the star schema: table cards with keys highlighted and
relationship lines between them.

![Model view](docs/screenshots/pbi-model.png)

### Building and filtering

Selecting a visual fills the wells and the Filters pane. Clicking a mark
cross-filters every related visual through the relationship graph — totals stay,
`highlights` carry the selection, bars/rows dim.

![Selected visual](docs/screenshots/pbi-selected.png)

![Cross-filter](docs/screenshots/pbi-crossfilter.png)

The Filters pane mirrors Power BI: page-level `(All)` cards expand into value
checklists, and the selected visual gets its own filter section.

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

### The tool surface (37 tools)

| group | tools |
|---|---|
| orient | `get_workspace`, `describe_dataset`, `query`, `list_visuals`, `get_visual` |
| build | `create_visual`, `add_visual`, `set_encoding`, `set_format`, `set_visual_kind`, `move_visual`, `duplicate_visual`, `delete_visual`, `auto_layout` |
| pages | `add_page`, `set_page`, `rename_page`, `delete_page` |
| filter | `set_page_filter`, `set_visual_filter`, `clear_filters`, `select`, `clear_selection`, `set_cross_filter` |
| model | `create_measure` |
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
```

**Data** is a star schema: typed columns, declared relationships, and measures
as a small expression tree (`Sum`, `Avg`, `Count`, `CountDistinct`, `Median`,
`Ratio`, `Difference`). Multi-table queries left-join through relationships.

**Query** groups rows, evaluates measures per group, orders, applies Top N with
an `Others` bucket, and returns a Power BI shaped `DataView`:

```rust
DataView {
  kind, columns: Vec<DataViewColumn>,  // display, queryRef, roles, type, format
  categories: Vec<Vec<Value>>,
  series: Vec<Series>,                 // name, values, highlights
  reduction: Option<Reduction>,        // groups before/after limit, rows scanned
}
```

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

Not copied: DAX, the Analysis Services engine, the visual sandbox, the service
renderer, Copilot's ranking model. See the evidence doc's confidence section.

---

## Project files and commands

```powershell
graphcraft                        # desktop app (+ MCP on 8787/8788)
graphcraft --copilot --select v4  # open the demo in a specific UI state
graphcraft mcp                    # MCP over stdio (headless)
graphcraft serve --port 8787      # MCP over TCP + HTTP, headless
graphcraft render --out view.png  # render a dashboard or --visual v4
graphcraft demo --out demo.json   # write the demo workspace
graphcraft tools                  # full tool manifest as JSON
```

Projects are a single JSON file: datasets (including rows), pages, dashboard
state, theme, selection, action log and revision. `save` / `open` work over MCP,
so an agent can persist and hand back a complete report.

## Tests and evidence

```powershell
cargo test --workspace
.\scripts\mcp-smoke.ps1            # real MCP stdio session + PNG artifact
.\scripts\capture.ps1              # capture the running window (Windows)
```

Covered: relationships and joins, grouping/aggregation/ratios, Top N + Others,
filters, page and visual filter propagation, cross-highlight arrays, pivot of a
series dimension, pages add/switch/delete/undo, text visuals with wrapping,
D3 tick math, ordinal label skipping, band-scale hit testing, scene/SVG
determinism, PNG encoding, format-object validation, audit findings, undo/redo,
save/load, planner phrasing, measure creation, and the MCP JSON-RPC round trip.

## Known limits

- Two `DataView` shapes (`categorical`, `single`); no matrix/tree yet.
- Measures are an expression tree, not DAX; no time intelligence.
- Text is measured with a deterministic estimate so layout is identical
  everywhere; very unusual fonts may clip differently.
- Excel/SQL/Dataverse connectors, images, shapes and buttons are visible ribbon
  commands but disabled in this build.
- No bookmarks, drill-through or report-level themes beyond the five palettes.
- The GPUI Windows backend reports physical pixels as the logical viewport at
  non-100% DPI; the app compensates by dividing by the scale factor.
