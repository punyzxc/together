# Samples '\GPU Engine(*)\Utilization Percentage' and prints avg/max of the per-sample sum per pid and engine type.
param([int[]]$Pids, [int]$Seconds = 60, [int]$Interval = 2)
$dwm = (Get-Process dwm -ErrorAction SilentlyContinue | Select-Object -First 1).Id
$all = @($Pids) + @($dwm)
$n = [int]($Seconds / $Interval)
$samples = Get-Counter -Counter '\GPU Engine(*)\Utilization Percentage' -SampleInterval $Interval -MaxSamples $n
$acc = @{}
foreach ($s in $samples) {
  $cur = @{}
  foreach ($c in $s.CounterSamples) {
    if ($c.InstanceName -match '^pid_(\d+)_.*engtype_(.+)$') {
      $p = [int]$Matches[1]; $t = $Matches[2]
      if ($all -contains $p) { $k = "$p|$t"; $cur[$k] = [double]$cur[$k] + $c.CookedValue }
    }
  }
  foreach ($k in $cur.Keys) { if (-not $acc.ContainsKey($k)) { $acc[$k] = New-Object System.Collections.ArrayList }; [void]$acc[$k].Add($cur[$k]) }
}
foreach ($k in ($acc.Keys | Sort-Object)) {
  $p, $t = $k -split '\|'
  $m = $acc[$k] | Measure-Object -Average -Maximum
  $who = if ([int]$p -eq $dwm) { 'dwm.exe' } else { "pid$p" }
  "GPU $who engtype=$t avg=$([math]::Round($m.Average,2)) max=$([math]::Round($m.Maximum,2)) samples=$($m.Count)"
}
"GPU done pids=$($all -join ',')"
