@echo off
setlocal
pushd "%~dp0" || exit /b 1
if defined CARGO_TARGET_DIR (
    for %%I in ("%CARGO_TARGET_DIR%") do set "NR_TARGET=%%~fI"
) else (
    set "NR_TARGET=%~dp0target"
)
set "NR_BUILD_TARGET=%NR_TARGET%\nr-deploy-build"
for /f "tokens=3" %%V in ('findstr /b /c:"version = " Cargo.toml') do if not defined NR_VERSION set "NR_VERSION=%%~V"
if not defined NR_VERSION (
    echo Could not read the package version from Cargo.toml.
    goto :failed
)
if not defined NR_WIX_EXE set "NR_WIX_EXE=%~dp0target\wix5\wix.exe"
for %%I in ("%NR_WIX_EXE%") do set "NR_WIX_EXE=%%~fI"
if not exist "%NR_WIX_EXE%" (
    if /i not "%NR_WIX_EXE%"=="%~dp0target\wix5\wix.exe" (
        echo WiX executable was not found: "%NR_WIX_EXE%"
        goto :failed
    )
    dotnet tool install wix --version 5.0.2 --tool-path "%~dp0target\wix5"
    if errorlevel 1 goto :failed
)
call cargo build --release --locked --target x86_64-pc-windows-msvc --target-dir "%NR_BUILD_TARGET%"
if errorlevel 1 goto :failed
if not exist "%~dp0target\installer\" mkdir "%~dp0target\installer"
if errorlevel 1 goto :failed
powershell.exe -NoProfile -ExecutionPolicy Bypass -File "%~dp0scripts\create-license-rtf.ps1" -OutputPath "%~dp0target\installer\nr-license.rtf"
if errorlevel 1 goto :failed
set "NR_WIX_UI=%~dp0target\.wix\extensions\WixToolset.UI.wixext\5.0.2\wixext5\WixToolset.UI.wixext.dll"
if not exist "%NR_WIX_UI%" (
    pushd "%~dp0target" || goto :failed
    "%NR_WIX_EXE%" extension add WixToolset.UI.wixext/5.0.2
    if errorlevel 1 (popd & goto :failed)
    popd
)
"%NR_WIX_EXE%" build "%~dp0installer\nr.wxs" -ext "%NR_WIX_UI%" -arch x64 -d "Version=%NR_VERSION%" -d "ExePath=%NR_BUILD_TARGET%\x86_64-pc-windows-msvc\release\rust-notepad.exe" -d "LicensePath=%~dp0LICENSE" -d "NotepadManagerLicensePath=%~dp0NOTEPAD-MANAGER-LICENSE" -d "ScintillaLicensePath=%~dp0vendor\scintilla\License.txt" -d "LicenseRtfPath=%~dp0target\installer\nr-license.rtf" -o "%~dp0target\installer\nr-%NR_VERSION%-x64.msi"
if errorlevel 1 goto :failed
echo Created %~dp0target\installer\nr-%NR_VERSION%-x64.msi
popd
endlocal & exit /b 0

:failed
popd
endlocal & exit /b 1
