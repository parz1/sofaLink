# Must match sofalink_media::SessionLease. The handle owns the reservation, never the file name.
function Open-SofaSessionLock([string]$Root, [switch]$Runner) {
    $localDir = Join-Path $Root 'local'
    [void][IO.Directory]::CreateDirectory($localDir)
    $name = if ($Runner) { 'focus-runner.lock' } else { 'emulator-session.lock' }
    $handle = $null
    try {
        $handle = [IO.File]::Open((Join-Path $localDir $name), 'OpenOrCreate', 'ReadWrite', 'None')
        if (!$Runner) {
            (Open-SofaSessionLock -Root $Root -Runner).Dispose()
            if (Test-Path -LiteralPath (Join-Path $localDir 'game-space/focus-media.json')) {
                throw '请先在桌面浮窗恢复上次游戏空间'
            }
        }
        return $handle
    } catch {
        if ($handle) { $handle.Dispose() }
        throw "无法取得串流控制权，请确认其他会话已结束。$($_.Exception.Message)"
    }
}
