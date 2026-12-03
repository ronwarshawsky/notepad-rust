$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'nr-hash.ps1')
try {
    $root = Split-Path -Parent $PSScriptRoot
    $target = if ($env:CARGO_TARGET_DIR) {
        if ([IO.Path]::IsPathRooted($env:CARGO_TARGET_DIR)) { [IO.Path]::GetFullPath($env:CARGO_TARGET_DIR) }
        else { [IO.Path]::GetFullPath((Join-Path $root $env:CARGO_TARGET_DIR)) }
    } else { Join-Path $root 'target' }
    $install = if ($env:NR_INSTALL_DIR) { [IO.Path]::GetFullPath($env:NR_INSTALL_DIR) } else { Join-Path $env:LOCALAPPDATA 'Programs\NR' }
    $installedExe = Join-Path $install 'rust-notepad.exe'
    $buildExe = Join-Path $target 'nr-deploy-build\x86_64-pc-windows-msvc\release\rust-notepad.exe'
    $sessionId = (Get-Process -Id $PID).SessionId
    $sessionArgs = if ($env:NR_SESSION_PATH) { @('--session-path', ('"' + [IO.Path]::GetFullPath($env:NR_SESSION_PATH) + '"')) } else { @() }
    $running = @(Get-Process -Name 'rust-notepad' -ErrorAction SilentlyContinue | Where-Object SessionId -eq $sessionId)
    if ($running.Count -gt 1) { throw 'More than one NR process is present in this Windows session; cannot identify the resident session.' }
    if ($running.Count -eq 1) {
        $runningExe = $running[0].Path
        $requestParams = @{ FilePath = $runningExe; WorkingDirectory = (Split-Path -Parent $runningExe); PassThru = $true; ErrorAction = 'Stop' }
        if ($sessionArgs.Count -gt 0) { $requestParams.ArgumentList = $sessionArgs }
        $request = Start-Process @requestParams
        if (-not $request.WaitForExit(15000)) { throw 'NR did not acknowledge the request to open its windows. Check for an NR error dialog.' }
        if ($request.ExitCode -ne 0) { throw "NR did not open the requested session (exit code $($request.ExitCode))." }
        Write-Host 'Requested the running NR session to open its windows.'
        exit 0
    }
    if (Test-Path -LiteralPath $installedExe -PathType Leaf) { $exe = $installedExe } else {
        if (-not (Test-Path -LiteralPath $buildExe -PathType Leaf)) { throw 'NR has not been installed or built. Run build-msi.cmd or deploy-nr.cmd first.' }
        $digest = Get-NRSha256 $buildExe
        $runDirectory = Join-Path (Join-Path $target 'nr-run') $digest
        $exe = Join-Path $runDirectory 'rust-notepad.exe'
        New-Item -ItemType Directory -Path $runDirectory -Force | Out-Null
        if (-not (Test-Path -LiteralPath $exe -PathType Leaf)) {
            $temporary = Join-Path $runDirectory ('.nr-copy-' + $PID + '.tmp')
            $ownsTemporary = $false
            try {
                $inputStream = [IO.File]::OpenRead($buildExe)
                try {
                    $outputStream = [IO.File]::Open($temporary, [IO.FileMode]::CreateNew, [IO.FileAccess]::Write, [IO.FileShare]::None)
                    $ownsTemporary = $true
                    try { $inputStream.CopyTo($outputStream); $outputStream.Flush($true) } finally { $outputStream.Dispose() }
                } finally { $inputStream.Dispose() }
                if ((Get-NRSha256 $temporary) -ne $digest) { throw 'The release build changed while it was being copied; retry starting NR.' }
                try { [IO.File]::Move($temporary, $exe) } catch [IO.IOException] {
                    if (-not (Test-Path -LiteralPath $exe -PathType Leaf)) { throw }
                }
            } finally {
                if ($ownsTemporary -and (Test-Path -LiteralPath $temporary -PathType Leaf)) { Remove-Item -LiteralPath $temporary -Force -ErrorAction SilentlyContinue }
            }
        }
        if ((Get-NRSha256 $exe) -ne $digest) { throw 'The cached NR executable does not match the release build.' }
    }
    $startParams = @{ FilePath = $exe; WorkingDirectory = (Split-Path -Parent $exe); PassThru = $true; ErrorAction = 'Stop' }
    if ($sessionArgs.Count -gt 0) { $startParams.ArgumentList = $sessionArgs }
    $process = Start-Process @startParams
    if ($process.WaitForExit(1500)) { throw "NR exited immediately with code $($process.ExitCode)." }
    Write-Host "NR started (PID $($process.Id)): $exe"
    exit 0
} catch {
    Write-Error $_
    exit 1
}
