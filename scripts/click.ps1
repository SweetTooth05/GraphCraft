# Click inside the GraphCraft window.
# Coordinates are screenshot pixels; the native title bar height is subtracted
# automatically, then the point is mapped to the screen and the real cursor is
# moved there (GPUI reads the OS cursor position for clicks).
param(
  [int]$X,
  [int]$Y,
  [int]$TitleHeight = 39,
  [switch]$Double
)

Add-Type @"
using System;
using System.Runtime.InteropServices;
public class GraphCraftClick {
  [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] public static extern bool ClientToScreen(IntPtr h, ref POINT p);
  public struct POINT { public int X; public int Y; }
}
"@

$proc = Get-Process graphcraft -ErrorAction SilentlyContinue | Select-Object -First 1
if (-not $proc) { throw "GraphCraft is not running" }
$h = $proc.MainWindowHandle
$cx = $X
$cy = [Math]::Max(1, $Y - $TitleHeight)

function Send-Click {
  $p = New-Object GraphCraftClick+POINT
  $p.X = $cx
  $p.Y = $cy
  [GraphCraftClick]::ClientToScreen($h, [ref]$p) | Out-Null
  [GraphCraftClick]::SetCursorPos($p.X, $p.Y) | Out-Null
  Start-Sleep -Milliseconds 120
  $lp = [IntPtr](($cy -shl 16) -bor $cx)
  [GraphCraftClick]::PostMessage($h, 0x0200, [IntPtr]::Zero, $lp) | Out-Null
  Start-Sleep -Milliseconds 80
  [GraphCraftClick]::PostMessage($h, 0x0201, [IntPtr]1, $lp) | Out-Null
  Start-Sleep -Milliseconds 80
  [GraphCraftClick]::PostMessage($h, 0x0202, [IntPtr]::Zero, $lp) | Out-Null
  Start-Sleep -Milliseconds 250
}

Send-Click
if ($Double) { Send-Click }
Write-Output "clicked $X,$Y (client $cx,$cy)"
