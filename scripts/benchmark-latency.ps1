#Requires -Version 7.0
param(
    [string]$Python = 'python',
    [string]$Ndk,
    [ValidateRange(1,5)][int]$Rounds = 1,
    [ValidateSet('4k','4k60','4k60-hevc','4k60-hevc24','4k60-hevc-refresh','4k60-hevc-wide','1440p','720p')][string]$Profile = '4k',
    [switch]$CompareHeaders, [switch]$ComparePackets,
    [ValidateRange(0,120)][int]$SettleSeconds = 0,
    [ValidateSet('poll','async','deadline','adaptive')][string[]]$DecoderMode = 'poll',
    [ValidateSet('sync','live','reserve','prime','pace','slot','game','tuned','coupled','interactive','coordinated')][string]$Playout = 'sync',
    [ValidateSet('compact','track','phase','balanced','push','deep','live','reserve','prime','pace','slot','game','tuned','coupled','interactive','coordinated')][string[]]$ComparePlayout,
    [switch]$CompareVideoSync,
    [switch]$CompareAudio,
    [switch]$CompareCodecs,
    [switch]$ProbePresentation,
    [switch]$Display1080p,
    [switch]$Sustained, [switch]$ProbeRefresh, [switch]$TraceCpu, [switch]$IsolateStore, [switch]$CompareLog, [switch]$CompareSender, [switch]$ComparePhase,
    [ValidateSet('fixed','audio')][string]$PhasePolicy = 'fixed',
    [ValidateRange(1,1000)][int]$MaxCompositorMs,
    [string]$Baseline
)
$ErrorActionPreference='Stop'
Set-StrictMode -Version Latest
$DecoderMode = @($DecoderMode.ToLowerInvariant() | Select-Object -Unique)
if ($DecoderMode.Count -gt 1 -and ($CompareCodecs -or $CompareHeaders -or $ComparePackets)) {
    throw 'Compare decoder modes on one video profile at a time.'
}
if (($DecoderMode.Count -gt 1 -or $DecoderMode[0] -ne 'poll') -and $Baseline) {
    throw 'The reference baselines use polling.'
}
if ($PSBoundParameters.ContainsKey('PhasePolicy') -and ($ComparePhase -or
    ($Playout -ne 'coordinated' -and $ComparePlayout -notcontains 'coordinated'))) {
    throw 'PhasePolicy selects one coordinated schedule. ComparePhase always runs both.'
}
if ($ComparePhase -and ($CompareLog -or $CompareSender -or $Playout -ne 'coordinated' -or $ComparePlayout -or
    $DecoderMode.Count -ne 1 -or $ComparePackets -or $ProbeRefresh -or $SettleSeconds -or $Baseline)) {
    throw 'ComparePhase requires one coordinated playback profile and one decoder.'
}
if ($CompareSender -and ($CompareLog -or $Playout -ne 'coordinated' -or $ComparePlayout -or
    $DecoderMode.Count -ne 1 -or $ComparePackets -or $ProbeRefresh -or $SettleSeconds -or $Baseline)) {
    throw 'CompareSender requires one coordinated playback profile and one decoder.'
}
if ($CompareLog -and ($Playout -ne 'coordinated' -or $ComparePlayout -or $DecoderMode.Count -ne 1 -or
    $ComparePackets -or $ProbeRefresh -or $SettleSeconds -or $Baseline)) {
    throw 'CompareLog requires one coordinated playback profile and one decoder.'
}
if ($IsolateStore -and (!$TraceCpu -or $ProbePresentation -or $Baseline -or $Profile -notlike '4k60*' -or $CompareHeaders -or $ComparePackets -or $CompareCodecs)) {
    throw 'IsolateStore requires a standalone 4K60 diagnostic with TraceCpu and no baseline.'
}
if ($ProbeRefresh -and ($Sustained -or $Profile -notin '4k60-hevc-refresh','4k60-hevc-wide' -or
    $CompareHeaders -or $CompareCodecs -or $Baseline -or $Playout -ne 'coordinated')) {
    throw 'ProbeRefresh is a short, coordinated HEVC refresh or wide diagnostic.'
}
if ($ComparePackets) {
    if ($CompareCodecs -or $CompareHeaders -or $Baseline -or $SettleSeconds) {
        throw 'ComparePackets runs the two HEVC profiles without other format comparisons or baselines.'
    }
    $Profile = '4k60-hevc-refresh'
}
if (($Playout -eq 'coordinated' -or $ComparePlayout -contains 'coordinated') -and
    ($Profile -notin '4k60-hevc-refresh','4k60-hevc-wide' -or $CompareCodecs -or $CompareHeaders)) {
    throw 'Coordinated capture requires a 4K60 HEVC refresh or wide profile.'
}
if ($ComparePlayout -contains $Playout) { throw 'Playout cannot be compared to itself.' }
if ($SettleSeconds -and ($Profile -notlike '4k60*' -or $Baseline -or $CompareCodecs -or $CompareHeaders)) {
    throw 'SettleSeconds is a standalone 4K60 diagnostic without baseline comparison.'
}
if ($Playout -ne 'sync' -and ($Profile -notin '4k60','4k60-hevc-refresh','4k60-hevc-wide' -or $Baseline -or
        $CompareHeaders -or $CompareCodecs -or $CompareAudio -or $CompareVideoSync -or $ProbePresentation)) {
    throw 'Standalone AudioTrack playback requires 4k60, HEVC refresh or wide without other video or baseline flags.'
}
if ($CompareHeaders) {
    if ($CompareCodecs -or $Baseline) { throw 'CompareHeaders requires a standalone HEVC comparison' }
    $Profile = '4k60-hevc'
}
if ($CompareCodecs) {
    if ($Baseline) { throw 'Use separate references for AVC and HEVC' }
    $Profile = '4k60'
}
$root = Split-Path $PSScriptRoot
if ($Display1080p -and ($Profile -notlike '4k60*' -or $Baseline)) {
    throw 'Display1080p is a diagnostic for 4K60 without a performance baseline.'
}
. "$root/experiments/stream/session-lock.ps1"
$out = (New-Item -ItemType Directory -Path "$root/local/latency/$(Get-Date -Format yyyyMMdd-HHmmss-fff)").FullName
Write-Host "Latency results in $out"
if (!$PSBoundParameters.ContainsKey('Baseline') -and $DecoderMode.Count -eq 1 -and $DecoderMode[0] -eq 'poll') {
    $Baseline = switch ($Profile) {
        '4k' { "$PSScriptRoot/fixtures/latency-4k-avd36.json" }
        '720p' { "$PSScriptRoot/fixtures/latency-avd36.json" }
    }
}
$compare = @()
if ($Baseline) { $compare = @('--baseline',(Get-Item -LiteralPath $Baseline).FullName) }
if ($MaxCompositorMs) { $compare += @('--max-compositor-ms', $MaxCompositorMs) }
$lease = Open-SofaSessionLock -Root $root
try {
    & "$PSScriptRoot/rust-media.ps1" -GpuLoad -Run {
        if ($CompareHeaders -or $Profile -in '4k60-hevc-refresh','4k60-hevc-wide') {
            & $Python -X utf8 "$PSScriptRoot/check_hevc_headers.py"
            if ($LASTEXITCODE) { throw 'HEVC refresh and reconnect checks failed' }
        }
        $options = @{
            DecoderMode=$DecoderMode; LatencyOutput=$out; LatencyProfile=$Profile; LatencyRounds=$Rounds; Playout=$Playout; SettleSeconds=$SettleSeconds
            CompareVideoSync=$CompareVideoSync; CompareAudio=$CompareAudio; CompareCodecs=$CompareCodecs
            ProbePresentation=$ProbePresentation; Display1080p=$Display1080p; CompareHeaders=$CompareHeaders; ComparePackets=$ComparePackets
            Sustained=$Sustained; ProbeRefresh=$ProbeRefresh; TraceCpu=$TraceCpu; IsolateStore=$IsolateStore; CompareLog=$CompareLog; CompareSender=$CompareSender; ComparePhase=$ComparePhase; PhasePolicy=$PhasePolicy; Python=$Python; Ndk=$Ndk
        }
        if ($ComparePlayout) { $options.ComparePlayout = @($ComparePlayout | Select-Object -Unique) }
        & "$PSScriptRoot/check-avd.ps1" @options
    }
} finally {
    $lease.Dispose()
}
$folders = if ($CompareCodecs) { "$out/4k60","$out/4k60-hevc" } else { $out }
if ($CompareHeaders) { $folders = "$out/4k60-hevc","$out/4k60-hevc-refresh" }
if ($ComparePackets) { $folders = "$out/4k60-hevc-refresh","$out/4k60-hevc-wide" }
if ($DecoderMode.Count -gt 1) { $folders = @($DecoderMode | ForEach-Object { "$out/$_" }) }
if ($CompareLog) { $folders = "$out/inline","$out/background" }
if ($CompareSender) { $folders = @(0..3 | ForEach-Object { "$out/send-$_" }) }
if ($ComparePhase) { $folders = "$out/audio","$out/fixed" }
$failed = $false
foreach ($folder in $folders) {
    & $Python -X utf8 "$PSScriptRoot/analyze_latency.py" $folder @compare
    if ($LASTEXITCODE) { $failed = $true }
}
if ($failed) { throw "Latency acceptance failed. See $out" }
