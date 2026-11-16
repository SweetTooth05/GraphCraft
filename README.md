# GraphCraft

**Data visualisation that an agent can actually use.** A Rust desktop app built
on GPUI, with a Power BI–shaped field/well model, cross-filtering, an agent
console, and an MCP server that exposes the *same* tools the UI calls.

![GraphCraft](docs/screenshots/app-window.png)

Power BI's core idea is simple and excellent: a chart is a *declarative
container* (visual type + field wells + query + format objects), not a program.
A host resolves the query against a model and hands the visual a shaped
`DataView`. GraphCraft adopts that contract, then makes the whole surface
addressable over MCP — so an agent can create, format, cross-filter, audit and
**look at** a visual instead of guessing.

See [docs/powerbi-evidence.md](docs/powerbi-evidence.md) for the shipped-artifact
evidence behind the design (report package schema, `DataView`/`IVisualHost`
typings, the real D3 axis implementation and theme cascade).

---

## Quick start

```powershell
cargo run -p graphcraft            # desktop app, demo dashboard
cargo run -p graphcraft -- tools   # print the MCP tool manifest
cargo test --workspace             # 55 tests
```

> On this machine the MSVC C++ workload is absent, so builds use
> `cargo +stable-x86_64-pc-windows-gnu`. On a normal Windows Rust setup plain
> `cargo` works. The app targets Windows, macOS and Linux through GPUI.

The app opens with a seeded Contoso Sales model (four tables: one fact and three
dimensions, six measures, Jan 2023–Dec 2024, 3,603 line items) and a
seven-visual dashboard.

### Using it

| area | what you can do |
|---|---|
| **Fields** (left) | click a column or measure to add it to the selected visual; with nothing selected it creates a card/table |
| **Canvas** (centre) | click a card to select; drag its title to move; drag the bottom-right handle to resize; click a mark to cross-filter |
| **Inspector** (right) | change chart type, edit wells (× removes), toggle labels/grid/legend/stacking, sort, Top N, duplicate, delete, see the design audit |
| **Agent** (bottom) | run a deterministic local instruction (`revenue by month as a line chart`, `top 5 products by revenue`, `show data labels`, `audit the dashboard`) or connect an external MCP agent |
| **Top bar** | palette, CSV import, project save, dashboard PNG export, live MCP address |

Cross-filter is the Power BI behaviour: selecting `Europe` keeps the totals but
sends `highlights` to every related visual, which dims the rest and overlays the
selected share.

![Cross-filter](docs/screenshots/app-crossfilter.png)

---

## Agent native, from the inside out

Three clients share one implementation (`crates/core/src/tools.rs`):

1. **The desktop UI** — every button is a tool call, recorded as a human action.
2. **A local planner** — offline, deterministic, no model required. It turns a
   short instruction into the same typed tool calls (`graphcraft_plan`).
3. **MCP clients** — Claude Code, Codex, Cursor or a scripted agent.

### Connect an agent

Claude Code / any stdio MCP client:

```powershell
claude mcp add graphcraft -- "C:\path\to\graphcraft.exe" mcp
```

Or copy [`mcp.example.json`](mcp.example.json) into your client and fix the path.

While the desktop app is running it also serves:

- **TCP** `127.0.0.1:8787` — newline-delimited JSON-RPC
- **HTTP** `127.0.0.1:8788/mcp` — `POST` a JSON-RPC message, get JSON back

Agent edits appear in the UI within ~350 ms, are attributed in the action log,
and are undoable exactly like human edits.

### The tool surface

| group | tools |
|---|---|
| orient | `graphcraft_get_workspace`, `graphcraft_describe_dataset`, `graphcraft_query`, `graphcraft_list_visuals`, `graphcraft_get_visual` |
| build | `graphcraft_create_visual`, `graphcraft_set_encoding`, `graphcraft_set_format`, `graphcraft_set_visual_kind`, `graphcraft_move_visual`, `graphcraft_duplicate_visual`, `graphcraft_delete_visual`, `graphcraft_auto_layout` |
| think | `graphcraft_suggest_visual`, `graphcraft_audit`, `graphcraft_plan` |
| see | `graphcraft_render` (PNG or SVG content), `graphcraft_export` |
| interact | `graphcraft_select` (cross-filter), `graphcraft_clear_selection`, `graphcraft_set_theme` |
| govern | `graphcraft_history`, `graphcraft_undo`, `graphcraft_redo`, `graphcraft_save`, `graphcraft_open`, `graphcraft_load_csv` |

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

