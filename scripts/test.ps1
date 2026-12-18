#Requires -Version 7.0
param(
    [ValidateSet('Fast','Control','Protocol','Emulator','All')][string]$Suite = 'Fast',
    [string]$Python = 'python',
    [ValidateSet('Python','Rust','Direct')][string]$MediaBackend = 'Direct',
    [switch]$Sdk,
    [switch]$ProcessAudio,
    [string]$HostPackage,
    [string]$Ndk
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
$root = Split-Path $PSScriptRoot
$previousFixtures = $env:SOFALINK_TELEMETRY_FIXTURES
$previousHost = $env:SOFALINK_RUST_HOST
$previousBackend = $env:SOFALINK_MEDIA_BACKEND
if ($HostPackage) {
    if ($MediaBackend -ne 'Direct' -or $Suite -eq 'Protocol') { throw 'HostPackage requires Direct and host checks.' }
    $HostPackage = (Resolve-Path -LiteralPath $HostPackage).Path
}
Push-Location $root
try {
    if ($ProcessAudio -and ($MediaBackend -ne 'Direct' -or $Suite -notin 'All','Emulator')) {
        throw 'ProcessAudio requires the Windows Direct emulator or All suite.'
    }
    # The isolated focus fixture intentionally uses its own fake Python child.
    $env:SOFALINK_RUST_HOST = $null
    $env:SOFALINK_MEDIA_BACKEND = $MediaBackend
    if ($Suite -in 'Fast','All') {
        & "$PSScriptRoot/check.ps1"
        & $Python "$PSScriptRoot/version.py"
        if ($LASTEXITCODE) { throw 'Product version mismatch' }
        & $Python "$PSScriptRoot/test_version.py"
        if ($LASTEXITCODE) { throw 'Version bump or rollback failed' }
    }
    if ($Suite -in 'Fast','Protocol','All') {
        & "$root/experiments/stream/check-client.ps1"
        $env:SOFALINK_TELEMETRY_FIXTURES = Join-Path $root 'experiments/stream/client/protocol/build/fixtures'
        & $Python -m unittest discover -s experiments/stream -p 'test_*.py' -v
        if ($LASTEXITCODE) { throw 'Protocol checks failed' }
        & $Python -X utf8 "$PSScriptRoot/test_latency.py"
        if ($LASTEXITCODE) { throw 'Latency analysis checks failed' }
        & $Python -m unittest discover -s scripts -p test_stream_compare.py
        if ($LASTEXITCODE) { throw 'Streaming comparison checks failed' }
        if ($Suite -ne 'Protocol' -or $MediaBackend -ne 'Python') {
            & cargo test --locked --manifest-path apps/media-host/Cargo.toml --no-default-features --lib
            if ($LASTEXITCODE) { throw 'Rust media protocol checks failed' }
        }
    }
    if ($Suite -ne 'Protocol') {
        $metadata = & cargo metadata --locked --no-deps --format-version 1
        if ($LASTEXITCODE) { throw 'Cargo metadata failed' }
        $bin = Join-Path ($metadata | ConvertFrom-Json).target_directory 'debug'
        & cargo build --locked -p sofalink-host -p sofalink-tui -p sofalink-desktop
        if ($LASTEXITCODE) { throw 'Host or TUI build failed' }
        & $Python -X utf8 scripts/check_tv.py "$bin/sofalink-host.exe"
        if ($LASTEXITCODE) { throw 'Host control checks failed' }
        if ($HostPackage) {
            & $Python -X utf8 scripts/check_host_package.py $HostPackage
            if ($LASTEXITCODE) { throw 'Packaged host checks failed' }
            if ($Suite -notin 'Emulator','All') {
                & $Python -X utf8 scripts/check_panel.py $HostPackage
                if ($LASTEXITCODE) { throw 'Windows panel checks failed' }
            }
        }
        if ($Suite -in 'Emulator','All') {
            if ($MediaBackend -ne 'Python') {
                & "$PSScriptRoot/rust-media.ps1" -Sdk:$Sdk -Direct:($MediaBackend -eq 'Direct') -Run {
                    . "$root/experiments/stream/session-lock.ps1"
                    $reservation = Open-SofaSessionLock -Root $root
                    try {
                        & $Python -X utf8 "$root/scripts/check_media_host.py"
                        if ($LASTEXITCODE) { throw 'Rust loopback media check failed' }
                        if ($ProcessAudio) {
                            & $Python -X utf8 "$root/scripts/check_process_audio.py"
                            if ($LASTEXITCODE) { throw 'WASAPI process loopback check failed' }
                        }
                    } finally { $reservation.Dispose() }
                    & "$root/scripts/check-avd.ps1" -Bin $bin -HostPackage $HostPackage -MediaBackend $MediaBackend -Python $Python -Ndk $Ndk
                }
            } else {
                & "$PSScriptRoot/check-avd.ps1" -Bin $bin -HostPackage $HostPackage -MediaBackend $MediaBackend -Python $Python -Ndk $Ndk
            }
        }
    }
    Write-Host "PASS sofaLink $Suite"
}
finally {
    $env:SOFALINK_RUST_HOST = $previousHost
    $env:SOFALINK_MEDIA_BACKEND = $previousBackend
    $env:SOFALINK_TELEMETRY_FIXTURES = $previousFixtures
    Pop-Location
}
