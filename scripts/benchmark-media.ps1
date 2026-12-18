#Requires -Version 7.0
param(
    [ValidateRange(3,600)][int]$Seconds = 15,
    [ValidateRange(1,30)][int]$Rounds = 3,
    [string]$Python = 'python',
    [string]$MediaPython = $env:LIVINGROOM_PYTHON,
    [string]$Clip,
    [switch]$CompareAsync,
    [switch]$ComparePasses,
    [switch]$Sdk
)
$ErrorActionPreference='Stop'
Set-StrictMode -Version Latest
$root = Split-Path $PSScriptRoot
. "$root/experiments/stream/session-lock.ps1"
if (!$MediaPython -and (Test-Path "$root/local/emulator-runtime.json")) {
    $MediaPython = (Get-Content "$root/local/emulator-runtime.json" -Raw | ConvertFrom-Json -AsHashtable)['python']
}
if (!$MediaPython) { $MediaPython = $Python }
$out = (New-Item -ItemType Directory -Path "$root/local/media-benchmark/$(Get-Date -Format yyyyMMdd-HHmmss-fff)").FullName
$bench = "$root/scripts/benchmark_media.py"
$benchmarkCases = 'python','rust','direct'
# The pass-count experiment changes only Direct, so keep the A/B runs adjacent.
if ($ComparePasses) { $benchmarkCases = 'direct','direct-preset' }
if ($CompareAsync) {
    $benchmarkCases += 'direct-async'
    if ($ComparePasses) { $benchmarkCases += 'direct-preset-async' }
}
$clipArgs = @()
$raw = Join-Path $out 'input.nv12'
$lease = Open-SofaSessionLock -Root $root
try {
    if ($Clip) {
        $source = Get-Item -LiteralPath $Clip
        if ($source.PSIsContainer) { throw 'Clip must be a local video file.' }
        $frameCount = ($Seconds + 4) * 60
        $bytes = [long]$frameCount * 3110400
        if ((Get-Item $out).PSDrive.Free -lt ($bytes + 1GB)) { throw 'Insufficient temporary space for NV12 frames.' }
        # Normalize once before timing. Every host reads the same sequential frames.
        & ffmpeg.exe -nostdin -v error -xerror -n -stream_loop -1 -i $source.FullName -map 0:v:0 -an -vf 'fps=60,scale=1920:1080' -frames:v $frameCount -pix_fmt nv12 -f rawvideo $raw
        if ($LASTEXITCODE -or (Get-Item $raw).Length -ne $bytes) { throw 'Failed to prepare the 1080p60 clip' }
        $clipArgs = @('--clip',$raw)
        @{ frames=$frameCount; sha256=(Get-FileHash $raw).Hash; source=$source.Name; format='1920x1080 NV12 60fps' } |
            ConvertTo-Json | Set-Content -Encoding utf8 "$out/input.json"
    }
    # Rotate order and launch each child in its own runtime environment.
    for ($round = 0; $round -lt $Rounds; $round++) {
        for ($slot = 0; $slot -lt $benchmarkCases.Count; $slot++) {
            $benchmarkCase = $benchmarkCases[($round + $slot) % $benchmarkCases.Count]
            $measure = {
                & $Python $bench $benchmarkCase --seconds $Seconds --out $out --python $MediaPython @clipArgs
                if ($LASTEXITCODE) { throw "Benchmark failed for $benchmarkCase. See $out" }
            }
            if ($benchmarkCase -eq 'python') { & $measure }
            else {
                & "$root/scripts/rust-media.ps1" -Release -Direct:($benchmarkCase -like 'direct*') -Sdk:($Sdk -and $benchmarkCase -eq 'rust') -Run $measure
            }
        }
    }
    & $Python $bench summary --out $out --rounds $Rounds --cases @benchmarkCases
    if ($LASTEXITCODE) { throw 'Incomplete benchmark' }
    Write-Host "Results in $out/results.jsonl and $out/medians.json"
} finally {
    $lease.Dispose()
    if ($Clip -and (Test-Path -LiteralPath $raw)) { Remove-Item -LiteralPath $raw -Force }
}
