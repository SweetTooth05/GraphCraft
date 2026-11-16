# Agent session (MCP stdio)

Recorded by `scripts/mcp-smoke.ps1` against the built binary. One server process, one workspace, eight JSON-RPC messages.

| step | tool | result |
|---|---|---|
| 1 | initialize | protocol + serverInfo |
| 2 | graphcraft_get_workspace | revision and visual inventory |
| 3 | graphcraft_suggest_visual | recommendation + rationale |
| 4 | graphcraft_create_visual | new visual v8 |
| 5 | graphcraft_audit | findings for the whole dashboard |
| 6 | graphcraft_render | PNG for v8 (the agent's eyes) |
| 7 | graphcraft_save | project JSON |

## 1. Orientation
```
Contoso Sales ├é┬╖ revision 1
Dataset: Contoso Sales (3603 rows, 6 measures)
7 visuals: Total sales (v1), Margin % (v2), Revenue by month (v3), Revenue by continent (v4), Top subcategories (v5), Mix by category (v6), Country detail (v7)
Theme: powerbi
Next: graphcraft_describe_dataset, graphcraft_audit, graphcraft_render
```

## 2. Recommendation
```
Line chart ├óΓé¼ΓÇ¥ A date field on the x axis with a measure on the y axis is a time series; a line encodes change over time better than bars.
Wells: Category=Date, Values=Total Sales
Alternatives: Bar chart, Column chart, Table, Pie chart
```

## 3. Create
```
Created Line chart v8 at 16,904 (420x280). Format set: line.showPoints, legend.position. fields: 3.
Month | 2023 | 2024
------+------+-----
Jan | 1,787,247 | 2,215,658
Feb | 1,715,848 | 2,000,728
Mar | 2,138,378 | 2,048,251
Apr | 1,854,392 | 2,171,859
May | 2,032,590 | 2,566,165
Jun | 2,000,086 | 2,571,058
Jul | 2,236,167 | 2,515,320
Aug | 2,276,082 | 2,244,572
... 4 more groups

```

## 4. Audit
```
[medium] off-canvas (v8)
  'Agent: revenue by month' extends past the canvas.
```

## 5. Render
```
Rendered PNG 840x560 at 2x (27865 bytes, 57 items).
```

![agent created chart](agent-chart.png)

Saved project: `agent-project.json` (Saved C:\Users\kevil\.t3\projects\graphcraft\docs\agent-run\agent-project.json).
