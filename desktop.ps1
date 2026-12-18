param([ValidatePattern('^[A-Za-z0-9_.-]+$')][string]$GameProcess='LostJudgment',[uint32]$GameAppId=0,[ValidateRange(0,86400)][int]$Seconds=0,[long]$MonitorHandle=0,[switch]$FocusOnly,[string]$Device,[string]$Python,[string]$Shell,[ValidateRange(5,600)][int]$VerifySpaceSeconds,[ValidateRange(160,4096)][int]$Width=1920,[ValidateRange(160,4096)][int]$Height=1080,[ValidateRange(1000,100000)][int]$BitrateKbps=20000, [ValidateSet('Direct','Rust','Python')][string]$MediaBackend)
$ErrorActionPreference='Stop'
if ($Python -and !$MediaBackend) { $MediaBackend = 'Python' }
if ($Python -and $MediaBackend -ne 'Python') { throw '-Python requires the Python media backend' }
if($VerifySpaceSeconds -and $FocusOnly){throw '-VerifySpaceSeconds requires the managed desktop entry'}
if(($Width % 2) -or ($Height % 2)){throw 'Video dimensions must be even'}
$game=@(Get-Process -Name $GameProcess -ErrorAction SilentlyContinue | Where-Object {$_.MainWindowHandle -ne 0})
if($FocusOnly -and $game.Count -ne 1){throw 'Start the game first; expected exactly one game window'}
$desktopExe=Join-Path $PSScriptRoot 'target/debug/sofalink-desktop.exe'
if(!(Test-Path -LiteralPath $desktopExe)){throw 'Build first: cargo build -p sofalink-desktop'}
$desktopArgs=@('--root',$PSScriptRoot)
$desktopArgs+=@('--game-process',$GameProcess,'--game-app-id',"$GameAppId")
if($game.Count -eq 1){$desktopArgs+=@('--game-pid',"$($game[0].Id)")}
if(!$FocusOnly){
    if(!$Device -and (Test-Path -LiteralPath (Join-Path $PSScriptRoot 'config.local.json'))){$Device=(Get-Content (Join-Path $PSScriptRoot 'config.local.json') -Raw | ConvertFrom-Json).device}
    if(!$Device){throw 'Provide -Device with the paired Fire TV IP'}
    if (!$Python -and ($MediaBackend -eq 'Python' -or (!$MediaBackend -and $env:SOFALINK_MEDIA_BACKEND -eq 'Python'))) {
        $runtime = Join-Path $PSScriptRoot 'local/emulator-runtime.json'
        $Python = $env:LIVINGROOM_PYTHON
        if (!$Python -and (Test-Path $runtime)) {
            $Python = (Get-Content $runtime -Raw | ConvertFrom-Json -AsHashtable)['python']
        }
    }
    if ($Python) { $desktopArgs += @('--python',$Python) }
    if(!$Shell -and $PSVersionTable.PSVersion.Major -ge 7){$Shell=(Get-Process -Id $PID).Path}
    if(!$Shell){throw 'Run in PowerShell 7 or provide -Shell'}
    $desktopArgs+=@('--manage-space','--device',$Device,'--shell',$Shell,'--width',"$Width",'--height',"$Height",'--bitrate-kbps',"$BitrateKbps")
}
if($Seconds){$desktopArgs+=@('--run-seconds',"$Seconds")}
if($VerifySpaceSeconds){$desktopArgs+=@('--verify-space-seconds',"$VerifySpaceSeconds")}
if($MonitorHandle -gt 0){$desktopArgs+=@('--monitor-handle',"$MonitorHandle")}
$launchDesktop = {
    & $desktopExe @desktopArgs
    if($LASTEXITCODE -ne 0){throw 'Desktop focus overlay failed'}
}
if ($FocusOnly) { & $launchDesktop }
else { & "$PSScriptRoot/scripts/with-media.ps1" -Backend $MediaBackend -Run $launchDesktop }
