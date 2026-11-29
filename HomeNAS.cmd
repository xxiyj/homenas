@echo off
setlocal
cd /d "%~dp0"
powershell.exe -NoLogo -NoProfile -ExecutionPolicy Bypass -File "%~dp0home-nas.ps1" %*
set "HomeNASExitCode=%errorlevel%"
if not "%HomeNASExitCode%"=="0" pause
exit /b %HomeNASExitCode%
