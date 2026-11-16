# How graphing works in Power BI — evidence

This is the artifact evidence GraphCraft's design is based on. It separates what
was **observed** in shipped files from what is **derived** from a published
contract and what remains **unknown**.

Nothing here was learned from a screenshot or a marketing page. The evidence is
bytes from a report package and from Microsoft's published visual SDK packages.

- Investigation date: 2026-11-17
- Method: REA (`inspect_artifact`, `analyze_javascript_application`) plus direct
  inspection of extracted package members and TypeScript declarations.
- Power BI Desktop was **not executed**. No DAX engine, service renderer or
  visual sandbox internals were observed.

---

## 1. What was analysed

| artifact | sha256 | notes |
|---|---|---|
| `Sales - L09 Start.pbix` (Microsoft Press sample) | `361692b31bf3106de436871fce95b9a68a1625d0b18751ec940140257f9db4ec` | 14 ZIP members: `Report/Layout`, `DataModel`, `DiagramLayout`, `Metadata`, `Settings`, `SecurityBindings`, `Version`, `[Content_Types].xml`, 4 image resources, 2 theme JSON files |
| `Sales - L03 Start.pbix` | `64bcdd1d7bce733a2f0960f0e2c52610cb14f3d76c325cb6c80935d98b270014` | same family, earlier lesson |
| `Report/Layout` inside L09 | `2558853935fc67e2cd9fa13a6a8507993c2e3a886600a4b5a9b061f17b66c0fa` | 141,444 bytes, UTF-16LE JSON |
| `powerbi-visuals-api@5.11.1` npm tarball | `fa9f967e28ff24d78c251426e1b4414c54365463ca625effdd1e26b4397ed95b` | visual contract + capabilities schema |
| `powerbi-visuals-utils-chartutils@9.0.0` tarball | `5bb43cae1e655daf2e447f0153d0c094055b7d8635292af4079a25b588c08890` | shipped axis / label / legend implementation |
| `powerbi-visuals-utils-dataviewutils@7.0.0` tarball | `8d0db5605e0cdc112c1e73a68edded94d3317c4a3cf698cc9c2c50705ba99f0b` | role + dataview helpers |

REA evidence records:

- container inventory, `sha256 361692b3…` — evidence `ev_5b15ce55e86118f9294b2bb5897e3a2f6db0dc40f6e07125e7171b378aca552a`
- JavaScript analysis of `lib/axis/axis.js`, `axisScale.js`, `labelLayoutStrategy.js`, `dataLabelManager.js`, `legend.js` — 5 files, 7,106 AST nodes, 124 findings — evidence `ev_b144b65409db76ac14f03ef6dd1472fffef2e948ef6d3a738ffc107f18572c4f`

The extracted column-chart container is kept in
[`docs/evidence/layout-column-chart.json`](evidence/layout-column-chart.json) and the
lesson-by-lesson visual inventory in
[`docs/evidence/lesson-progression.txt`](evidence/lesson-progression.txt).

---

## 2. The pipeline, as observed

```
.pbix (ZIP)
 └─ Report/Layout (UTF-16LE JSON)
     └─ section → visualContainer
         ├─ config.singleVisual.visualType        "clusteredColumnChart"
         ├─ config.singleVisual.projections       well → queryRef[]
         ├─ config.singleVisual.prototypeQuery    From / Select / OrderBy
         ├─ objects                               format properties (axis, labels…)
         ├─ query.Commands[0].SemanticQueryDataShapeCommand
         │    ├─ Query      From / Select / OrderBy
         │    └─ Binding    Primary.Groupings [[0,1]], DataReduction…
         ├─ dataTransforms
         │    ├─ objects      same format props, resolved
         │    ├─ queryMetadata.Select  display names, type codes, format strings
         │    └─ selects      DataView-style column metadata (roles, type, expr)
         └─ x / y / width / height, tabOrder
```

Then, at run time, the host resolves the query, applies `DataReduction`, and
hands the visual a `DataView` shaped by the visual's `capabilities`
(`dataRoles` + `dataViewMappings`). The visual renders it with its own code
(SVG/D3 for the core visuals) and talks back through `IVisualHost` services:
selection, tooltips, colour palette, format persistence, filters, drill.

### 2.1 A chart is data, not code

The column chart in the sample report (`Overview` page, container 0) is fully
described by these persisted fields:

