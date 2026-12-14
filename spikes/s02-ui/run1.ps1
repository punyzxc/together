param([string]$Exe,[string]$Name)
$ev=Join-Path $PSScriptRoot "evidence"
$p=Start-Process $Exe -PassThru -RedirectStandardError "$ev\$Name-log.txt"
Start-Sleep 3
& (Join-Path $PSScriptRoot "shot.ps1") -ProcId $p.Id -Out "$ev\$Name-full.png"
Stop-Process -Id $p.Id
Get-Content "$ev\$Name-log.txt"
