# Run an entry point in one scoped media environment. No fallback within a session.
param([string]$Backend, [Parameter(Mandatory)][scriptblock]$Run)
$ErrorActionPreference = 'Stop'
if (!$Backend) {
    # Preserve an outer rust-media.ps1 -Run block (including a custom SDK).
    if ($env:SOFALINK_RUST_HOST) { & $Run; return }
    $Backend = if ($env:SOFALINK_MEDIA_BACKEND) { $env:SOFALINK_MEDIA_BACKEND } else { 'Direct' }
}
switch ($Backend) {
    'Direct' { & "$PSScriptRoot/rust-media.ps1" -Direct -Run $Run }
    'Rust'   { & "$PSScriptRoot/rust-media.ps1" -Run $Run }
    'Python' {
        $savedBackend = $env:SOFALINK_MEDIA_BACKEND
        $savedHost = $env:SOFALINK_RUST_HOST
        try {
            $env:SOFALINK_RUST_HOST = $null
            $env:SOFALINK_MEDIA_BACKEND = 'Python'
            & $Run
        } finally {
            $env:SOFALINK_MEDIA_BACKEND = $savedBackend
            $env:SOFALINK_RUST_HOST = $savedHost
        }
    }
    default { throw "Unknown media backend $Backend" }
}
