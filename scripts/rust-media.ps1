#Requires -Version 7.0
# Scope the native SDK or local wheel DLLs to this build and its child processes.
param(
    [scriptblock]$Run,
    [switch]$BuildOnly,
    [switch]$WindowsPackage,
    [switch]$Probe,
    [switch]$Sdk,
    [switch]$Direct,
    [switch]$GpuLoad,
    [switch]$Release,
    [switch]$Lint
)
$repo = Split-Path $PSScriptRoot
$manifest = if ($Probe) { "$repo/experiments/rust-media-probe/Cargo.toml" } else { "$repo/apps/media-host/Cargo.toml" }
$target = if ($Sdk) { "$repo/local/rust-media-sdk" } else { "$repo/local/rust-media-probe/wheel-target" }
$previous = @{}
function Set-SofaMediaEnvironment([string]$Name, [string]$Value) {
    $previous[$Name] = [Environment]::GetEnvironmentVariable($Name)
    [Environment]::SetEnvironmentVariable($Name, $Value)
}
try {
    if ($GpuLoad) { $Direct = $true }
    if ($Direct -and ($Sdk -or $Probe)) { throw 'Direct does not use GStreamer.' }
    $features = @()
    if ($WindowsPackage) {
        if (!$Direct -or !$BuildOnly) { throw 'WindowsPackage requires Direct and BuildOnly' }
        $features += '--target','x86_64-pc-windows-msvc'
    }
    $buildProfile = 'debug'
    $exe = 'sofalink-media-host.exe'
    if ($Direct) {
        if (!(Get-Command cmake -ErrorAction SilentlyContinue)) {
            $finder = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio/Installer/vswhere.exe'
            $cmake = & $finder -latest -products '*' -find 'Common7/IDE/CommonExtensions/Microsoft/CMake/CMake/bin/cmake.exe' | Select-Object -First 1
            if (!$cmake) { throw 'Install CMake for bundled libopus (Visual Studio C++ CMake tools).' }
            Set-SofaMediaEnvironment 'PATH' "$(Split-Path $cmake);$env:PATH"
        }
        $target = if ($WindowsPackage) { "$repo/local/package-build/media" } else { "$repo/apps/media-host/target" }
        $features += '--no-default-features','--features',$(if ($GpuLoad) { 'gpu-load' } else { 'direct' })
        $exe = 'sofalink-direct.exe'
    }
    if ($Direct -or $Release) {
        $features += '--release'
        $buildProfile = 'release'
    }
    if (!$Sdk -and !$Direct) {
        $tools = (Resolve-Path "$repo/local/tools/gst-python").Path
        if (!(Test-Path "$tools/gstreamer_libs-1.28.7.dist-info")) {
            throw 'This workaround targets the 1.28.7 x64 wheels only. Use -Sdk for official MSVC packages.'
        }
        $vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio/Installer/vswhere.exe'
        $vs = & $vswhere -latest -products '*' -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
        if (!$vs) { throw 'Install the x64 MSVC build tools.' }
        $msvc = Get-ChildItem "$vs/VC/Tools/MSVC/*/bin/Hostx64/x64/lib.exe" |
            Sort-Object FullName -Descending | Select-Object -First 1 -ExpandProperty DirectoryName
        $lib = (New-Item -ItemType Directory -Path "$target/imports" -Force).FullName
        $names = @{
            glib_2_0 = 'glib-2.0'
            gobject_2_0 = 'gobject-2.0'
            gio_2_0 = 'gio-2.0'
            gstreamer_1_0 = 'gstreamer-1.0'
            gstreamer_base_1_0 = 'gstbase-1.0'
            gstreamer_video_1_0 = 'gstvideo-1.0'
            gstreamer_app_1_0 = 'gstapp-1.0'
        }

        foreach ($id in $names.Keys) {
            # The runtime wheels do not ship the import libraries or pkg-config metadata.
            $name = $names[$id]
            $dll = Get-Item "$tools/gstreamer_libs/bin/$name-0.dll"
            $archive = Get-Item "$lib/$name.lib" -ErrorAction SilentlyContinue
            if (!$archive -or $archive.LastWriteTimeUtc -lt $dll.LastWriteTimeUtc) {
                $exports = & "$msvc/dumpbin.exe" /exports $dll.FullName | ForEach-Object {
                    if ($_ -match '^\s+\d+\s+[A-F0-9]+\s+[0-9A-F]{8}\s+([a-zA-Z_][a-zA-Z0-9_]*)$') { $Matches[1] }
                }
                if ($LASTEXITCODE -or !$exports) { throw "Cannot read exports for $name" }
                @("LIBRARY $name-0.dll", "EXPORTS") + $exports | Set-Content -Encoding ascii "$lib/$name.def"
                & "$msvc/lib.exe" /nologo /machine:x64 "/def:$lib/$name.def" "/out:$lib/$name.lib"
                if ($LASTEXITCODE) { throw "Cannot create import library for $name" }
            }
            $key = 'SYSTEM_DEPS_' + $id.ToUpperInvariant()
            Set-SofaMediaEnvironment "$($key)_NO_PKG_CONFIG" '1'
            Set-SofaMediaEnvironment "$($key)_LIB" $name
            Set-SofaMediaEnvironment "$($key)_SEARCH_NATIVE" $lib
        }
        $packages = 'gstreamer_libs','gstreamer_plugins','gstreamer_plugins_libs','gstreamer_plugins_restricted','gstreamer_ext_runtime'
        $gstBin = ($packages | ForEach-Object { "$tools/$_/bin" } | Where-Object { Test-Path $_ }) -join ';'
        $plugins = ($packages | ForEach-Object { "$tools/$_/lib/gstreamer-1.0" } | Where-Object { Test-Path $_ }) -join ';'
        Set-SofaMediaEnvironment 'PATH' "$gstBin;$env:PATH"
        Set-SofaMediaEnvironment 'GST_PLUGIN_SYSTEM_PATH_1_0' $plugins
        Set-SofaMediaEnvironment 'GST_PLUGIN_PATH_1_0' ''
        Set-SofaMediaEnvironment 'GST_PLUGIN_SCANNER_1_0' "$tools/gstreamer_libs/libexec/gstreamer-1.0/gst-plugin-scanner.exe"
        Set-SofaMediaEnvironment 'GST_REGISTRY_1_0' "$target/registry.bin"
    }
    & cargo build --locked --manifest-path $manifest --target-dir $target @features -j 3
    if ($LASTEXITCODE) { throw 'Rust media build failed' }
    if ($Lint) {
        & cargo clippy --locked --manifest-path $manifest --target-dir $target @features --all-targets -- -D warnings
        if ($LASTEXITCODE) { throw 'Rust media lint failed' }
        & cargo test --locked --manifest-path $manifest --target-dir $target @features
        if ($LASTEXITCODE) { throw 'Rust media tests failed' }
    }
    if ($BuildOnly) { return }
    if ($Probe) {
        & "$target/$buildProfile/sofalink-gst-probe.exe"
        if ($LASTEXITCODE) { throw "Probe failed with exit code $LASTEXITCODE" }
        return
    }
    $selectedBackend = if ($Direct) { 'Direct' } else { 'Rust' }
    Set-SofaMediaEnvironment 'SOFALINK_MEDIA_BACKEND' $selectedBackend
    Set-SofaMediaEnvironment 'SOFALINK_RUST_HOST' "$target/$buildProfile/$exe"
    & $env:SOFALINK_RUST_HOST --device 127.0.0.1 --check-plugins
    if ($LASTEXITCODE) { throw 'Rust media plugin check failed' }
    if ($Run) { & $Run }
}
finally {
    foreach ($key in $previous.Keys) {
        # PowerShell can coerce a missing value to "" at the .NET string boundary.
        # An empty SOFALINK_RUST_HOST is an invalid override, so restore absence too.
        if ($null -eq $previous[$key]) {
            Remove-Item -LiteralPath "Env:$key" -ErrorAction SilentlyContinue
        } else {
            [Environment]::SetEnvironmentVariable($key, $previous[$key])
        }
    }
}
