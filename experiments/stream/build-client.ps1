param([string]$Jdk, [string]$Ndk)
$ErrorActionPreference = 'Stop'
$tasks = @(':app:assembleDebug')
if ($Ndk) { $tasks += "-Psofalink.ndk=$((Resolve-Path -LiteralPath $Ndk).Path)" }
& "$PSScriptRoot/gradle.ps1" -Jdk $Jdk -Tasks $tasks

# Preserve the install path used by the AVD and Fire TV scripts.
$out = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '../../local/stream-build'))
New-Item -ItemType Directory -Force -Path $out | Out-Null
Copy-Item -LiteralPath "$PSScriptRoot/client/app/build/outputs/apk/debug/app-debug.apk" -Destination "$out/streamlab.apk"
Write-Output "APK: $out/streamlab.apk"