```jsonc
// config.singleVisual
"visualType": "clusteredColumnChart",
"projections": {
  "Category": [{ "queryRef": "Sales Territory.Sales Territory Continent", "active": true }],
  "Y":        [{ "queryRef": "Sales.Total Sales" }]
},
"prototypeQuery": {
  "Version": 2,
  "From": [{ "Name": "s", "Entity": "Sales Territory", "Type": 0 },
           { "Name": "s1", "Entity": "Sales", "Type": 0 }],
  "Select": [
    { "GroupRef": { "Expression": { "SourceRef": { "Source": "s" } },
                    "Property": "Sales Territory Continent",
                    "GroupedColumns": [ /* Country */ ] },
      "Name": "Sales Territory.Sales Territory Continent",
      "NativeReferenceName": "Sales Territory Continent" },
    { "Measure": { "Expression": { "SourceRef": { "Source": "s1" } },
                   "Property": "Total Sales" },
      "Name": "Sales.Total Sales", "NativeReferenceName": "Total Sales" }
  ],
  "OrderBy": [{ "Direction": 1, "Expression": { "Measure": { … "Total Sales" } } }]
}
```

→ [`layout-column-chart.json:66-137`](evidence/layout-column-chart.json)

The executable query repeats the select list and adds the shape:

```jsonc
"query": { "Commands": [ { "SemanticQueryDataShapeCommand": {
  "Query": { … },
  "Binding": {
    "Primary": { "Groupings": [ { "Projections": [0, 1] } ] },
    "DataReduction": { "DataVolume": 4, "Primary": { "Window": { "Count": 1000 } } },
    "Version": 1
  },
  "ExecutionMetricsKind": 1
} } ] }
```

→ [`layout-column-chart.json:216-301`](evidence/layout-column-chart.json)

`DataReduction.DataVolume` plus `Window.Count` is the persisted reduction
contract: the host may send fewer than all groups and tells the visual.

### 2.2 Formatting is a separate `objects` document

The same visual persists axis and label settings as Power BI `objects`:

```jsonc
"objects": {
  "categoryAxis": [{ "properties": { "showAxisTitle": { "expr": { "Literal": { "Value": "false" } } } } }],
  "valueAxis":    [{ "properties": {
      "start": { "expr": { "Literal": { "Value": "0D" } } },
      "end":   { "expr": { "Literal": { "Value": "15000000D" } } },
      "showAxisTitle": { "expr": { "Literal": { "Value": "false" } } } } }],
  "labels":       [{ "properties": {
      "show": true, "labelPosition": "InsideEnd", "labelPrecision": "1L" } }]
}
```

→ [`layout-column-chart.json:302-371`](evidence/layout-column-chart.json)

`0D` is a double literal and `1L` an integer literal. These are the same
property names (`categoryAxis`, `valueAxis`, `labels`, `legend`, `dataColors`)
GraphCraft uses in its format patch API.

### 2.3 Column metadata carries roles, types and format strings

`dataTransforms.selects` / `queryMetadata.Select` are the persisted cousin of
`DataViewMetadataColumn`: display name, query ref, role booleans, underlying
type code, format string, sort direction.

```jsonc
{ "displayName": "Total Margin %",
  "format": "0.00%;-0.00%;0.00%",
  "queryName": "Sales.Total Margin %",
  "roles": { "Y": true },
  "sort": 2, "sortOrder": 0,
  "type": { "category": null, "underlyingType": 259 },
  "expr": { "Measure": { … } } }
```

→ [`layout-column-chart.json:388-420`](evidence/layout-column-chart.json)

This is why a measure dropped into a well keeps its `$#,0` or `0.00%` format
all the way to the axis and data labels.

### 2.4 Hierarchies expand into multiple category columns

A bar chart bound to `Product Hierarchy` writes one select per level:

```jsonc
{ "displayName": "Product Category",    "queryName": "Product.Product Hierarchy.Product Category",
  "roles": { "Category": true }, "type": { "underlyingType": 1 },
  "expr": { "HierarchyLevel": { "Expression": { "Hierarchy": … }, "Level": "Product Category" } } },
{ "displayName": "Product Subcategory", "queryName": "Product.Product Hierarchy.Product Subcategory", … }
```

Seven visual containers across the L09 report persist between 1 and 7 projections;
the KPI persists three wells (`Indicator`, `TrendLine`, `Goal`) and the table
persists seven `Values`. The pattern is uniform: wells in, query refs out.

