# Drive GraphCraft over MCP stdio the way an external agent would:
# orient -> suggest -> create -> audit -> look at the result -> save.
# One server process, so the whole session shares one workspace.
# Writes docs/agent-run/agent-session.md, agent-chart.png and agent-project.json.
param(
  [string]$Exe = ".\target\debug\graphcraft.exe",
  [string]$OutDir = "docs/agent-run"
)

New-Item -ItemType Directory -Force $OutDir | Out-Null
$outPath = (Join-Path (Get-Location) $OutDir)

# Decode the child process' UTF-8 stdout correctly (Windows PowerShell 5.1).
[Console]::OutputEncoding = [Text.Encoding]::UTF8
$OutputEncoding = [Text.Encoding]::UTF8

function Call($id, $tool, $toolArgs) {
  @{
    jsonrpc = "2.0"; id = $id; method = "tools/call";
    params = @{ name = $tool; arguments = $toolArgs }
  } | ConvertTo-Json -Depth 12 -Compress
}

$requests = @(
  (@{ jsonrpc = "2.0"; id = 1; method = "initialize"; params = @{ protocolVersion = "2025-06-18"; clientInfo = @{ name = "graphcraft-smoke" } } } | ConvertTo-Json -Depth 8 -Compress),
  (@{ jsonrpc = "2.0"; method = "notifications/initialized" } | ConvertTo-Json -Depth 4 -Compress),
  (Call 2 "graphcraft_get_workspace" @{}),
  (Call 3 "graphcraft_suggest_visual" @{ fields = @("Calendar.Date", "Sales.Total Sales"); intent = "trend" }),
  (Call 4 "graphcraft_create_visual" @{
      kind = "line"
      title = "Agent: revenue by month"
      fields = @{
        category = @("Calendar.Month")
        series = @("Calendar.Year")
        values = @("Sales.Total Sales")
      }
      objects = @{
        legend = @{ position = "top" }
        line = @{ showPoints = $false }
      }
    }),
  (Call 5 "graphcraft_audit" @{}),
  (Call 6 "graphcraft_render" @{ visual_id = "@last"; format = "png"; scale = 2 }),
  (Call 7 "graphcraft_save" @{ path = (Join-Path $outPath "agent-project.json") })
)

$out = $requests | & $Exe mcp 2>$null
$byId = @{}
foreach ($line in $out) {
  if (-not $line.Trim()) { continue }
  try {
    $r = $line | ConvertFrom-Json
    if ($null -ne $r.id) { $byId[[int]$r.id] = $r }
  } catch { Write-Warning "non-json output line" }
}

function TextOf($resp) {
  if ($null -eq $resp) { return "(no response)" }
  if ($resp.result.isError) { return "ERROR: " + $resp.result.content[0].text }
  return $resp.result.content[0].text
}

$created = $byId[4].result.structuredContent
$newId = $created.visual_id
if (-not $newId) { throw "create_visual did not return an id: $(TextOf $byId[4])" }

$render = $byId[6]
$imageContent = $render.result.content | Where-Object { $_.type -eq "image" } | Select-Object -First 1
if ($imageContent) {
  [IO.File]::WriteAllBytes((Join-Path $outPath "agent-chart.png"), [Convert]::FromBase64String($imageContent.data))
} else {
  throw "render returned no image"
}

$md = @()
$md += "# Agent session (MCP stdio)"
$md += ""
$md += "Recorded by ``scripts/mcp-smoke.ps1`` against the built binary. One server process, one workspace, eight JSON-RPC messages."
$md += ""
$md += "| step | tool | result |"
$md += "|---|---|---|"
$md += "| 1 | initialize | protocol + serverInfo |"
$md += "| 2 | graphcraft_get_workspace | revision and visual inventory |"
$md += "| 3 | graphcraft_suggest_visual | recommendation + rationale |"
$md += "| 4 | graphcraft_create_visual | new visual $newId |"
$md += "| 5 | graphcraft_audit | findings for the whole dashboard |"
$md += "| 6 | graphcraft_render | PNG for $newId (the agent's eyes) |"
$md += "| 7 | graphcraft_save | project JSON |"
$md += ""
$md += "## 1. Orientation"
$md += '```'
$md += TextOf $byId[2]
$md += '```'
$md += ""
$md += "## 2. Recommendation"
$md += '```'
$md += TextOf $byId[3]
$md += '```'
$md += ""
$md += "## 3. Create"
$md += '```'
$md += TextOf $byId[4]
$md += '```'
$md += ""
$md += "## 4. Audit"
$md += '```'
$md += TextOf $byId[5]
$md += '```'
$md += ""
$md += "## 5. Render"
$md += '```'
$md += TextOf $render
$md += '```'
$md += ""
$md += "![agent created chart](agent-chart.png)"
$md += ""
$md += "Saved project: ``agent-project.json`` ($(TextOf $byId[7]))."
$md | Set-Content (Join-Path $outPath "agent-session.md") -Encoding utf8

Write-Output "wrote $OutDir/agent-session.md, agent-chart.png, agent-project.json (visual $newId)"
