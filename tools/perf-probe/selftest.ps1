<#
  Self-test for probe.ps1: probes this PowerShell process for 3 s and checks
  the CSV columns and the summary. Also checks exit code 2 for a missing
  process. Exits 0 on success, 1 on failure. Writes only to a temp folder.
#>
$ErrorActionPreference = 'Stop'
$probe = Join-Path $PSScriptRoot 'probe.ps1'
$dir = Join-Path ([System.IO.Path]::GetTempPath()) ('perf-probe-selftest-' + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $dir | Out-Null
$failed = @()
try {
    $csv = Join-Path $dir 'self.csv'
    # Keep this process busy so CPU is non-zero while the child samples it.
    $job = Start-Job { $end = (Get-Date).AddSeconds(5); while ((Get-Date) -lt $end) { [Math]::Sqrt(12345) | Out-Null } }
    & powershell.exe -NoProfile -ExecutionPolicy Bypass -File $probe -Id $PID -Seconds 3 -Out $csv | Out-Null
    $code = $LASTEXITCODE
    Stop-Job $job -ErrorAction SilentlyContinue; Remove-Job $job -Force -ErrorAction SilentlyContinue
    if ($code -ne 0) { $failed += "probe exit code $code, expected 0" }
    if (-not (Test-Path $csv)) { $failed += 'csv not written' } else {
        $rows = @(Import-Csv $csv)
        $expected = 'second','cpu_percent','working_set_mb','private_mb','gpu_3d_percent','vram_dedicated_mb'
        $actual = @($rows[0].PSObject.Properties.Name)
        if (($actual -join ',') -ne ($expected -join ',')) { $failed += "columns: $($actual -join ',')" }
        if ($rows.Count -ne 3) { $failed += "rows: $($rows.Count), expected 3" }
        if (@($rows | Where-Object { [double]$_.working_set_mb -le 0 }).Count -gt 0) { $failed += 'working set must be > 0' }
    }
    $summary = Join-Path $dir 'self.summary.txt'
    if (-not (Test-Path $summary)) { $failed += 'summary not written' }
    elseif (-not ((Get-Content $summary) -match '^cpu_percent,')) { $failed += 'summary lacks cpu_percent' }

    & powershell.exe -NoProfile -ExecutionPolicy Bypass -File $probe -Process ('no-such-process-' + [guid]::NewGuid().ToString('N')) -Seconds 1 -Out (Join-Path $dir 'none.csv') | Out-Null
    if ($LASTEXITCODE -ne 2) { $failed += "missing process exit code $LASTEXITCODE, expected 2" }
} finally {
    Remove-Item -Recurse -Force $dir -ErrorAction SilentlyContinue
}
if ($failed.Count -gt 0) { $failed | ForEach-Object { Write-Host "FAIL: $_" }; exit 1 }
Write-Host 'perf-probe selftest: PASS'
exit 0
