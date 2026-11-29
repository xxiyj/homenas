param([ValidateSet('start','background','package','help')][string]$Action = 'start')
$ErrorActionPreference = 'Stop'
if ($Action -eq 'package') {
    & (Join-Path $PSScriptRoot 'scripts\package-native.ps1')
} elseif ($Action -eq 'help') {
    Write-Host 'HomeNAS.cmd [start|background|package] - Rust EXE only. Exit using the tray menu.'
} else {
    & (Join-Path $PSScriptRoot 'scripts\start-native.ps1') -Mode $Action
}
