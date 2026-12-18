# Run in Windows PowerShell 5.1 against the actual packaged .NET Framework assembly.
param([Parameter(Mandatory)][string]$Panel,[switch]$Live)
$ErrorActionPreference='Stop'
Set-StrictMode -Version Latest
$path=(Resolve-Path -LiteralPath $Panel).Path
$assembly=[Reflection.Assembly]::LoadFile($path)
# A bare csc.exe build falls back to legacy TLS when launched outside PowerShell.
$target=$assembly.GetCustomAttributes([Runtime.Versioning.TargetFrameworkAttribute],$false)
if (!$target -or $target[0].FrameworkName -ne '.NETFramework,Version=v4.8') {
    throw 'Update check requires .NET Framework 4.8 as the panel target'
}
$version=(Get-Content "$PSScriptRoot/../version.properties" -Raw | ConvertFrom-StringData).version
if ([SofaLink.Updates]::Current -cne $version) {throw 'Panel version differs from version.properties'}
function New-TestRelease([string]$Tag,[bool]$Preview=$false,[bool]$Draft=$false) {
    $zip='sofaLink-'+$Tag.Substring(1)+'-windows-x64.zip'
    @{tag_name=$Tag;draft=$Draft;prerelease=$Preview;assets=@(@{name=$zip},@{name="$zip.sha256"})}
}
$missing=New-TestRelease 'v4.1.0'
$missing.assets=@($missing.assets[0])
$items=@(
    New-TestRelease 'v1.0.0-rc.10' $true
    New-TestRelease 'v1.0.0-rc.2' $true
    New-TestRelease 'v1.0.0-beta.22' $true
    New-TestRelease 'v0.10.0'
    New-TestRelease 'v0.9.0'
    New-TestRelease 'v5.0.0' $false $true
    New-TestRelease 'v7.0.0-alpha.1'
    New-TestRelease 'v8.0.0' $true
    New-TestRelease 'v9.0.0/invalid'
    $missing
)
$json=ConvertTo-Json -InputObject $items -Depth 6 -Compress
if ([SofaLink.Updates]::SelectTag($json,'0.2.0',$false) -cne 'v0.10.0') {throw 'Stable selection failed'}
if ([SofaLink.Updates]::SelectTag($json,'0.2.0',$true) -cne 'v1.0.0-rc.10') {throw 'Preview selection failed'}
if ([SofaLink.Updates]::SelectTag($json,'1.0.0',$true)) {throw 'Downgrade offered'}
if ([SofaLink.Updates]::SelectTag($json,'0.10.0',$false)) {throw 'Current release offered'}
if ([SofaLink.Updates]::SelectTag('[]','0.2.0',$true)) {throw 'Empty channel returned an update'}
if ([SofaLink.Updates]::SelectTag($json,'0.10.0-rc.1',$false) -cne 'v0.10.0') {throw 'Promotion failed'}
Write-Host "PASS $version stable/preview, ordering, promotion, draft, malformed, missing assets, downgrade"
if ($Live) {
    $tag=[SofaLink.Updates]::Query($true,[Threading.CancellationToken]::None).GetAwaiter().GetResult()
    if ($tag) { Write-Host "Available $tag" } else { Write-Host 'Live GitHub check succeeded, no newer build' }
}
