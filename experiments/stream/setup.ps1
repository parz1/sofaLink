param([switch]$GStreamer)
$ErrorActionPreference='Stop'
$root=[IO.Path]::GetFullPath((Join-Path $PSScriptRoot '../..'))
$tools=Join-Path $root 'local/tools'
New-Item -ItemType Directory -Force $tools | Out-Null
if ($GStreamer) {
    # Official GStreamer Python distribution; only these packages are needed by the experiment.
    & python -m pip install --target "$tools/gst-python" gstreamer-libs==1.28.7 gstreamer-plugins==1.28.7 gstreamer-plugins-restricted==1.28.7 gstreamer-cli==1.28.7 gstreamer-python==1.28.7
    if($LASTEXITCODE -ne 0){throw 'GStreamer installation failed'}
}
if (!(Test-Path "$tools/jdk")) {
    Invoke-WebRequest 'https://aka.ms/download-jdk/microsoft-jdk-17.0.20.1-windows-x64.zip' -OutFile "$tools/jdk.zip"
    Expand-Archive -LiteralPath "$tools/jdk.zip" -DestinationPath "$tools/jdk"
}
if(!(Test-Path "$tools/platform-tools/adb.exe")) {
    Invoke-WebRequest 'https://dl.google.com/android/repository/platform-tools-latest-windows.zip' -OutFile "$tools/platform-tools.zip"
    Expand-Archive -LiteralPath "$tools/platform-tools.zip" -DestinationPath $tools -Force
}
Write-Host 'Tools prepared under local/tools. No system PATH changes.'
Write-Host 'Install Android SDK packages for Gradle as described in experiments/stream/client/README.md.'
