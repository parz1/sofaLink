#Requires -Version 7.0
param(
    [ValidateRange(3,600)][int]$Seconds = 10,
    [ValidateRange(1,30)][int]$Rounds = 2,
    [ValidateRange(0,100)][int[]]$Duties = @(0,30,60,90,100),
    [string]$Python = 'python'
)
$ErrorActionPreference='Stop'
Set-StrictMode -Version Latest
if (!$Duties.Count -or ($Duties | Sort-Object -Unique | Measure-Object).Count -ne $Duties.Count) {
    throw 'Provide distinct GPU duty levels.'
}
$root = Split-Path $PSScriptRoot
. "$root/experiments/stream/session-lock.ps1"
$out = (New-Item -ItemType Directory -Path "$root/local/gpu-benchmark/$(Get-Date -Format yyyyMMdd-HHmmss-fff)").FullName
$lease = Open-SofaSessionLock -Root $root
try {
    & "$PSScriptRoot/rust-media.ps1" -GpuLoad -Run {
        & $Python "$root/scripts/benchmark_gpu.py" --out $out --seconds $Seconds --rounds $Rounds --duties @Duties
        if ($LASTEXITCODE) { throw "GPU comparison failed. Inspect $out" }
    }
    Write-Host "Results in $out/report.html and $out/summary.json"
} finally {
    $lease.Dispose()
}
