#Requires -Version 7.0
param([ValidateRange(1,5)][int]$Rounds = 2, [switch]$AsyncNvenc, [string]$Python = 'python')
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
. "$root/experiments/stream/session-lock.ps1"
$lease = Open-SofaSessionLock -Root $root
try {
    $report = "$root/local/sender-$(Get-Date -Format yyyyMMdd-HHmmss-fff).json"
    $flags = @('--rounds', $Rounds, '--output', $report)
    if ($AsyncNvenc) { $flags += '--async-nvenc' }
    & "$PSScriptRoot/rust-media.ps1" -GpuLoad -Release -Run {
        & $Python -X utf8 "$PSScriptRoot/check_sender.py" @flags
        if ($LASTEXITCODE) { throw 'TCP backpressure check failed' }
    }
    Write-Host "Sender results in $report"
} finally {
    $lease.Dispose()
}
