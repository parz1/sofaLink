#Requires -Version 7.0
param([string[]]$DeliveryCases, [string]$Bin, [string]$HostPackage, [string]$LatencyOutput,
      [ValidateSet('4k','4k60','4k60-hevc','4k60-hevc24','4k60-hevc-refresh','4k60-hevc-wide','1440p','720p')][string]$LatencyProfile = '4k',
      [switch]$CompareHeaders, [switch]$ComparePackets,
      [ValidateRange(0,120)][int]$SettleSeconds = 0,
      [ValidateSet('poll','async','deadline','adaptive')][string[]]$DecoderMode = 'poll',
      [ValidateSet('sync','live','reserve','prime','pace','slot','game','tuned','coupled','interactive','coordinated')][string]$Playout = 'sync',
      [ValidateSet('compact','track','phase','balanced','push','deep','live','reserve','prime','pace','slot','game','tuned','coupled','interactive','coordinated')][string[]]$ComparePlayout,
      [ValidateRange(1,5)][int]$LatencyRounds = 1,
      [switch]$CompareVideoSync, [switch]$CompareAudio, [switch]$CompareCodecs, [switch]$Sustained, [switch]$ProbeRefresh, [switch]$TraceCpu, [switch]$IsolateStore, [switch]$CompareLog, [switch]$CompareSender, [switch]$ComparePhase,
      [ValidateSet('fixed','audio')][string]$PhasePolicy = 'fixed',
      [switch]$CompareSunshine, [switch]$SunshineFirst, [switch]$ProbePresentation, [switch]$Display1080p,
      [string]$Python = 'python', [string]$Ndk,
      [ValidateSet('Python','Rust','Direct')][string]$MediaBackend = 'Direct')
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
if (!$LatencyOutput -and !$Bin) { throw 'A control binary directory is required for recovery tests.' }
if ($LatencyOutput -and $MediaBackend -ne 'Direct') { throw 'Desktop latency requires Direct.' }
$root = Split-Path $PSScriptRoot
$sdk = Join-Path $env:LOCALAPPDATA 'Android/Sdk'
$adb = Join-Path $sdk 'platform-tools/adb.exe'
$emulator = Join-Path $sdk 'emulator/emulator.exe'
$avd = 'Livingroom_TV_API_36'
$serial = 'emulator-5580'
$stream = Join-Path $root 'experiments/stream'
$log = Join-Path $root 'local/avd-test'

function Invoke-TestAdb {
    $output = & $adb -s $serial @args
    if ($LASTEXITCODE) { throw "ADB failed: $args" }
    return $output
}
function Confirm-TestAvd {
    # A matching AVD name alone could refer to an interactive session.
    $owners = @(Get-NetTCPConnection -LocalPort 5580 -State Listen |
        Select-Object -ExpandProperty OwningProcess -Unique)
    if ($owners.Count -ne 1) { throw "Unknown owner of $serial" }
    $vm = Get-CimInstance Win32_Process -Filter "ProcessId=$($owners[0])"
    if ($launcher.HasExited -or $vm.ParentProcessId -ne $launcher.Id -or
        $vm.CommandLine -notmatch '\s-read-only(\s|$)' -or
        (Invoke-TestAdb emu avd name) -notcontains $avd) {
        throw "Refusing to operate on an unowned $serial"
    }
}

