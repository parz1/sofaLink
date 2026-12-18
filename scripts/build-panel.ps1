#Requires -Version 7.0
param([Parameter(Mandatory)][string]$OutputDirectory)
$ErrorActionPreference='Stop'
Set-StrictMode -Version Latest
$src=Join-Path (Split-Path $PSScriptRoot) 'apps/panel'
$framework=Join-Path $env:SystemRoot 'Microsoft.NET/Framework64/v4.0.30319'
$product = Get-Content (Join-Path (Split-Path $PSScriptRoot) 'version.properties') -Raw | ConvertFrom-StringData
$version=$product.version
if ($version -cnotmatch '^\d+\.\d+\.\d+(-(alpha|beta|rc)\.[1-9]\d*)?$') {throw 'Invalid version'}
$metadata=Join-Path ([IO.Path]::GetTempPath()) ("sofaLink-"+[Guid]::NewGuid().ToString('N')+".cs")
$refs=@('System.Net.Http','System','System.Core','System.Drawing','System.Windows.Forms','System.Web.Extensions',
    'System.Xaml','WPF/WindowsBase','WPF/PresentationCore','WPF/PresentationFramework','WPF/UIAutomationTypes')
$references=foreach($lib in $refs){"/reference:$framework\$lib.dll"}
$null=New-Item -ItemType Directory -Force -Path $OutputDirectory
# One high-contrast sofa silhouette shared by Explorer, the window and notification area.
Add-Type -AssemblyName System.Drawing
$bitmap=[Drawing.Bitmap]::new(64,64)
$g=[Drawing.Graphics]::FromImage($bitmap)
$g.SmoothingMode='AntiAlias'
$ink=[Drawing.SolidBrush]::new([Drawing.ColorTranslator]::FromHtml('#5546B6'))
$paper=[Drawing.Brushes]::White
$buf=[IO.MemoryStream]::new()
$icon=Join-Path ([IO.Path]::GetTempPath()) ("sofaLink-"+[Guid]::NewGuid().ToString('N')+".ico")
try {
    $numeric=($version -split '-')[0]
    @"
using System.Reflection;
[assembly: System.Runtime.Versioning.TargetFramework(".NETFramework,Version=v4.8")]
[assembly: AssemblyTitle("sofaLink")]
[assembly: AssemblyProduct("sofaLink")]
[assembly: AssemblyVersion("$numeric.0")]
[assembly: AssemblyInformationalVersion("$version")]
"@ | Set-Content -LiteralPath $metadata
    $g.FillEllipse($ink,0,0,63,63)
    $g.FillRectangle($paper,17,18,30,15)
    $g.FillRectangle($paper,11,30,6,15)
    $g.FillRectangle($paper,47,30,6,15)
    $g.FillRectangle($paper,14,36,36,9)
    $g.FillRectangle($paper,16,44,5,4)
    $g.FillRectangle($paper,43,44,5,4)
    $bitmap.Save($buf,[Drawing.Imaging.ImageFormat]::Png)
    $header=[byte[]]@(0,0,1,0,1,0,64,64,0,0,1,0,32,0)
    [IO.File]::WriteAllBytes($icon,($header+[BitConverter]::GetBytes([int]$buf.Length)+[BitConverter]::GetBytes([int]22)+$buf.ToArray()))
    $assets=@("/win32icon:$icon","/out:$OutputDirectory\sofaLink.exe","/resource:$src\Panel.xaml,Panel.xaml","/resource:$src\Room.xaml,Room.xaml")
    & "$framework\csc.exe" /nologo /target:winexe /platform:x64 /optimize+ /utf8output /codepage:65001 /warnaserror+ @references @assets "$src\Panel.cs" "$src\HostClient.cs" "$src\Checks.cs" "$src\Updates.cs" $metadata "/resource:$src\Updates.xaml,Updates.xaml"
    if($LASTEXITCODE){throw 'Windows panel compilation failed'}
} finally {
    if (Test-Path -LiteralPath $metadata) {Remove-Item -LiteralPath $metadata}
    $buf.Dispose()
    $g.Dispose()
    $bitmap.Dispose()
    $ink.Dispose()
    if (Test-Path -LiteralPath $icon) {Remove-Item -LiteralPath $icon}
}
