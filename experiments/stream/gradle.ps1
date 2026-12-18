param([string]$Jdk, [string[]]$Tasks)
$ErrorActionPreference = 'Stop'
$root = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '../..'))
$oldJava = $env:JAVA_HOME
$oldSdk = $env:ANDROID_HOME
try {
    if (!$Jdk -and (Test-Path "$root/local/tools/jdk")) {
        $Jdk = Get-ChildItem "$root/local/tools/jdk" -Directory |
            Select-Object -First 1 -ExpandProperty FullName
    }
    if ($Jdk) { $env:JAVA_HOME = (Resolve-Path -LiteralPath $Jdk).Path }
    if (!$env:ANDROID_HOME) {
        $env:ANDROID_HOME = if ($env:ANDROID_SDK_ROOT) { $env:ANDROID_SDK_ROOT }
                            else { Join-Path $env:LOCALAPPDATA 'Android/Sdk' }
    }
    & "$PSScriptRoot/client/gradlew.bat" -p "$PSScriptRoot/client" --console=plain @Tasks
    if ($LASTEXITCODE) { throw "Gradle failed: $Tasks" }
}
finally {
    $env:JAVA_HOME = $oldJava
    $env:ANDROID_HOME = $oldSdk
}
