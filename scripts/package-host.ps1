#Requires -Version 7.0
param([switch]$Candidate)
# Build an explicit allowlist. Never recurse over target, local or user data.
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
$repo = Split-Path $PSScriptRoot
$savedFlags = $env:CARGO_ENCODED_RUSTFLAGS
$savedCl = $env:CL
Push-Location $repo
try {
    & python "$PSScriptRoot/version.py"
    if ($LASTEXITCODE) { throw 'Product version mismatch' }
    $toolchain = & rustc -vV
    if (!$IsWindows -or $LASTEXITCODE -or !($toolchain -match '^host: x86_64-pc-windows-msvc$')) {
        throw 'Build the host package on Windows x64 with the MSVC toolchain.'
    }
    $metadata = & cargo metadata --locked --no-deps --format-version 1 | ConvertFrom-Json
    if ($LASTEXITCODE) { throw 'Cargo metadata failed' }
    $version = ($metadata.packages | Where-Object name -eq 'sofalink-host').version
    # Explicit target keeps CRT flags off build scripts and proc macros.
    $target = 'x86_64-pc-windows-msvc'
    # Keep the builder's profile and checkout out of Rust panic locations.
    $privateRoots = @($env:USERPROFILE, $env:CARGO_HOME, $env:RUSTUP_HOME, $repo) |
        Where-Object { $_ -and [IO.Path]::IsPathFullyQualified($_) } | Select-Object -Unique
    $flags = @('-Ctarget-feature=+crt-static')
    foreach ($prefix in $privateRoots) {
        $flags += "--remap-path-prefix=$prefix=/build"
    }
    $env:CARGO_ENCODED_RUSTFLAGS = $flags -join [char]31
    & cargo build --release --locked --target $target -p sofalink-host
    if ($LASTEXITCODE) { throw 'Host build failed' }
    # libopus also records __FILE__ in the native C diagnostics. Map it at
    # compile time, retaining the source filenames and all runtime checks.
    $pathMaps = foreach ($prefix in $privateRoots) { '"/pathmap:' + $prefix + '=/build"' }
    $env:CL = "$savedCl /experimental:deterministic $($pathMaps -join ' ')"
    $cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $env:USERPROFILE '.cargo' }
    $env:CARGO_ENCODED_RUSTFLAGS += [char]31 + "--remap-path-prefix=$cargoHome=/build/cargo"
    & "$PSScriptRoot/rust-media.ps1" -Direct -BuildOnly -WindowsPackage

    $name = "sofaLink-$version-windows-x64"
    $stamp=Get-Date -Format yyyyMMdd-HHmmss-fff
    if ($Candidate) {
        $dir=Join-Path $repo "local/candidates/$stamp/$name"
    } else {
        $name="$name-$stamp"
        $dir=Join-Path $repo "local/dist/$name"
    }
    New-Item -ItemType Directory -Path "$dir/scripts" | Out-Null
    Copy-Item -LiteralPath "$($metadata.target_directory)/$target/release/sofalink-host.exe",
        "$repo/local/package-build/media/$target/release/sofalink-direct.exe",
        "$repo/LICENSE","$repo/THIRD_PARTY_NOTICES.md","$repo/SECURITY.md" -Destination $dir
    & "$PSScriptRoot/build-panel.ps1" -OutputDirectory $dir
    $finder = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio/Installer/vswhere.exe'
    $dump = & $finder -latest -products '*' -find 'VC/Tools/MSVC/*/bin/Hostx64/x64/dumpbin.exe' | Select-Object -First 1
    if (!$dump) { throw 'Install MSVC x64 build tools to check executable dependencies.' }
    foreach ($binary in Get-ChildItem -LiteralPath $dir -Filter '*.exe') {
        $bytes = [IO.File]::ReadAllBytes($binary.FullName)
        $utf8 = [Text.Encoding]::UTF8.GetString($bytes)
        $wide = [Text.Encoding]::Unicode.GetString($bytes)
        foreach ($prefix in $privateRoots) {
            foreach ($value in $prefix, $prefix.Replace('\','/')) {
                if ($utf8.Contains($value, [StringComparison]::OrdinalIgnoreCase) -or
                    $wide.Contains($value, [StringComparison]::OrdinalIgnoreCase)) {
                    throw "Build machine path in $($binary.Name)"
                }
            }
        }
        $imports = & $dump /DEPENDENTS $binary.FullName
        if ($LASTEXITCODE -or $imports -match '^\s*(vcruntime|msvcp\d|python|libgst|libopus|opus).*\.dll') {
            throw "Unexpected runtime dependency or invalid binary in $($binary.Name)"
        }
    }
    # Windows PowerShell 5.1 uses the legacy code page for BOM-less scripts.
    $encoding = [Text.UTF8Encoding]::new($true)
    foreach ($file in 'steam-session.ps1','audio-mute.ps1','audio-route.ps1','windows-audio.cs') {
        [IO.File]::WriteAllText("$dir/scripts/$file",[IO.File]::ReadAllText("$PSScriptRoot/$file"),$encoding)
    }
    [IO.File]::WriteAllText("$dir/QUICKSTART.txt",[IO.File]::ReadAllText("$repo/apps/host/QUICKSTART.txt").Replace('@VERSION@',$version),$encoding)
    & "$env:SystemRoot/System32/WindowsPowerShell/v1.0/powershell.exe" -NoProfile -NonInteractive -ExecutionPolicy Bypass -File "$PSScriptRoot/check-updates.ps1" -Panel "$dir/sofaLink.exe"
    if ($LASTEXITCODE) { throw 'Channel or panel version tests failed' }
    $reported = & "$dir/sofalink-host.exe" --version
    if ($LASTEXITCODE -or $reported -cne "sofaLink $version") { throw 'Host product version mismatch' }
    [IO.Compression.ZipFile]::CreateFromDirectory($dir, "$dir.zip")
    $hash = (Get-FileHash -Algorithm SHA256 -LiteralPath "$dir.zip").Hash.ToLowerInvariant()
    "$hash  $name.zip" | Set-Content -LiteralPath "$dir.zip.sha256" -Encoding ascii
    Write-Host "Packaged $dir.zip"
}
finally {
    [Environment]::SetEnvironmentVariable('CL', $savedCl)
    if ($null -eq $savedFlags) { Remove-Item Env:CARGO_ENCODED_RUSTFLAGS -ErrorAction SilentlyContinue }
    else { $env:CARGO_ENCODED_RUSTFLAGS = $savedFlags }
    Pop-Location
}
