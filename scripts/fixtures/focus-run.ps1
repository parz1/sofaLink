# Run only against the throwaway adapter directory prepared by check_tv.py.
param([string]$Python)
$ErrorActionPreference='Stop'
# This isolated media fixture is a Python script, even for Direct test runs.
$env:SOFALINK_MEDIA_BACKEND = 'Python'
$env:SOFALINK_RUST_HOST = $null
$env:SOFALINK_VIDEO_TRANSPORT = $null
$env:SOFALINK_AUDIO_CODEC = $null
$root = $PWD.Path
. "$root/experiments/stream/session-lock.ps1"
$stop = Join-Path $root 'stop.request'
function Get-Process {
    param([string]$Name, [int]$Id)
    if ($Name -eq 'FixtureGame') {
        return [pscustomobject]@{Id=123; MainWindowHandle=42; HasExited=$false}
    }
    if ($Id) { return Microsoft.PowerShell.Management\Get-Process -Id $Id }
    throw 'Unexpected process lookup'
}
$owner = Get-Process -Id $PID
$lease = Open-SofaSessionLock -Root $root
try {
    & "$root/experiments/game-space/run-focus.ps1" -Python $Python -Device '127.0.0.1' -Seconds 30 `
        -Adb "$root/fixture-adb.ps1" -GameProcess FixtureGame -NoOverlay -Managed -StopFile $stop `
        -OwnerPid $PID -OwnerCreated $owner.StartTime.ToUniversalTime().ToString('o')
} finally {
    $lease.Dispose()
}
if (Test-Path "$root/local/game-space/focus-media.json") { throw 'Unreleased media' }
if ((Get-Content "$stop.health.json" -Raw | ConvertFrom-Json).state -ne 'stopping') { throw 'No stop confirmation' }
(Open-SofaSessionLock -Root $root).Dispose()
