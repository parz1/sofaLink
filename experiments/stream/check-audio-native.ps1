param([string]$Serial='emulator-5580',[string]$Sdk=(Join-Path $env:LOCALAPPDATA 'Android/Sdk'),[string]$Ndk)
$ErrorActionPreference='Stop'
$root=[IO.Path]::GetFullPath((Join-Path $PSScriptRoot '../..'))
if (!$Ndk) {
    $Ndk = "$root/local/tools/ndk/android-ndk-r27c"
    if (!(Test-Path $Ndk)) { $Ndk = "$Sdk/ndk/27.2.12479018" }
}
$adb=Join-Path $Sdk 'platform-tools/adb.exe'
$name=& $adb -s $Serial emu avd name
if($LASTEXITCODE -ne 0 -or $name -notcontains 'Livingroom_TV_API_36'){throw 'Native tests require the dedicated Livingroom TV emulator'}
$out=Join-Path $root 'local/native-audio-checks'
New-Item -ItemType Directory -Force $out | Out-Null
foreach ($test in 'audio_ring_test','audio_drift_test') {
    $target = "/data/local/tmp/livingroom-$test"
    & "$ndk/toolchains/llvm/prebuilt/windows-x86_64/bin/clang.exe" --target=x86_64-linux-android30 -O2 -Wall -Wextra "$PSScriptRoot/client/native/$test.c" -o "$out/$test"
    if ($LASTEXITCODE) { throw "Native audio test compilation failed: $test" }
    & $adb -s $Serial push "$out/$test" $target
    if ($LASTEXITCODE) { throw "Native test upload failed: $test" }
    & $adb -s $Serial shell chmod 700 $target
    if ($LASTEXITCODE) { throw "Native test permissions failed: $test" }
    & $adb -s $Serial shell $target
    if ($LASTEXITCODE) { throw "Native audio checks failed: $test" }
}
