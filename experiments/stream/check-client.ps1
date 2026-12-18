param([string]$Jdk)
$ErrorActionPreference = 'Stop'
& "$PSScriptRoot/gradle.ps1" -Jdk $Jdk -Tasks @('-PjvmOnly', ':protocol:test')
