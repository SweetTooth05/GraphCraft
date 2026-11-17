# Capture the GraphCraft window to a PNG (Windows only).
# Usage: .\scripts\capture.ps1 -Out docs\screenshots\app.png [-Click 520,270] [-Width 1990] [-Height 1190]
param(
  [string]$Out = "docs/screenshots/app-window.png",
  [int[]]$Click = @(),
  [int]$Width = 1990,
  [int]$Height = 1190
)

Add-Type @"
using System;
using System.Runtime.InteropServices;
public class GraphCraftWin {
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] public static extern void mouse_event(uint f, uint dx, uint dy, uint d, IntPtr e);
  [DllImport("user32.dll")] public static extern bool MoveWindow(IntPtr h, int x, int y, int w, int h2, bool repaint);
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr h, IntPtr hdc, uint flags);
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
  [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int n);
  [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
  public struct RECT { public int Left, Top, Right, Bottom; }
}
"@

$proc = Get-Process graphcraft -ErrorAction SilentlyContinue | Select-Object -First 1
if (-not $proc) { throw "GraphCraft is not running" }

[GraphCraftWin]::ShowWindow($proc.MainWindowHandle, 9) | Out-Null
[GraphCraftWin]::SetForegroundWindow($proc.MainWindowHandle) | Out-Null
[GraphCraftWin]::MoveWindow($proc.MainWindowHandle, 4, 4, $Width, $Height, $true) | Out-Null
Start-Sleep -Milliseconds 900

if ($Click.Count -ne 2) {
  # Park the cursor over the canvas so no ribbon button shows a hover state.
  [GraphCraftWin]::SetCursorPos(620, 700) | Out-Null
  $lp = [IntPtr](((700 - 39) -shl 16) -bor 616)
  [GraphCraftWin]::PostMessage($proc.MainWindowHandle, 0x0200, [IntPtr]::Zero, $lp) | Out-Null
  Start-Sleep -Milliseconds 300
}
if ($Click.Count -eq 2) {
  [GraphCraftWin]::SetCursorPos($Click[0] + 4, $Click[1] + 4) | Out-Null
  Start-Sleep -Milliseconds 250
  # The first click activates the window; the second is delivered to the app.
  foreach ($i in 1..2) {
    [GraphCraftWin]::SetCursorPos($Click[0] + 4, $Click[1] + 4) | Out-Null
    Start-Sleep -Milliseconds 150
    [GraphCraftWin]::mouse_event(0x0002, 0, 0, 0, [IntPtr]::Zero)
    Start-Sleep -Milliseconds 90
    [GraphCraftWin]::mouse_event(0x0004, 0, 0, 0, [IntPtr]::Zero)
    Start-Sleep -Milliseconds 300
  }
  Start-Sleep -Milliseconds 600
}

$r = New-Object GraphCraftWin+RECT
[GraphCraftWin]::GetWindowRect($proc.MainWindowHandle, [ref]$r) | Out-Null
$w = $r.Right - $r.Left
$h = $r.Bottom - $r.Top

Add-Type -AssemblyName System.Drawing
$bmp = New-Object System.Drawing.Bitmap $w, $h
$g = [System.Drawing.Graphics]::FromImage($bmp)
$hdc = $g.GetHdc()
[GraphCraftWin]::PrintWindow($proc.MainWindowHandle, $hdc, 2) | Out-Null
$g.ReleaseHdc($hdc)
$g.Dispose()
$bmp.Save((Join-Path (Get-Location) $Out), [System.Drawing.Imaging.ImageFormat]::Png)
$bmp.Dispose()
Write-Output "$Out ($w x $h)"