### 2.5 Reports grow visual by visual

`lesson-progression.txt` (produced from all seven sample files) shows the same
report being built up:

| file | pages | visuals |
|---|---|---|
| L03 | 1 | 0 |
| L04 | 1 | 0 |
| L05 | 1 | 1 × `tableEx` |
| L06 | 2 | 2 × `tableEx` |
| L07 | 2 | 2 × `tableEx` |
| L08 | 2 | column, bar, line, KPI, card, 2 slicers, table |
| L09 | 4 | L08 + table, action button, pie |

A saved report is a list of containers with queries and format objects. There is
no chart "program" anywhere.

---

## 3. The contract a visual receives

`powerbi-visuals-api@5.11.1`, `src/visuals-api.d.ts`:

```ts
export interface DataView {                     // :388
  metadata: DataViewMetadata;
  categorical?: DataViewCategorical;
  single?: DataViewSingle;
  tree?: DataViewTree;
  table?: DataViewTable;
  matrix?: DataViewMatrix;
  scriptResult?: DataViewScriptResultData;
}

export interface DataViewCategorical {          // :526
  categories?: DataViewCategoryColumn[];
  values?: DataViewValueColumns;
}

export interface DataViewValueColumn            // :558
  extends DataViewCategoricalColumn {
  values: PrimitiveValue[];
  highlights?: PrimitiveValue[];
  identity?: visuals.CustomVisualOpaqueIdentity;
}
```

`DataViewMetadataColumn` (`:424-482`) carries `displayName`, `queryName`,
`format`, `type`, `isMeasure`, `roles: { [name]: boolean }`, `groupName`,
`sort`, `sortOrder`, and precomputed aggregates (`min`, `max`, `average`,
`median`, `count`, `percentiles`).

`highlights` is the array that makes Power BI's cross-highlighting possible: it
holds the values for the *selected* subset, while `values` holds the unfiltered
totals. GraphCraft implements exactly this pair.

The visual side:

```ts
export interface IVisual extends extensibility.IVisual {   // :1795
  update<T>(options: VisualUpdateOptions, viewModel?: T): void;
  destroy?(): void;
  getFormattingModel?(): visuals.FormattingModel | undefined;
}

export interface IVisualHost extends extensibility.IVisualHost {  // :1809
  createSelectionIdBuilder: () => visuals.ISelectionIdBuilder;
  createSelectionManager: () => ISelectionManager;
  colorPalette: ISandboxExtendedColorPalette;
  persistProperties: (changes: VisualObjectInstancesToPersist) => void;
  applyJsonFilter: (filter, objectName, propertyName, action) => void;
  tooltipService: ITooltipService;
  drill: (args: DrillArgs) => void;
  …
}
```

So a visual never touches the model. It gets a shaped `DataView`, draws it, and
asks the host for colours, selections, tooltips, filters and format persistence.

---

## 4. How a visual declares what it needs

`schema.capabilities.json` defines `dataRoles` (`:11-17`) and `dataViewMappings`
(`:18-24`), with `bind` / `for` / `select` and `dataReductionAlgorithm`
(e.g. `:318-330`, `:481-520`). A mapping says "put the role named `Category`
here, up to N items, and reduce with a window of M". The host uses that to shape
the `DataView` before calling `update()`.

This is the layer Copilot sits above: a Copilot chart suggestion is a
`visualType` plus field assignments into these wells. The contract is public;
the suggestion logic is not.

---

## 5. The shipped axis implementation

`powerbi-visuals-utils-chartutils@9.0.0`, `lib/axis/axis.js`. The file is D3
based:

```js
import { scaleLinear, scaleLog, scaleBand, scalePoint } from "d3-scale";  // :25
import { axisLeft, axisBottom, axisTop, axisRight } from "d3-axis";       // :26
import { min, max, bisect } from "d3-array";                              // :27
```

Layout constants (`:45-52`):

```js
const TickLabelPadding = 2;
const MinOrdinalRectThickness = 20;
const stackedAxisPadding = 5;
const TextHeightConstant = 10;
const MinTickCount = 2;
const DefaultBestTickCount = 3;
const ScalarTickLabelPadding = 3;
```

Tick density is a pure function of pixel span (`:53-70`):