if (!(Test-Path $adb) -or !(Test-Path $emulator) -or (& $emulator -list-avds) -notcontains $avd) {
    throw "Missing Android SDK or $avd. See docs/android-tv-emulator.md"
}
if ((& $adb devices) -match "^$serial\s" -or $LASTEXITCODE) {
    throw "ADB unavailable or $serial in use. Close the interactive AVD before testing."
}
if (!$Ndk) {
    $Ndk = "$root/local/tools/ndk/android-ndk-r27c"
    if (!(Test-Path $Ndk)) { $Ndk = "$sdk/ndk/27.2.12479018" }
}
if (!$Ndk -or !(Test-Path "$Ndk/toolchains/llvm/prebuilt/windows-x86_64/bin/clang.exe")) {
    throw 'Android NDK missing. Install ndk;27.2.12479018 via SDK Manager or pass -Ndk <directory>.'
}
$mediaPython = $env:LIVINGROOM_PYTHON
$runtime = Join-Path $root 'local/emulator-runtime.json'
if ($MediaBackend -eq 'Python' -and !$mediaPython -and (Test-Path $runtime)) {
    $mediaPython = (Get-Content $runtime -Raw | ConvertFrom-Json -AsHashtable)['python']
}
if (!$mediaPython) { $mediaPython = $Python }
if ($MediaBackend -ne 'Python') {
    $mediaHost = $env:SOFALINK_RUST_HOST
    if (!$mediaHost -and $MediaBackend -eq 'Direct') { $mediaHost = "$root/apps/media-host/target/release/sofalink-direct.exe" }
    if (!$mediaHost) { throw 'Use ./scripts/test.ps1 -Suite Emulator -MediaBackend Rust to prepare GStreamer.' }
    & $mediaHost --device 127.0.0.1 --check-plugins
} else {
    & $mediaPython "$stream/host.py" --device 127.0.0.1 --check-plugins
}
if ($LASTEXITCODE) { throw 'Check the selected media host and NVIDIA driver.' }
& "$stream/build-client.ps1" -Ndk $Ndk
New-Item -ItemType Directory -Force -Path $log | Out-Null
$previousBackend = $env:SOFALINK_MEDIA_BACKEND
$previousPython = $env:LIVINGROOM_PYTHON
$emulatorArgs = @(
    '-avd',$avd,'-port','5580','-gpu','host','-no-window','-no-snapshot','-read-only'
)
if ($CompareSunshine) {
    if (!$LatencyOutput -or $LatencyProfile -ne '4k60' -or $Display1080p) { throw 'Expected a 4K60 comparison' }
    $emulatorArgs += @('-no-audio','-grpc','8594','-grpc-use-token')
}
if ($LatencyOutput) {
    # Set the disposable framebuffer only. Do not change the developer's AVD.
    if ($Display1080p) { $emulatorArgs += @('-skin','1920x1080') }
    elseif ($LatencyProfile -like '4k*') { $emulatorArgs += @('-skin','3840x2160') }
    if ($LatencyProfile -eq '1440p') { $emulatorArgs += @('-skin','2560x1440') }
}
$launcher = Start-Process -FilePath $emulator -ArgumentList $emulatorArgs -WindowStyle Hidden -PassThru -RedirectStandardOutput "$log/emulator.log" -RedirectStandardError "$log/emulator.err"
try {
    $env:SOFALINK_MEDIA_BACKEND = switch ($MediaBackend) {
        'Python' { 'Python' }
        'Rust' { 'Rust' }
        'Direct' { 'Direct' }
    }
    $env:LIVINGROOM_PYTHON = $mediaPython
    $deadline = [DateTime]::UtcNow.AddSeconds(150)
    do {
        if ($launcher.HasExited -or [DateTime]::UtcNow -ge $deadline) {
            throw "Emulator failed to boot. Inspect $log/emulator.log"
        }
        Start-Sleep -Seconds 2
        $booted = & $adb -s $serial shell getprop sys.boot_completed 2>$null
    } until ($LASTEXITCODE -eq 0 -and "$booted".Trim() -eq '1')

    Confirm-TestAvd
    $sessionStart = [DateTime]::UtcNow
    if ($IsolateStore) {
        if (!$LatencyOutput -or !$TraceCpu) { throw 'Store isolation is only for CPU diagnostics' }
        # Package installation can start the Store again after force-stop.
        # Only touch the verified read-only AVD's disposable user overlay.
        Invoke-TestAdb shell pm disable-user --user 0 com.android.vending
        if ((Invoke-TestAdb shell pm list packages -d --user 0 com.android.vending) -notcontains 'package:com.android.vending') {
            throw 'Play Store is not isolated in the disposable AVD'
        }
        Write-Host "Diagnostic only. Play Store disabled in disposable AVD overlay."
    }
    Invoke-TestAdb install -r "$root/local/stream-build/streamlab.apk"
    # Only the read-only instance's temporary overlay is changed.
    if ((Invoke-TestAdb shell pm clear dev.livingroom.streamlab) -notcontains 'Success') {
        throw 'Failed to initialize temporary client preferences'
    }
    if ($DeliveryCases) {
        foreach ($case in $DeliveryCases) {
            Confirm-TestAvd
            if ($case -notmatch '^(tcp|udp|raw|loss|burst|jitter)-(pcm|opus5|opus10|fallback)$') { throw 'Unknown delivery case' }
            $wire, $codec = $case.Split('-')
            $trial = (New-Item -ItemType Directory -Path "$LatencyOutput/$case").FullName
            Write-Host "Measuring $case"
            Set-Content -LiteralPath "$trial/playout.txt" -Value $Playout.ToLowerInvariant()
            & $Python -X utf8 "$PSScriptRoot/run_latency.py" --adb $adb --serial $serial --host $mediaHost --output $trial --mode $Playout.ToLowerInvariant() --profile $LatencyProfile --decoder-mode async --delivery $wire --audio-codec $codec
            if ($LASTEXITCODE) { throw "Capture failed in $trial" }
        }
        return
    }
    if ($CompareSunshine) {
        Confirm-TestAvd
        $owner = (Get-NetTCPConnection -State Listen -LocalPort 5580 | Select-Object -ExpandProperty OwningProcess -Unique)
        $endpoint = @(Get-NetTCPConnection -State Listen -LocalPort 8594)
        if ($endpoint.Count -ne 1 -or $endpoint[0].LocalAddress -ne '127.0.0.1' -or $endpoint[0].OwningProcess -ne $owner) {
            throw 'Expected the disposable emulator on loopback'
        }
        $order = if ($SunshineFirst) { 'sunshine' } else { 'direct' }
        & $Python -X utf8 "$PSScriptRoot/stream_compare.py" --first $order --adb $adb --serial $serial --host $mediaHost --output $LatencyOutput --rounds $LatencyRounds --pid $owner
        if ($LASTEXITCODE) { throw "Comparison failed. See $LatencyOutput" }
        return
    }
    if ($LatencyOutput) {
        if ($SettleSeconds) {
            # Isolate boot contention without trimming frames from any measurement window.
            Write-Host "Waiting $SettleSeconds seconds after APK installation before the first session"
            Set-Content -LiteralPath "$LatencyOutput/settle-seconds.txt" -Value $SettleSeconds
            Start-Sleep -Seconds $SettleSeconds
        }
        $primary = $Playout.ToLowerInvariant()
        $extra = @()
        if ($Sustained) { $extra += '--sustained' }
        if ($ProbeRefresh) { $extra += '--probe-refresh' }
        if ($TraceCpu) { $extra += '--trace-cpu' }
        for ($i=1; $i -le $LatencyRounds; $i++) {
            $modes = @($primary)
            if ($ProbePresentation) { $modes = @('surface','sync','timed','now','decode') }
            if ($ComparePlayout) { $modes += $ComparePlayout.ToLowerInvariant() }
            if ($CompareAudio) { $modes += 'fixed' }
            if ($CompareVideoSync) { $modes += 'immediate' }
            if ($i % 2 -eq 0) { [array]::Reverse($modes) }
            $profiles = @($LatencyProfile)
            if ($CompareCodecs -or $CompareHeaders -or $ComparePackets) {
                $profiles = if ($ComparePackets) { @('4k60-hevc-refresh','4k60-hevc-wide') }
                            elseif ($CompareCodecs) { @('4k60','4k60-hevc') }
                            else { @('4k60-hevc','4k60-hevc-refresh') }
                if ($i % 2 -eq 0) { [array]::Reverse($profiles) }
            }
            foreach ($format in $profiles) {
                $folder = if ($CompareCodecs -or $CompareHeaders -or $ComparePackets) { "$LatencyOutput/$format" } else { $LatencyOutput }
                $decoders = @($DecoderMode.ToLowerInvariant())
                if ($i % 2 -eq 0) { [array]::Reverse($decoders) }
                foreach ($decoder in $decoders) {
                    $dest = if ($decoders.Count -gt 1) { "$folder/$decoder" } else { $folder }
                    $variants = @('background')
                    if ($ComparePhase) { $variants = @('audio','fixed') }
                    if ($CompareLog) { $variants = @('inline','background') }
                    if ($CompareSender) { $variants = @('send-0','send-1','send-2','send-3') }
                    if ($i % 2 -eq 0) { [array]::Reverse($variants) }
                    foreach ($variant in $variants) {
                        $variantArgs = @()
                        if ($ComparePhase -or $CompareLog -or $CompareSender) { $dest = "$folder/$variant" }
                        if ($CompareSender) { $variantArgs = @('--send-window',$variant.Substring(5)) }
                        if ($CompareLog) { $variantArgs = @('--log-mode',$variant) }
                        $policy = if ($ComparePhase) { $variant } else { $PhasePolicy.ToLowerInvariant() }
                        $variantArgs += @('--phase-policy',$policy)
                        foreach ($mode in $modes) {
                            Confirm-TestAvd
                            $trial = (New-Item -ItemType Directory -Path "$dest/$mode-$i").FullName
                            if ($IsolateStore) { Set-Content -LiteralPath "$trial/store-isolated" -Value 'com.android.vending' }
                            if ($Playout -ne 'sync') { Set-Content -LiteralPath "$dest/primary-playout.txt" -Value $primary }
                            if ($Display1080p) { Set-Content -Path "$trial/display-control" -Value '1920x1080' }
                            & $Python -X utf8 "$PSScriptRoot/run_latency.py" --adb $adb --serial $serial --host $mediaHost --output $trial --mode $mode --profile $format --decoder-mode $decoder @variantArgs @extra
                            if ($LASTEXITCODE) { throw "Latency capture failed. See $trial" }
                            if ($IsolateStore -and (Invoke-TestAdb shell pm list packages -d --user 0 com.android.vending) -notcontains 'package:com.android.vending') {
                                throw 'Unexpected Play Store state after latency capture'
                            }
                        }
                    }
                    if ($SettleSeconds -and $decoders.Count -gt 1) {
                        Set-Content -LiteralPath "$dest/settle-seconds.txt" -Value $SettleSeconds
                    }
                }
            }
        }
        return
    }
    if ($MediaBackend -eq 'Direct') {
        Confirm-TestAvd
        & $Python -X utf8 "$PSScriptRoot/check_decoder_recovery.py" --adb $adb --serial $serial --host $mediaHost --output $log
        if ($LASTEXITCODE) { throw 'HEVC decoder recovery failed' }
    }
    & "$stream/check-audio-native.ps1" -Ndk $Ndk
    & $Python -X utf8 "$PSScriptRoot/check_tv.py" "$Bin/sofalink-host.exe" --adb $adb
    if ($LASTEXITCODE) { throw 'TV launcher acceptance failed. See local/host-state-*.jsonl' }
    Confirm-TestAvd
    if ($HostPackage) {
        if ((Invoke-TestAdb shell pm clear dev.livingroom.streamlab) -notcontains 'Success') {
            throw 'Cannot initialize packaged host test'
        }
        & $Python -X utf8 "$PSScriptRoot/check_tv.py" "$Bin/sofalink-host.exe" --adb $adb --package $HostPackage
        if ($LASTEXITCODE) { throw 'Packaged host TV playback or disconnect recovery failed' }
        Confirm-TestAvd
    }
    & "$Bin/sofalink-tui.exe" --emulator-test > "$log/recovery.log"
    if ($LASTEXITCODE) { throw "Media recovery failed. See $log/recovery.log and local/sessions" }
    $backend = $MediaBackend.ToLowerInvariant()
    $verified = 0
    foreach ($file in Get-ChildItem "$root/local/sessions" -Filter '*.jsonl') {
        if ($file.LastWriteTimeUtc -lt $sessionStart) { continue }
        $records = @(Get-Content -LiteralPath $file.FullName | Where-Object { $_.EndsWith('}') } |
            ForEach-Object { ConvertFrom-Json -InputObject $_ -AsHashtable })
        if (!$records.Count -or $records[0].type -ne 'configuration') { continue }
        if (!($records | Where-Object { $_.type -eq 'client' -and $_.metrics.rendered -gt 0 -and $_.metrics.audioPlayedFrames -gt 0 })) { continue }
        $actual = $records[0]['backend'] ?? 'python'
        if ($actual -ne $backend) { throw "Expected $backend, got $actual in $($file.Name)" }
        if ($backend -eq 'direct') {
            $wire = if ($env:SOFALINK_VIDEO_TRANSPORT -eq 'udp') { 'udp' } else { 'tcp' }
            $receiver = if ($wire -eq 'udp') { 'udp-fec' } else { 'tcp' }
            $codec = if ($records[0].audioRate -eq 48000 -and $env:SOFALINK_AUDIO_CODEC) {
                $env:SOFALINK_AUDIO_CODEC
            } else { 'pcm' }
            if ($records[0].transport -ne $wire -or $records[0].audio_codec_requested -ne $codec) {
                throw "Expected Direct $wire and $codec in $($file.Name)"
            }
            if (!($records | Where-Object {
                $_.type -eq 'client' -and $_.metrics.rendered -gt 0 -and
                $_.metrics.audioPlayedFrames -gt 0 -and $_.metrics['decoderMode'] -eq 'async' -and
                $_.metrics['transport'] -eq $receiver -and $_.metrics['audioCodec'] -eq $codec -and
                ($wire -eq 'tcp' -or $_.metrics['fecPackets'] -gt 0)
            })) { throw "Missing async $receiver and $codec playback in $($file.Name)" }
        }
        $verified++
    }
    if ($verified -lt 4) { throw "Missing $backend playback logs for launcher or recovery" }
    Write-Host "Verified playback in $verified $backend media sessions"
    Copy-Item -LiteralPath "$log/recovery.log" -Destination "$log/$backend-recovery.log"
    Get-Content "$log/recovery.log" -Tail 1
}
finally {
    $env:SOFALINK_MEDIA_BACKEND = $previousBackend
    $env:LIVINGROOM_PYTHON = $previousPython
    if (!$launcher.HasExited) {
        try {
            Confirm-TestAvd
            Invoke-TestAdb emu kill
            if (!$launcher.WaitForExit(45000)) { throw 'Emulator shutdown timed out' }
        }
        finally {
            # Even if boot never reached ADB, only reap this process tree.
            if (!$launcher.HasExited) {
                $launcher.Kill($true)
                if (!$launcher.WaitForExit(10000)) { throw 'Test emulator did not exit' }
            }
        }
    }
}
