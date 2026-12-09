$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$target = if ($env:CARGO_TARGET_DIR) {
    if ([IO.Path]::IsPathRooted($env:CARGO_TARGET_DIR)) { [IO.Path]::GetFullPath($env:CARGO_TARGET_DIR) }
    else { [IO.Path]::GetFullPath((Join-Path $root $env:CARGO_TARGET_DIR)) }
} else { Join-Path $root 'target' }
$install = if ($env:NR_INSTALL_DIR) { [IO.Path]::GetFullPath($env:NR_INSTALL_DIR) } else { Join-Path $env:LOCALAPPDATA 'Programs\NR' }
$deployTarget = Join-Path $target 'nr-deploy-build'
$buildExe = Join-Path $deployTarget 'x86_64-pc-windows-msvc\release\rust-notepad.exe'
$installedExe = Join-Path $install 'rust-notepad.exe'
$sessionPath = if ($env:NR_SESSION_PATH) { [IO.Path]::GetFullPath($env:NR_SESSION_PATH) } else { [IO.Path]::GetFullPath((Join-Path $env:LOCALAPPDATA 'RustNotepad\session.sqlite')) }
$stage = Join-Path $install ('.nr-deploy-' + $PID + '.tmp')
$previous = Join-Path $install ('.nr-previous-' + $PID + '.exe')
$oldPaths = @()
$replaced = $false
$closedOld = $false
$stageOwned = $false
$launched = $null
. (Join-Path $PSScriptRoot 'nr-startup.ps1')
. (Join-Path $PSScriptRoot 'nr-hash.ps1')
. (Join-Path $PSScriptRoot 'nr-process-session.ps1')
try {
    Write-Host 'Building the NR release...'
    Push-Location $root
    try {
        & cargo build --release --locked --target x86_64-pc-windows-msvc --target-dir $deployTarget
        if ($LASTEXITCODE -ne 0) { throw "Cargo build failed with exit code $LASTEXITCODE." }
    } finally { Pop-Location }
    if (-not (Test-Path -LiteralPath $buildExe -PathType Leaf)) { throw "Release executable not found: $buildExe" }
    if ([IO.Path]::GetFullPath($buildExe) -eq [IO.Path]::GetFullPath($installedExe)) { throw 'The build and install executable paths must be different.' }
    New-Item -ItemType Directory -Path $install -Force | Out-Null
    if ((Test-Path -LiteralPath $stage) -or (Test-Path -LiteralPath $previous)) { throw 'A deployment file already exists for this process; no files were replaced.' }
    $sourceStream = [IO.File]::OpenRead($buildExe)
    try {
        $stageStream = [IO.File]::Open($stage, [IO.FileMode]::CreateNew, [IO.FileAccess]::Write, [IO.FileShare]::None)
        $stageOwned = $true
        try { $sourceStream.CopyTo($stageStream); $stageStream.Flush($true) } finally { $stageStream.Dispose() }
    } finally { $sourceStream.Dispose() }
    if ((Get-NRSha256 $buildExe) -ne (Get-NRSha256 $stage)) { throw 'The staged executable does not match the release build.' }
    foreach ($license in @(@('LICENSE', 'LICENSE.txt'), @('NOTEPAD-MANAGER-LICENSE', 'NOTEPAD-MANAGER-LICENSE.txt'), @('vendor\scintilla\License.txt', 'SCINTILLA-LICENSE.txt'))) {
        $sourceLicense = Join-Path $root $license[0]
        $installedLicense = Join-Path $install $license[1]
        Copy-Item -LiteralPath $sourceLicense -Destination $installedLicense -Force -ErrorAction Stop
        if ((Get-NRSha256 $sourceLicense) -ne (Get-NRSha256 $installedLicense)) { throw "The installed license does not match: $installedLicense" }
    }

    Add-Type -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;
public static class NRDeploymentWindows {
    public sealed class Window { public IntPtr Handle; public string ClassName; public string Title; public bool Visible; }
    private delegate bool EnumProc(IntPtr window, IntPtr parameter);
    [DllImport("user32.dll")] private static extern bool EnumWindows(EnumProc callback, IntPtr parameter);
    [DllImport("user32.dll")] private static extern uint GetWindowThreadProcessId(IntPtr window, out uint process);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] private static extern int GetClassName(IntPtr window, StringBuilder text, int length);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] private static extern int GetWindowText(IntPtr window, StringBuilder text, int length);
    [DllImport("user32.dll")] private static extern bool IsWindowVisible(IntPtr window);
    [DllImport("user32.dll", SetLastError = true)] private static extern bool PostMessage(IntPtr window, uint message, IntPtr wParam, IntPtr lParam);
    public static Window[] List(uint process) {
        var result = new List<Window>();
        EnumWindows(delegate(IntPtr window, IntPtr parameter) {
            uint owner; GetWindowThreadProcessId(window, out owner);
            if (owner == process) { var name = new StringBuilder(256); var title = new StringBuilder(32768); GetClassName(window, name, name.Capacity); GetWindowText(window, title, title.Capacity); result.Add(new Window { Handle = window, ClassName = name.ToString(), Title = title.ToString(), Visible = IsWindowVisible(window) }); }
            return true;
        }, IntPtr.Zero);
        return result.ToArray();
    }
    public static bool Close(IntPtr window) { return PostMessage(window, 0x10, IntPtr.Zero, IntPtr.Zero); }
    public static bool ExitResident(IntPtr window) { return PostMessage(window, 0x8053, IntPtr.Zero, IntPtr.Zero); }
}
'@
    $sessionId = (Get-Process -Id $PID).SessionId
    $processes = @(Get-Process -Name 'rust-notepad' -ErrorAction SilentlyContinue | Where-Object SessionId -eq $sessionId)
    $targetPrefix = [IO.Path]::GetFullPath($target).TrimEnd('\') + '\'
    $closePlan = @()
    foreach ($process in $processes) {
        $oldPath = [IO.Path]::GetFullPath($process.Path)
        if ($oldPath -ne [IO.Path]::GetFullPath($installedExe) -and -not $oldPath.StartsWith($targetPrefix, [StringComparison]::OrdinalIgnoreCase)) {
            throw "An NR process is running from an unexpected path: $oldPath. Close it before deploying."
        }
        $oldPaths += $oldPath
        $windows = @([NRDeploymentWindows]::List([uint32]$process.Id))
        if (@($windows | Where-Object { $_.Visible -and $_.ClassName -ne 'RustNotepadWindow' -and $_.ClassName -ne 'tooltips_class32' }).Count -gt 0) {
            throw 'NR has an open dialog or auxiliary window. Finish or close it before deploying.'
        }
        $editors = @($windows | Where-Object ClassName -eq 'RustNotepadWindow')
        $hosts = @($windows | Where-Object ClassName -eq 'RustNotepadResident')
        if ($hosts.Count -gt 1) { throw 'NR has multiple resident hosts; cannot request a safe shutdown.' }
        if ($hosts.Count -eq 1) {
            $prefix = 'NR session: '
            if (-not $hosts[0].Title.StartsWith($prefix, [StringComparison]::Ordinal)) { throw 'The running NR session identity is unavailable; no windows were closed.' }
            $runningSession = $hosts[0].Title.Substring($prefix.Length)
            if ($runningSession.StartsWith('\\?\UNC\', [StringComparison]::OrdinalIgnoreCase)) { $runningSession = '\\' + $runningSession.Substring(8) }
            elseif ($runningSession.StartsWith('\\?\', [StringComparison]::OrdinalIgnoreCase)) { $runningSession = $runningSession.Substring(4) }
            if (-not [String]::Equals([IO.Path]::GetFullPath($runningSession), $sessionPath, [StringComparison]::OrdinalIgnoreCase)) {
                throw 'The running NR process uses a different session path. Set NR_SESSION_PATH to that session before deploying; no windows were closed.'
            }
        } else {
            $defaultSession = Join-Path $env:LOCALAPPDATA 'RustNotepad\session.sqlite'
            $runningSession = [NRLegacySession]::SessionPath([uint32]$process.Id, $defaultSession)
            if (-not [String]::Equals($runningSession, $sessionPath, [StringComparison]::OrdinalIgnoreCase)) {
                throw 'The running legacy NR process uses a different session path. Set NR_SESSION_PATH to that session before deploying; no windows were closed.'
            }
        }
        if ($editors.Count -eq 0 -and $hosts.Count -eq 0) { throw 'NR has no editor or resident host available for a safe shutdown.' }
        $closePlan += [PSCustomObject]@{ Process = $process; Editors = $editors; HostWindow = $hosts }
    }
    foreach ($entry in $closePlan) {
        if ($entry.HostWindow.Count -eq 1) {
            if (-not [NRDeploymentWindows]::ExitResident($entry.HostWindow[0].Handle)) { throw 'Could not request the resident NR process to exit.' }
        } else {
            foreach ($window in $entry.Editors) {
                if (-not [NRDeploymentWindows]::Close($window.Handle)) { throw 'Could not request NR window closure.' }
            }
        }
        if (-not $entry.Process.WaitForExit(45000)) { throw 'NR did not close normally. It was not force-stopped; resolve any error and retry.' }
        $closedOld = $true
    }

    if (Test-Path -LiteralPath $installedExe -PathType Leaf) {
        [IO.File]::Replace($stage, $installedExe, $previous)
        $replaced = $true
    } else { [IO.File]::Move($stage, $installedExe) }
    if ((Get-NRSha256 $buildExe) -ne (Get-NRSha256 $installedExe)) { throw 'The installed executable does not match the release build.' }
    $launched = Start-Process -FilePath $installedExe -ArgumentList @('--session-path', ('"' + $sessionPath + '"')) -WorkingDirectory $install -PassThru -ErrorAction Stop
    if ($launched.WaitForExit(1500)) { throw "The installed NR exited immediately with code $($launched.ExitCode)." }

    try {
      $startupName = if ($env:NR_STARTUP_VALUE_NAME) { $env:NR_STARTUP_VALUE_NAME } else { 'RustNotepad' }
      Update-NRStartupEntry -InstalledExe $installedExe -TargetRoot $target -ValueName $startupName -OldPaths $oldPaths
    } catch { Write-Warning "NR is running, but its existing sign-in entry could not be checked or updated: $_" }
    Write-Host "Deployed and started NR (PID $($launched.Id)): $installedExe"
    if ($replaced) { Write-Host "Previous installed executable retained: $previous" }
    exit 0
} catch {
    $failure = $_
    if ($replaced -and ($null -eq $launched -or $launched.HasExited) -and (Test-Path -LiteralPath $previous -PathType Leaf)) {
        try { [IO.File]::Replace($previous, $installedExe, $null) } catch { Write-Warning "Could not restore the previous installed executable: $_" }
    }
    $stillRunning = @(Get-Process -Name 'rust-notepad' -ErrorAction SilentlyContinue | Where-Object SessionId -eq $sessionId).Count -gt 0
    if ($closedOld -and -not $stillRunning -and ($null -eq $launched -or $launched.HasExited) -and (Test-Path -LiteralPath $oldPaths[0] -PathType Leaf)) {
        try { Start-Process -FilePath $oldPaths[0] -ArgumentList @('--session-path', ('"' + $sessionPath + '"')) -WorkingDirectory (Split-Path -Parent $oldPaths[0]) | Out-Null; Write-Warning 'Restarted the previous NR executable after deployment failed.' } catch { Write-Warning "Could not restart the previous NR executable: $_" }
    }
    Write-Error $failure
    exit 1
} finally {
    if ($stageOwned -and (Test-Path -LiteralPath $stage -PathType Leaf)) { Remove-Item -LiteralPath $stage -Force -ErrorAction SilentlyContinue }
}
