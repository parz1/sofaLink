param([string]$Bind='0.0.0.0:47990',[string]$Python,[switch]$Diagnostics,[switch]$ResetPairing, [ValidateSet('Direct','Rust','Python')][string]$MediaBackend)
$ErrorActionPreference='Stop'
if ($Python -and !$MediaBackend) { $MediaBackend = 'Python' }
if ($Python -and $MediaBackend -ne 'Python') { throw '-Python requires the Python media backend' }
Push-Location $PSScriptRoot
try {
    $hostArgs=@('--root',$PSScriptRoot,'--bind',$Bind)
    if($Python){$hostArgs+=@('--python',$Python)}
    if($Diagnostics){$hostArgs+='--diagnostics'}
    if($ResetPairing){$hostArgs+='--reset-pairing'}
    & "$PSScriptRoot/scripts/with-media.ps1" -Backend $MediaBackend -Run {
        & cargo run --locked -p sofalink-host -- @hostArgs
        if($LASTEXITCODE -ne 0){throw 'sofaLink host exited with an error'}
    }
}finally {Pop-Location}
