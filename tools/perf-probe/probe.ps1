<#
.SYNOPSIS
  Samples CPU, RAM, GPU 3D and dedicated VRAM of a process once per second.

.DESCRIPTION
  Dependency-free resource probe for owner-run tests of Together.exe.
  Windows PowerShell 5.1+. Locale-independent: GPU data comes from the
  Win32_PerfRawData_GPUPerformanceCounters_* CIM classes, whose names
  are not translated, and CPU/RAM from System.Diagnostics.Process.
  Output never contains window titles, user names or full paths of other
  processes: processes are identified by pid only.

.EXAMPLE
  .\probe.ps1 -Process Together -Seconds 60 -Out together.csv
.EXAMPLE
  .\probe.ps1 -Id 1234 -Seconds 10 -Out run.csv
#>
[CmdletBinding(DefaultParameterSetName = 'ByName')]
param(
    [Parameter(ParameterSetName = 'ByName')]
    [string]$Process = 'Together',

    [Parameter(ParameterSetName = 'ById', Mandatory = $true)]
    [int[]]$Id,

    [ValidateRange(1, 86400)]
    [int]$Seconds = 60,

    [string]$Out = 'perf-probe.csv'
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version 2.0

function Get-TargetProcesses {
    if ($PSCmdlet.ParameterSetName -eq 'ById') {
        return @(Get-Process -Id $Id -ErrorAction SilentlyContinue)
    }
    $name = [System.IO.Path]::GetFileNameWithoutExtension($Process)
    return @(Get-Process -Name $name -ErrorAction SilentlyContinue)
}

$script:prevGpu = @{}

function Get-GpuSample([int[]]$Pids) {
    # Returns @{ Gpu3d = percent; VramMB = megabytes; Available = bool }.
    # 3D utilization is computed from the raw 100ns running-time counters
    # (delta of UtilizationPercentage over delta of Timestamp_Sys100NS), so it
    # keeps fractions of a percent; the formatted class rounds to whole
    # percents, which would hide a 0.2% workload.
    $result = @{ Gpu3d = 0.0; VramMB = 0.0; Available = $true }
    try {
        $engines = Get-CimInstance -ClassName Win32_PerfRawData_GPUPerformanceCounters_GPUEngine -ErrorAction Stop
        $memory = Get-CimInstance -ClassName Win32_PerfRawData_GPUPerformanceCounters_GPUProcessMemory -ErrorAction Stop
    } catch {
        $result.Available = $false
        return $result
    }
    $seen = @{}
    foreach ($p in $Pids) {
        $prefix = 'pid_' + $p + '_'
        foreach ($e in $engines) {
            if (-not ($e.Name.StartsWith($prefix) -and $e.Name.EndsWith('engtype_3D'))) { continue }
            $busy = [double]$e.UtilizationPercentage
            $stamp = [double]$e.Timestamp_Sys100NS
            $seen[$e.Name] = $true
            if ($script:prevGpu.ContainsKey($e.Name)) {
                $prev = $script:prevGpu[$e.Name]
                $dt = $stamp - $prev[1]
                if ($dt -gt 0) {
                    $result.Gpu3d += [Math]::Max(0.0, 100.0 * ($busy - $prev[0]) / $dt)
                }
            }
            $script:prevGpu[$e.Name] = @($busy, $stamp)
        }
        foreach ($m in $memory) {
            if ($m.Name.StartsWith($prefix)) {
                $result.VramMB += [double]$m.DedicatedUsage / 1MB
            }
        }
    }
    return $result
}

function Get-CpuMs($P) {
    # Protected or elevated processes hide CPU time from a normal user.
    $t = $P.TotalProcessorTime
    if ($null -eq $t) { return $null }
    return $t.TotalMilliseconds
}

function Get-Stats([double[]]$Values) {
    if ($Values.Count -eq 0) { return @{ Avg = 0; P95 = 0; Max = 0 } }
    $sorted = @($Values | Sort-Object)
    $avg = ($Values | Measure-Object -Average).Average
    $idx = [Math]::Ceiling(0.95 * $sorted.Count) - 1
    if ($idx -lt 0) { $idx = 0 }
    return @{ Avg = $avg; P95 = $sorted[$idx]; Max = $sorted[-1] }
}

$procs = @(Get-TargetProcesses)
if ($procs.Count -eq 0) {
    Write-Host 'perf-probe: target process is not running. Start it first, then run the probe again.'
    exit 2
}

$pids = @($procs | ForEach-Object { $_.Id })
$cores = [Environment]::ProcessorCount
Write-Host ('perf-probe: sampling pid(s) {0} for {1} s on {2} logical cores' -f ($pids -join ','), $Seconds, $cores)

$rows = New-Object System.Collections.Generic.List[object]
$gpuAvailable = $true

$prevCpu = @{}
$cpuAvailable = $true
foreach ($p in $procs) {
    $ms = Get-CpuMs $p
    if ($null -eq $ms) { $cpuAvailable = $false; $ms = 0 }
    $prevCpu[$p.Id] = $ms
}
if (-not $cpuAvailable) { Write-Host 'perf-probe: CPU time is not readable for this process (run as the same user, not elevated); CPU will be reported as unavailable.' }
$prevTime = [Diagnostics.Stopwatch]::StartNew()
# Prime the raw GPU counters so the first sample has a previous value.
$null = Get-GpuSample $pids

for ($i = 1; $i -le $Seconds; $i++) {
    Start-Sleep -Milliseconds 1000
    $elapsedMs = $prevTime.Elapsed.TotalMilliseconds
    $prevTime.Restart()

    $cpuMs = 0.0; $wsMB = 0.0; $privMB = 0.0; $alive = 0
    foreach ($procId in $pids) {
        $p = Get-Process -Id $procId -ErrorAction SilentlyContinue
        if ($null -eq $p) { continue }
        $alive++
        $now = Get-CpuMs $p
        if ($null -ne $now) {
            $cpuMs += [Math]::Max(0, $now - $prevCpu[$procId])
            $prevCpu[$procId] = $now
        }
        $wsMB += $p.WorkingSet64 / 1MB
        $privMB += $p.PrivateMemorySize64 / 1MB
    }
    if ($alive -eq 0) {
        Write-Host 'perf-probe: target process exited; stopping early.'
        break
    }
    $gpu = Get-GpuSample $pids
    if (-not $gpu.Available) { $gpuAvailable = $false }

    $rows.Add([pscustomobject]@{
        second       = $i
        cpu_percent  = if ($cpuAvailable) { [Math]::Round(100.0 * $cpuMs / ($elapsedMs * $cores), 2) } else { '' }
        working_set_mb = [Math]::Round($wsMB, 1)
        private_mb   = [Math]::Round($privMB, 1)
        gpu_3d_percent = if ($gpu.Available) { [Math]::Round($gpu.Gpu3d, 2) } else { '' }
        vram_dedicated_mb = if ($gpu.Available) { [Math]::Round($gpu.VramMB, 1) } else { '' }
    })
}

$rows | Export-Csv -Path $Out -NoTypeInformation -Encoding UTF8

$lines = New-Object System.Collections.Generic.List[string]
$lines.Add(('perf-probe summary: {0} samples, pid(s) {1}, {2} logical cores' -f $rows.Count, ($pids -join ','), $cores))
$lines.Add('metric,avg,p95,max')
foreach ($col in 'cpu_percent', 'working_set_mb', 'private_mb', 'gpu_3d_percent', 'vram_dedicated_mb') {
    $gpuCol = ($col -like 'gpu*') -or ($col -like 'vram*')
    if (($gpuCol -and -not $gpuAvailable) -or ($col -eq 'cpu_percent' -and -not $cpuAvailable)) {
        $lines.Add("$col,unavailable,unavailable,unavailable")
        continue
    }
    $vals = [double[]]@($rows | ForEach-Object { [double]$_.$col })
    $s = Get-Stats $vals
    $inv = [Globalization.CultureInfo]::InvariantCulture
    $lines.Add($col + ',' + ([double]$s.Avg).ToString('F2', $inv) + ',' + ([double]$s.P95).ToString('F2', $inv) + ',' + ([double]$s.Max).ToString('F2', $inv))
}
$summaryPath = [System.IO.Path]::ChangeExtension($Out, '.summary.txt')
$lines | Set-Content -Path $summaryPath -Encoding UTF8
$lines | ForEach-Object { Write-Host $_ }
Write-Host ('perf-probe: wrote {0} and {1}' -f [System.IO.Path]::GetFileName($Out), [System.IO.Path]::GetFileName($summaryPath))
exit 0
