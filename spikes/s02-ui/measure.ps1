# measure.ps1 - same method for both toolkits (ASCII only on purpose).
# Usage: powershell -NoProfile -File measure.ps1 -Name slint -Exe <path\to.exe> -EvidenceDir <dir> [-StartRuns 5]
# Steps: (1) N cold-ish starts: wall-clock from launch to first-frame log line and to visible main window
#        (2) run: 10 s idle -> WS/PB; 30 s idle CPU (cursor parked off window); 30 s minimized CPU;
#            5 s drag interaction (SendInput-style mouse events, canvas at fixed offset 252,296); 10 s idle -> WS/PB
param([string]$Name, [string]$Exe, [string]$EvidenceDir, [int]$StartRuns = 5, [int]$IdleSec = 30)
$ErrorActionPreference = 'Stop'
Add-Type @"
using System; using System.Runtime.InteropServices;
public class N {
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll")] public static extern bool IsIconic(IntPtr h);
  [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int c);
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
  [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
  [DllImport("user32.dll")] public static extern void keybd_event(byte vk, byte sc, uint fl, UIntPtr ex);
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] public static extern void mouse_event(uint f, int dx, int dy, uint d, UIntPtr e);
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L,T,R,B; }
  [DllImport("user32.dll")] public static extern IntPtr WindowFromPoint(POINT p);
  [DllImport("user32.dll")] public static extern IntPtr GetAncestor(IntPtr h, uint f);
  [StructLayout(LayoutKind.Sequential)] public struct POINT { public int X,Y; }
  public static IntPtr At(int x, int y) { POINT p; p.X = x; p.Y = y; return GetAncestor(WindowFromPoint(p), 2); }
  public static int[] Box(IntPtr h) { RECT r; GetWindowRect(h, out r); return new int[]{r.L,r.T,r.R,r.B}; }
}
"@
[N]::SetProcessDPIAware() | Out-Null
function Focus($hw) { for ($k = 0; $k -lt 10; $k++) { [N]::keybd_event(0x12, 0, 0, [UIntPtr]::Zero); [N]::keybd_event(0x12, 0, 2, [UIntPtr]::Zero); [N]::SetForegroundWindow($hw) | Out-Null; Start-Sleep -Milliseconds 150; if ([N]::GetForegroundWindow() -eq $hw) { return $true } }; return $false }
$cores = [Environment]::ProcessorCount
function NowMs { [int64]([DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds()) }
function Rect([IntPtr]$hw) { $b = [N]::Box($hw); return [pscustomobject]@{ L=$b[0]; T=$b[1]; R=$b[2]; B=$b[3] } }
function Park { [N]::SetCursorPos(1915, 1075) | Out-Null }   # bottom-right corner, outside the 1100x720 window
function Launch($log) {
  $t = NowMs
  $p = Start-Process -FilePath $Exe -PassThru -RedirectStandardError $log
  return @{ P = $p; T = $t }
}
function WaitWindow($p, $t0) {
  while ($true) {
    $p.Refresh()
    if ($p.MainWindowHandle -ne [IntPtr]::Zero -and [N]::IsWindowVisible($p.MainWindowHandle)) { $b = [N]::Box($p.MainWindowHandle); if (($b[2] - $b[0]) -gt 1000) { return (NowMs) - $t0 } }
    if ((NowMs) - $t0 -gt 15000) { throw "window did not appear" }
    Start-Sleep -Milliseconds 5
  }
}
function FirstFrameMs($log, $t0) {
  # first-frame log line carries unix_ms; first line containing 'first' (Slint: first RedrawRequested, egui: first update())
  for ($i = 0; $i -lt 100; $i++) {
    if (Test-Path $log) {
      $m = Select-String -Path $log -Pattern 'unix_ms=(\d+) first' | Select-Object -First 1
      if ($m) { return ([int64]$m.Matches[0].Groups[1].Value) - $t0 }
    }
    Start-Sleep -Milliseconds 50
  }
  return $null
}
function Mem($p) { $p.Refresh(); @{ WS_MB = [math]::Round($p.WorkingSet64 / 1MB, 1); PB_MB = [math]::Round($p.PrivateMemorySize64 / 1MB, 1) } }
function CpuPct($p, $sec) {
  $p.Refresh(); $a = $p.TotalProcessorTime.TotalMilliseconds
  Start-Sleep -Seconds $sec
  $p.Refresh(); $b = $p.TotalProcessorTime.TotalMilliseconds
  @{ CpuMs = [math]::Round($b - $a, 1); PctOfOneCore = [math]::Round(($b - $a) / ($sec * 1000) * 100, 3) }
}
$res = [ordered]@{ Name = $Name; Exe = $Exe; ExeBytes = (Get-Item $Exe).Length; Cores = $cores }

# (1) start-time runs
$ff = @(); $win = @()
for ($i = 0; $i -lt $StartRuns; $i++) {
  Park
  $log = Join-Path $EvidenceDir "$Name-start-$i.log"
  $l = Launch $log
  $win += WaitWindow $l.P $l.T
  $ff += FirstFrameMs $log $l.T
  Start-Sleep -Milliseconds 500
  Stop-Process -Id $l.P.Id -Force
  Start-Sleep -Milliseconds 800
}
$res.FirstFrameMsRuns = $ff; $res.WindowVisibleMsRuns = $win
$res.FirstFrameMsMedian = ($ff | Sort-Object)[[int]($ff.Count / 2)]
$res.WindowVisibleMsMedian = ($win | Sort-Object)[[int]($win.Count / 2)]

# (2) main run
Park
$log = Join-Path $EvidenceDir "$Name-run.log"
$l = Launch $log; $p = $l.P
WaitWindow $p $l.T | Out-Null
$h = $p.MainWindowHandle
Start-Sleep -Seconds 10
$res.Mem_Idle10s = Mem $p
$res.Cpu_VisibleIdle = CpuPct $p $IdleSec
[N]::ShowWindow($h, 6) | Out-Null   # SW_MINIMIZE
Start-Sleep -Seconds 2
$res.Cpu_MinimizedIdle = CpuPct $p $IdleSec
[N]::ShowWindow($h, 9) | Out-Null   # SW_RESTORE
for ($i = 0; $i -lt 50; $i++) {
  Start-Sleep -Milliseconds 100
  $r = Rect $h
  if (-not [N]::IsIconic($h) -and ($r.R - $r.L) -gt 1000) { break }
  if ($i % 10 -eq 9) { [N]::ShowWindow($h, 9) | Out-Null }
}
# other windows on the machine (other agents' spikes) may cover ours: retry until our window is hit-testable at the canvas point
$hit = $false
for ($k = 0; $k -lt 40 -and -not $hit; $k++) {
  Focus $h | Out-Null
  $r = Rect $h
  $hit = ([N]::At($r.L + 387, $r.T + 431) -eq $h) -and ([N]::At($r.L + 692, $r.T + 516) -eq $h)
  if (-not $hit) { Start-Sleep -Milliseconds 500 }
}
$res.InteractionWindowHit = $hit
Start-Sleep -Milliseconds 300
$r = Rect $h; $res.WindowRect = "$($r.L),$($r.T) $($r.R - $r.L)x$($r.B - $r.T)"
# shot before interaction
& (Join-Path $PSScriptRoot 'shot.ps1') -ProcId $p.Id -Out (Join-Path $EvidenceDir "$Name-before.png") | Out-Null
# interaction: 2.5 s dragging body of rect "A" (canvas 252,296 + rect 60..210 x 50..220), 2.5 s dragging bottom-right handle of rect "B"
$p.Refresh(); $cpu0 = $p.TotalProcessorTime.TotalMilliseconds
$ax = $r.L + 252 + 135; $ay = $r.T + 296 + 135
[N]::SetCursorPos($ax, $ay) | Out-Null; Start-Sleep -Milliseconds 100
[N]::mouse_event(0x0002, 0, 0, 0, [UIntPtr]::Zero)   # left down
$sw = [Diagnostics.Stopwatch]::StartNew()
while ($sw.ElapsedMilliseconds -lt 2500) {
  $t = $sw.ElapsedMilliseconds / 1000.0
  [N]::SetCursorPos([int]($ax + 50 * [math]::Sin($t * 4)), [int]($ay + 40 * [math]::Sin($t * 3))) | Out-Null
  Start-Sleep -Milliseconds 8
}
[N]::SetCursorPos($ax, $ay) | Out-Null; Start-Sleep -Milliseconds 100
[N]::mouse_event(0x0004, 0, 0, 0, [UIntPtr]::Zero)   # left up
$hx = $r.L + 252 + 440; $hy = $r.T + 296 + 220        # B bottom-right handle
[N]::SetCursorPos($hx, $hy) | Out-Null; Start-Sleep -Milliseconds 100
[N]::mouse_event(0x0002, 0, 0, 0, [UIntPtr]::Zero)
$sw.Restart()
while ($sw.ElapsedMilliseconds -lt 2500) {
  $t = $sw.ElapsedMilliseconds / 1000.0
  [N]::SetCursorPos([int]($hx - 20 + 20 * [math]::Cos($t * 4)), [int]($hy - 15 + 15 * [math]::Cos($t * 3))) | Out-Null
  Start-Sleep -Milliseconds 8
}
[N]::mouse_event(0x0004, 0, 0, 0, [UIntPtr]::Zero)
$p.Refresh(); $res.Cpu_InteractionMsTotal = [math]::Round($p.TotalProcessorTime.TotalMilliseconds - $cpu0, 1)
Park
& (Join-Path $PSScriptRoot 'shot.ps1') -ProcId $p.Id -Out (Join-Path $EvidenceDir "$Name-after.png") | Out-Null
Start-Sleep -Seconds 10
$res.Mem_AfterInteraction10s = Mem $p
$res.Cpu_IdleAfterInteraction = CpuPct $p 10
$p.Refresh(); $res.Threads = $p.Threads.Count; $res.Handles = $p.HandleCount
Stop-Process -Id $p.Id -Force
$res.RectLogLines = @(Select-String -Path $log -Pattern 'rect' | ForEach-Object { $_.Line })
$res | ConvertTo-Json -Depth 5 | Set-Content -Encoding UTF8 (Join-Path $EvidenceDir "measure-$Name.json")
$res | ConvertTo-Json -Depth 5
