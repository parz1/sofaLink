#Requires -Version 7.0
param([ValidateRange(1,5)][int]$Rounds = 2, [switch]$SunshineFirst, [string]$Python = 'python', [string]$Ndk)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
$root = Split-Path $PSScriptRoot
. "$root/experiments/stream/session-lock.ps1"
$lease = Open-SofaSessionLock -Root $root
try {
    $cache = (New-Item -ItemType Directory -Force -Path "$root/local/sun-ab").FullName
    function Get-VerifiedRelease($name, $url, $sha) {
        $path = Join-Path $cache $name
        if (!(Test-Path -LiteralPath $path)) { Invoke-WebRequest -Uri $url -OutFile $path }
        if ((Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash -ne $sha) {
            throw "Unexpected SHA-256 for $path"
        }
    }
    Get-VerifiedRelease sun.zip 'https://github.com/SunshineStream/Sunshine/releases/download/v2026.914.233613/Sunshine-Windows-AMD64-lite.zip' '233008e46f4c0e501a586cbfd6c4fd4a4c0d414a0b5fc7f13c070eb92ec3824b'
    Get-VerifiedRelease moon.apk 'https://github.com/moonlight-stream/moonlight-android/releases/download/v12.2/app-nonRoot-release.apk' 'a871f6190365386ef3ac5722a016d4da015ee1555631ec257f6e5dc3f4a45fe0'
    $venv = "$cache/venv/Scripts/python.exe"
    if (!(Test-Path $venv)) {
        & $Python -m venv "$cache/venv"
        if ($LASTEXITCODE) { throw 'Cannot prepare comparison environment' }
    }
    & $venv -m pip install --only-binary=:all: --disable-pip-version-check grpcio-tools==1.86.0 grpcio==1.86.0
    if ($LASTEXITCODE) { throw 'gRPC installation failed' }
    $proto = "$env:LOCALAPPDATA/Android/Sdk/emulator/lib"
    & $venv -m grpc_tools.protoc "-I$proto" "--python_out=$cache" "--grpc_python_out=$cache" emulator_controller.proto
    if ($LASTEXITCODE) { throw 'Emulator API generation failed' }
    $out = (New-Item -ItemType Directory -Path "$root/local/comparison/$(Get-Date -Format yyyyMMdd-HHmmss-fff)").FullName
    Write-Host "Results in $out"
    Write-Warning 'Uses a fullscreen desktop stimulus and local desktop capture. Sunshine can update NVIDIA application settings.'
    & "$PSScriptRoot/rust-media.ps1" -GpuLoad -Run {
        & "$PSScriptRoot/check-avd.ps1" -CompareSunshine -SunshineFirst:$SunshineFirst -LatencyProfile 4k60 -LatencyOutput $out -LatencyRounds $Rounds -Python $venv -Ndk $Ndk
    }
} finally {
    $lease.Dispose()
}
