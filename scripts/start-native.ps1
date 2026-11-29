param([ValidateSet('start', 'background')][string]$Mode = 'start')
$ErrorActionPreference = 'Stop'
$exe = Join-Path (Split-Path $PSScriptRoot -Parent) 'artifacts\HomeNAS.exe'
if (-not (Test-Path -LiteralPath $exe -PathType Leaf)) {
    throw 'HomeNAS.exe is missing. Run scripts/package-native.ps1 first.'
}
if ($Mode -eq 'background') {
    Start-Process -FilePath $exe -ArgumentList '--background' -WindowStyle Hidden
} else {
    Start-Process -FilePath $exe -WindowStyle Hidden
}
