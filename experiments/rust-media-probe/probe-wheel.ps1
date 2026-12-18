#Requires -Version 7.0
param([switch]$BuildOnly)
& "$PSScriptRoot/../../scripts/rust-media.ps1" -Probe -BuildOnly:$BuildOnly
