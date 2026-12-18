param([Parameter(Mandatory)][string]$Device,[string]$Python='python.exe',[ValidateRange(30,86400)][int]$Seconds=600,[switch]$NoOverlay,[switch]$Managed,[string]$StopFile,[int]$OwnerPid=0,[string]$OwnerCreated,[ValidateRange(160,4096)][int]$Width=1920,[ValidateRange(160,4096)][int]$Height=1080,[ValidateRange(1000,100000)][int]$BitrateKbps=20000,[ValidatePattern('^[A-Za-z0-9_.-]+$')][string]$GameProcess='LostJudgment',[uint32]$GameAppId=0,[string]$Adb)
$ErrorActionPreference='Stop'
if(($Width % 2) -or ($Height % 2)){throw 'Video dimensions must be even'}
$root=[IO.Path]::GetFullPath((Join-Path $PSScriptRoot '../..'))
$dir=Join-Path $root 'local/game-space'
function Health($state){
    if($Managed -and $StopFile){
        $healthFile=$StopFile+'.health.json';$temporary=$healthFile+'.tmp'
        @{state=$state;updated_ms=[DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds()} | ConvertTo-Json | Set-Content -LiteralPath $temporary -Encoding UTF8
        Move-Item -LiteralPath $temporary -Destination $healthFile -Force
    }
}
function Cancelled {
    if($StopFile -and (Test-Path -LiteralPath $StopFile)){return $true}
    if($OwnerPid){$owner=Get-Process -Id $OwnerPid -ErrorAction SilentlyContinue;if(!$owner -or ($OwnerCreated -and $owner.StartTime.ToUniversalTime().Ticks -ne ([DateTime]$OwnerCreated).ToUniversalTime().Ticks)){return $true}}
    $false
}
$supervisor = Join-Path $root 'target/debug/sofalink-focus-media.exe'
if (!(Test-Path -LiteralPath $supervisor)) { throw 'Build first: cargo build -p sofalink-desktop' }
[void][IO.Directory]::CreateDirectory($dir)
. "$root/experiments/stream/session-lock.ps1"
$reservation = $null
$runnerLock = $null
try {
if ($Managed) {
    if (!$OwnerPid -or !$OwnerCreated -or !$StopFile) { throw 'Managed session needs a live desktop owner' }
} else {
    $reservation = Open-SofaSessionLock -Root $root
}
$runnerLock = Open-SofaSessionLock -Root $root -Runner
if(Cancelled){throw 'Session owner has exited or requested stop'}
$mediaLease = Join-Path $dir 'focus-media.json'
if (Test-Path -LiteralPath $mediaLease) { throw 'Recover the previous media session first' }
if (!$Adb) { $Adb=Join-Path $root 'local/tools/platform-tools/adb.exe' }
$serial=if($Device.Contains(':')){$Device}else{"${Device}:5555"}
$deviceIp=$serial.Split(':')[0]
& $adb connect $serial
if($LASTEXITCODE -ne 0){throw 'Fire TV ADB connection failed'}
& $adb -s $serial get-state
if($LASTEXITCODE -ne 0){throw 'Fire TV is unavailable; turn on the device before streaming'}
$route=[Net.Sockets.UdpClient]::new();try{$route.Connect($deviceIp,5004);$hostIp=$route.Client.LocalEndPoint.Address.ToString()}finally{$route.Dispose()}
$displayDeadline=[DateTime]::UtcNow.AddSeconds(5)
do {
    $displays=& "$PSScriptRoot/display-probe.ps1" | ConvertFrom-Json
    $virtual=@($displays.displays | Where-Object {!$_.primary -and $_.width -eq $Width -and $_.height -eq $Height})
    if($virtual.Count -eq 1){break}
    Start-Sleep -Milliseconds 200
}while([DateTime]::UtcNow -lt $displayDeadline)
if($virtual.Count -ne 1){throw "Expected one active non-primary ${Width}x${Height} virtual display; create the requested display first"}
$processes=@(Get-Process -Name $GameProcess -ErrorAction SilentlyContinue)
if(!$processes.Count){
    if(!$GameAppId -and $GameProcess -eq 'LostJudgment'){$GameAppId=2058190}
    if(!$GameAppId){throw 'Start the selected game first or provide its Steam app ID'}
    $steamExe=(Get-ItemProperty 'HKCU:\Software\Valve\Steam').SteamExe
    Start-Process -FilePath $steamExe -ArgumentList "steam://rungameid/$GameAppId" -WindowStyle Normal
}
$deadline=[DateTime]::UtcNow.AddSeconds(45)
do{if(Cancelled){throw 'Game startup cancelled'};$windows=@(Get-Process -Name $GameProcess -ErrorAction SilentlyContinue | Where-Object {$_.MainWindowHandle -ne 0});if($windows.Count -eq 1){break};if($windows.Count -gt 1){throw 'Selected game exposes multiple windows; target identity is ambiguous'};Start-Sleep -Milliseconds 200}while([DateTime]::UtcNow -lt $deadline)
if($windows.Count -ne 1){throw 'Game window startup was not confirmed'}
$game=$windows[0]
$desktopExe=Join-Path $root 'target/debug/sofalink-desktop.exe'
if(!$NoOverlay -and !(Test-Path -LiteralPath $desktopExe)){throw 'Build the desktop executable first'}
$session="focus-$([Guid]::NewGuid().ToString('N'))"
$hostLog=Join-Path $dir "$session.jsonl"
$hostProcess=$null;$hostErrors=$null;$stream=$null;$desktopProcess=$null;$moved=$false;$clientStarted=$false
try{
    if(Cancelled){throw 'Session startup cancelled'}
    & "$PSScriptRoot/game-window.ps1" -Action Move -ProcessName $GameProcess -MonitorHandle $virtual[0].handle | Set-Content -LiteralPath (Join-Path $dir "$session-placement.json") -Encoding UTF8
    $moved=$true
    $startInfo = [Diagnostics.ProcessStartInfo]::new($supervisor)
    $startInfo.UseShellExecute = $false
    $startInfo.CreateNoWindow = $true
    $startInfo.WorkingDirectory = $root
    $startInfo.RedirectStandardInput = $true
    $startInfo.RedirectStandardOutput = $true
    $startInfo.RedirectStandardError = $true
    $startInfo.StandardInputEncoding = [Text.UTF8Encoding]::new($false)
    $stream = [Diagnostics.Process]::Start($startInfo)
    $hostErrors = $stream.StandardError.ReadToEndAsync()
    $request = @{
        python=$Python; device=$deviceIp; session=$session; monitor=[uint64]$virtual[0].handle
        game_pid=$game.Id; width=$Width; height=$Height; bitrate=$BitrateKbps; seconds=$Seconds
    }
    $stream.StandardInput.WriteLine(($request | ConvertTo-Json -Compress))
    $stream.StandardInput.Flush()
    $deadline = [DateTime]::UtcNow.AddSeconds(25)
    $line = $stream.StandardOutput.ReadLineAsync()
    while (!$line.Wait(100)) {
        if (Cancelled) { throw 'Media startup cancelled' }
        if ([DateTime]::UtcNow -gt $deadline) { throw 'Media supervisor startup timed out' }
    }
    if ($line.Result -notmatch '^ready ([1-9][0-9]*)$') { throw "Media startup failed; see $session.stderr" }
    $hostPid = [int]$Matches[1]
    $hostProcess = Get-Process -Id $hostPid
    $evidence = @{
        session=$session; serial=$serial; host_pid=$hostPid; host_created=$hostProcess.StartTime.ToUniversalTime().ToString('o')
        supervisor_pid=$stream.Id; supervisor_created=$stream.StartTime.ToUniversalTime().ToString('o')
        client_pid=$null
    }
    if (Cancelled) { throw 'TV startup cancelled' }
    $evidence | ConvertTo-Json | Set-Content -LiteralPath $mediaLease -Encoding utf8
    $line = $stream.StandardOutput.ReadLineAsync()
    & $adb -s $serial shell am force-stop dev.livingroom.streamlab
    if ($LASTEXITCODE) { throw 'Cannot prepare the TV player' }
    $tvTransport = if ($env:SOFALINK_VIDEO_TRANSPORT -ceq 'udp') { 'udp-fec' } else { 'tcp' }
    $allowOpus = if ($env:SOFALINK_AUDIO_CODEC -cin @('opus5','opus10')) { 'true' } else { 'false' }
    $clientStarted = $true
    & $adb -s $serial shell am start -W -n dev.livingroom.streamlab/.MainActivity --es host $hostIp --es transport $tvTransport --ez allowOpus $allowOpus --ei port 5004 --es sessionId $session --es audioBackend auto --ez diagnostics true --ez syncVideo true --es presentationMode vsync --ei videoQueueFrames 4 --ei videoWidth $Width --ei videoHeight $Height --ei videoFps 60 --ez requireLowLatencyAudio true
    if($LASTEXITCODE -ne 0){throw 'TV client start failed'}
    $clientPid = & $adb -s $serial shell pidof dev.livingroom.streamlab
    if ($LASTEXITCODE -or "$clientPid" -notmatch '^\d+$') { throw 'TV client PID was not confirmed' }
    $evidence.client_pid = [int]$clientPid
    $evidence | ConvertTo-Json | Set-Content -LiteralPath $mediaLease -Encoding utf8
    if(!$NoOverlay){$desktopProcess=Start-Process -FilePath $desktopExe -WindowStyle Hidden -ArgumentList @('--root',('"'+$root+'"'),'--game-pid',"$($game.Id)",'--monitor-handle',"$($virtual[0].handle)",'--run-seconds',"$Seconds") -PassThru}
    $selfProcess=Get-Process -Id $PID
    @{session=$session;host_pid=$hostPid;desktop_pid=if($desktopProcess){$desktopProcess.Id}else{0};runner_pid=$PID;runner_created=$selfProcess.StartTime.ToUniversalTime().ToString('o');stop_file=$StopFile;game_pid=$game.Id;monitor_handle=$virtual[0].handle;host_log=$hostLog} | ConvertTo-Json | Set-Content -LiteralPath (Join-Path $dir 'focus-runtime.json') -Encoding UTF8
    $deadline=[DateTime]::UtcNow.AddSeconds($Seconds)
    $progress = [DateTime]::UtcNow
    while ((!$desktopProcess -or !$desktopProcess.HasExited) -and [DateTime]::UtcNow -lt $deadline -and !$game.HasExited -and !(Cancelled)) {
        if ($stream.HasExited) { throw 'Media supervisor exited' }
        if ($line.Wait(200)) {
            if ($line.Result -ne 'playing') { throw 'Media progress channel closed' }
            $progress = [DateTime]::UtcNow
            Health 'running'
            $line = $stream.StandardOutput.ReadLineAsync()
        }
        if (([DateTime]::UtcNow - $progress).TotalSeconds -gt 5) { throw 'TV audio/video progress stalled' }
    }
} finally {
    try { Health 'stopping' } catch { Write-Warning $_ }
    $hostStopped = !$stream
    if ($stream) {
        try {
            if (!$stream.HasExited) { $stream.StandardInput.Close() }
            $hostStopped = $stream.WaitForExit(6000) -and (!$hostProcess -or $hostProcess.HasExited)
            if ($hostErrors -and $stream.HasExited) {
                $hostErrors.GetAwaiter().GetResult() | Set-Content -LiteralPath (Join-Path $dir "$session.supervisor.stderr") -Encoding utf8
            }
        } catch { Write-Warning $_ }
    }
    if ($desktopProcess -and !$desktopProcess.HasExited) {
        [void]$desktopProcess.CloseMainWindow()
        if (!$desktopProcess.WaitForExit(3000)) { $desktopProcess.Kill() }
    }
    if ($clientStarted) {
        & $adb -s $serial shell am force-stop dev.livingroom.streamlab
        if ($LASTEXITCODE) { throw 'TV stop failed; media lease retained' }
        & $adb -s $serial shell 'if pidof dev.livingroom.streamlab; then exit 1; fi'
        if ($LASTEXITCODE) { throw 'TV stop unconfirmed; media lease retained' }
    }
    if (!$hostStopped) { throw 'Media host stop unconfirmed; media lease retained' }
    if (Test-Path -LiteralPath $mediaLease) { Remove-Item -LiteralPath $mediaLease }
    if ($clientStarted) { & $adb -s $serial shell am start -n dev.livingroom.streamlab/.LauncherActivity }
    if (!$Managed -and $moved -and !$game.HasExited) {
        & "$PSScriptRoot/game-window.ps1" -Action Restore -ProcessName $GameProcess | Out-Null
    }
}
} finally {
    if ($runnerLock) { $runnerLock.Dispose() }
    if ($reservation) { $reservation.Dispose() }
}