```js
export function getRecommendedNumberOfTicksForXAxis(availableWidth) {
  if (availableWidth < 300) return 3;
  if (availableWidth < 500) return 5;
  return 8;
}
export function getRecommendedNumberOfTicksForYAxis(availableWidth) {
  if (availableWidth < 150) return 3;
  if (availableWidth < 300) return 5;
  return 8;
}
```

Integer domains get fewer ticks than continuous ones (`:81-101`), ordinal axes
drop labels rather than rotating them (`:120-132`, `step = ceil(len / maxTicks)`),
and quantitative ticks come from the D3 scale with a minimum interval
(`:133-163`).

Axis construction (`:483-558`) uses `axisLeft`/`axisBottom` with
`.tickSize(6).ticks(bestTickCount).tickValues(tickValues)`, then measures the
text to compute margins (`getTickLabelMargins`, `:221-343`). Category label
width is `categoryThickness - TickLabelPadding * 2` (`:534-536`).

GraphCraft ports these rules directly (see `crates/core/src/scale.rs`), including
the 3/5/8 tick counts, ordinal label skipping, `text_width`-based margins and
6px tick marks.

---

## 6. Theme and format cascade

The report package carries two themes:

- base `CY23SU08.json` — keys `name`, `dataColors`, `foreground`,
  `foregroundNeutralSecondary`, `foregroundNeutralTertiary`, `background`,
  `backgroundLight`, `backgroundNeutral`, `tableAccent`, `good`, `neutral`,
  `bad`, `maximum`, `center`, `minimum`, `null`, `hyperlink`, `visitedHyperlink`,
  `textClasses`, `visualStyles`.
  `dataColors[0..7]` = `#118DFF, #12239E, #E66C37, #6B007B, #E044A7, #744EC2,
  #D9B300, #D64550`; `textClasses` defines `callout` 45px, `title` 12px,
  `header` 12px Semibold, `label` 10px in DIN/Segoe UI.
- report theme `Performance_Dashboard_Theme_Co…json` — a 500+ entry `dataColors`
  sequence plus `visualStyles: { "*": { "*": { "*": [{ "color": … }] } } }`.

That wildcard path is the format-property cascade: visual type / object /
property, with `*` as the default. It is why `categoryAxis.showAxisTitle` can be
set globally and then overridden per visual. GraphCraft keeps a per-visual
`Format` object and a theme palette, which is the same split in a smaller scope.

---

## 7. What this means for a clone

| stage | Power BI | GraphCraft |
|---|---|---|
| persistence | `visualContainer` with `visualType`, wells, `prototypeQuery`, `objects` | `Visual { kind, bindings, format, rect }` |
| data request | `SemanticQueryDataShapeCommand` + `Binding` + `DataReduction` | `Query { group_by, values, filters, order_by, top_n }` |
| contract | `DataView` (categorical / table / single / matrix / tree) | `DataView` (categorical / single) + `highlights` |
| shaping | host, driven by `capabilities.dataViewMappings` | `Visual::data_view`, role wells → query + pivot |
| rendering | visual code, SVG/D3 for core visuals | `Scene` items → GPUI quads/paths, SVG, PNG |
| formatting | `objects` + theme cascade | `Format` + `objects` patch + palette |
| interaction | selection manager, cross-filter/highlight, tooltips | `Selection`, `highlights`, hit regions, tooltip |
| authorship | human + Copilot suggestions | human + MCP agents + local planner, all through one typed tool surface |

---

## 8. Confidence and gaps

**Observed (shipped bytes):** the ZIP layout, the report schema fields, the
projection/query/format documents, the capability schema, the `DataView` and
`IVisualHost` declarations, the D3 axis code and its constants, both themes.

**Derived (contract, not execution):** that the host shapes rows into
`DataView` according to `dataViewMappings`; that `highlights` are the selected
subset; that `DataReduction` is applied before `update`. The typings and the
persisted `Binding`/`DataReduction` objects support this, but no live host was
observed.

**Unknown:** the DAX engine and how measures are evaluated; the service-side
renderer for core visuals; the visual sandbox/iframe boundary; Copilot's
suggestion model and ranking; the exact `DataModel` (ABF) encoding inside the
`.pbix` (not decompiled); pointer/selection identity internals
(`CustomVisualOpaqueIdentity`).

GraphCraft therefore copies the **contract and the layout rules**, not the
engine. Its measures are a small, explicit expression tree; its scenes are
deterministic and renderer independent; its audit is GraphCraft's own design,
not something observed in Power BI.
