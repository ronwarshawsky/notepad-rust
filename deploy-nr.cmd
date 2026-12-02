@echo off
setlocal
pushd "%~dp0" || exit /b 1
powershell.exe -NoProfile -ExecutionPolicy Bypass -File "%~dp0scripts\deploy-nr.ps1"
set "NR_EXIT=%ERRORLEVEL%"
popd
exit /b %NR_EXIT%