- **The agent can see.** `graphcraft_render` returns a PNG rendered from the same
  `Scene` the GPU paints, so the model checks its work instead of describing it.
- **Ground truth in one call.** `graphcraft_get_workspace` returns revision,
  dataset summary, selection and every visual with its wells.
- **Design critique, not autocomplete.** `graphcraft_audit` is grounded in the
  actual DataView: slice counts, bar counts, truncated axes, duplicate visuals,
  overlap, contrast, tiny labels — each with a concrete fix call.
- **Recommendations explain themselves.** `graphcraft_suggest_visual` returns a
  rationale, alternatives and warnings; intent can be `compare`, `trend`,
  `composition`, `distribution`, `relationship` or `detail`.
- **Every edit is reversible and attributed.** Snapshots feed `undo`/`redo`; the
  action log records actor, tool, summary, rationale and revision.
- **Same surface offline.** The local planner exercises the identical tool path,
  so nothing is only reachable through a model.

A real session is recorded in
[docs/agent-run/agent-session.md](docs/agent-run/agent-session.md):
`get_workspace → suggest_visual → create_visual → audit → render → save`.
Its output: ![agent-run](docs/agent-run/agent-chart.png)

---

## Architecture

```
crates/core     model + query engine + scene layout + audit + SVG/PNG + tools
crates/mcp      JSON-RPC server, stdio / TCP / HTTP transports
crates/app      GPUI window, panels, canvas painting, CLI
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
whose query touches the field's table (or a table connected through the
relationship graph) receives a `highlights` array in addition to its totals.
Bars, lines, pie slices and table rows dim everything outside the selection.

---

## Fidelity to Power BI

| concept | Power BI evidence | GraphCraft |
|---|---|---|
| chart = visual type + wells + query + format | `visualContainer.config.singleVisual`, `query`, `dataTransforms` | `Visual { kind, bindings, format }` |
| shaped data contract | `DataView` / `DataViewCategorical` / `highlights` | same names and shape |
| visual ↔ host boundary | `IVisual.update`, `IVisualHost` services | `data_view()` + `Scene` + selection/tooltip services in the app |
| format objects | `categoryAxis`, `valueAxis`, `labels`, `legend`, `dataColors` | same object names in `graphcraft_set_format` |
| theme cascade | `dataColors`, `textClasses`, `visualStyles[*][*][*]` | palettes + per-visual `Format` |
| axis behaviour | D3 axis, 3/5/8 ticks, ordinal skipping, measured margins | ported rules in `scale.rs` |
| cross-filter/highlight | `values` + `highlights` | same, through the relationship graph |

Not copied: DAX, the Analysis Services engine, the visual sandbox, the service
renderer, Copilot's ranking model. See the evidence doc's confidence section.

---

## Project files and commands

```powershell
graphcraft                        # desktop app (+ MCP on 8787/8788)
graphcraft mcp                    # MCP over stdio (headless)
graphcraft serve --port 8787      # MCP over TCP + HTTP, headless
graphcraft render --out view.png  # render a dashboard or --visual v4
graphcraft demo --out demo.json   # write the demo workspace
graphcraft tools                  # full tool manifest as JSON
```

Projects are a single JSON file: datasets (including rows), dashboard, theme,
selection, action log and revision. `graphcraft_save` / `graphcraft_open` work
over MCP, so an agent can persist and hand back a complete dashboard.

## Tests and evidence

```powershell
cargo test --workspace
.\scripts\mcp-smoke.ps1            # real MCP stdio session + PNG artifact
.\scripts\capture.ps1              # capture the running window (Windows)
```

Covered: relationships and joins, grouping/aggregation/ratios, Top N + Others,
filters, cross-highlight arrays, pivot of a series dimension, D3 tick math,
ordinal label skipping, band-scale hit testing, scene/SVG determinism, PNG
encoding, format-object validation, audit findings, undo/redo, save/load,
planner phrasing, and the MCP JSON-RPC round trip.

## Known limits

- Two `DataView` shapes (`categorical`, `single`); no matrix/tree yet.
- Measures are an expression tree, not DAX; no time intelligence.
- Text is measured with a deterministic estimate so layout is identical
  everywhere; very unusual fonts may clip differently.
- One dashboard per project, no report pages/bookmarks.
- The GPUI Windows backend reports physical pixels as the logical viewport at
  non-100% DPI; the app compensates by dividing by the scale factor.
