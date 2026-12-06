# Start Studio on a scratch workspace and prove the core loop:
# seed -> SQL -> pipeline run -> stream commit -> report render.
# Usage: .\scripts\studio-smoke.ps1 [-Port 8799]

param([int]$Port = 8799)

$ErrorActionPreference = "Stop"
$root = Join-Path ([System.IO.Path]::GetTempPath()) ("graphcraft-smoke-" + [guid]::NewGuid().ToString("N").Substring(0, 8))
$exe = Join-Path $PSScriptRoot "..\target\debug\graphcraft-studio.exe"
if (-not (Test-Path $exe)) {
    throw "Build first: cargo +stable-x86_64-pc-windows-gnu build -p graphcraft-studio"
}

$log = Join-Path $root "studio.log"
New-Item -ItemType Directory -Path $root -Force | Out-Null
$p = Start-Process -FilePath $exe -ArgumentList @("--root", $root, "--port", "$Port") -PassThru -RedirectStandardError $log
$base = "http://127.0.0.1:$Port"

function Get-Json($path) { Invoke-RestMethod -Uri "$base$path" -Method Get }
function Post-Json($path, $body) {
    Invoke-RestMethod -Uri "$base$path" -Method Post -ContentType "application/json" -Body ($body | ConvertTo-Json -Depth 20)
}

try {
    $ready = $false
    for ($i = 0; $i -lt 60; $i++) {
        try { $null = Get-Json "/api/health"; $ready = $true; break } catch { Start-Sleep -Milliseconds 500 }
    }
    if (-not $ready) { throw "Studio did not start. Log:`n$(Get-Content $log -Raw)" }

    Write-Host "workspace: $root"
    $state = Get-Json "/api/state"
    Write-Host ("tables: " + $state.lake.tables.Count + "  pipelines: " + $state.pipelines.Count + "  streams: " + $state.streams.Count)

    $q = Post-Json "/api/lake/query" @{ sql = "SELECT order_date, SUM(total_sales) AS revenue FROM sales.sales GROUP BY order_date ORDER BY order_date DESC LIMIT 5" }
    Write-Host ("query rows: " + $q.rows.Count)
    $q.rows | ForEach-Object { Write-Host ("  " + ($_ -join "  ")) }

    $pipe = $state.pipelines | Select-Object -First 1
    $run = Post-Json "/api/pipelines/$($pipe.id)/run" @{}
    Write-Host ("pipeline: " + $run.status + " " + (($run.nodes | ForEach-Object { $_.name + "=" + $_.rows_out }) -join ", "))

    $evt = Post-Json "/api/streams/live_orders/events" @{ events = @(@{ event_id = "smoke-1"; ts = (Get-Date).ToUniversalTime().ToString("o"); region = "Europe"; product = "Contoso"; units = 2; revenue = 199.5 }) }
    Start-Sleep -Milliseconds 1200
    $tail = Get-Json "/api/streams/live_orders/events?after=0"
    Write-Host ("stream pending: " + $tail.status.pending + " committed: " + $tail.status.committed_events)

    $svg = Invoke-WebRequest -Uri "$base/api/report.svg?page=0" -UseBasicParsing
    Write-Host ("report svg: " + $svg.Content.Length + " bytes")

    $planned = Post-Json "/api/pipelines/plan" @{ prompt = "daily revenue from sales by region" }
    $plannedRun = Post-Json "/api/pipelines/$($planned.id)/run" @{}
    Write-Host ("NL pipeline: " + $plannedRun.status + " nodes: " + $plannedRun.nodes.Count)
    Write-Host "OK"
}
finally {
    if ($p -and -not $p.HasExited) { Stop-Process -Id $p.Id -Force }
    Write-Host "workspace kept at $root"
}
