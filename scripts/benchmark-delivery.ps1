#Requires -Version 7.0
param([string[]]$Cases = @('tcp-pcm','udp-pcm','raw-pcm','loss-pcm','jitter-pcm','burst-pcm','tcp-opus5','tcp-opus10','loss-opus5','tcp-fallback','udp-opus5'),
      [ValidateSet('4k60','4k60-hevc-refresh')][string]$Profile='4k60',
      [ValidateSet('sync','interactive')][string]$Playout='sync',
      [string]$Python='python',[string]$Ndk)
$ErrorActionPreference='Stop'
Set-StrictMode -Version Latest
$root=Split-Path $PSScriptRoot
. "$root/experiments/stream/session-lock.ps1"
$lease=Open-SofaSessionLock -Root $root
try {
    $folder=(New-Item -ItemType Directory -Path "$root/local/delivery/$(Get-Date -Format yyyyMMdd-HHmmss-fff)").FullName
    Write-Host "Results in $folder"
    & "$PSScriptRoot/rust-media.ps1" -GpuLoad -Run {
        & "$PSScriptRoot/check-avd.ps1" -DeliveryCases $Cases -Playout $Playout -LatencyOutput $folder -LatencyProfile $Profile -Python $Python -Ndk $Ndk
    }
    & $Python -X utf8 "$PSScriptRoot/analyze_delivery.py" $folder
    if ($LASTEXITCODE) { throw "Delivery checks failed in $folder" }
} finally {
    $lease.Dispose()
}
