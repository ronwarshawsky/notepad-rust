function Update-NRStartupEntry {
    param(
        [Parameter(Mandatory = $true)][string] $InstalledExe,
        [Parameter(Mandatory = $true)][string] $TargetRoot,
        [Parameter(Mandatory = $true)][string] $ValueName,
        [string[]] $OldPaths = @()
    )
    $run = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('Software\Microsoft\Windows\CurrentVersion\Run', $true)
    if ($null -eq $run) { return }
    try {
        $registered = $run.GetValue($ValueName, $null, [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames)
        if ($registered -is [string] -and $run.GetValueKind($ValueName) -eq [Microsoft.Win32.RegistryValueKind]::String -and $registered -match '^"(?<exe>[^"]+)"(?<args> --session-path "[^"]+")$') {
            $registeredExe = [IO.Path]::GetFullPath($Matches.exe)
            $arguments = $Matches.args
            $targetPrefix = [IO.Path]::GetFullPath($TargetRoot).TrimEnd('\') + '\'
            $knownBuild = $registeredExe.StartsWith($targetPrefix, [StringComparison]::OrdinalIgnoreCase) -and [IO.Path]::GetFileName($registeredExe) -ieq 'rust-notepad.exe'
            if ($OldPaths -contains $registeredExe -or $registeredExe -eq [IO.Path]::GetFullPath($InstalledExe) -or $knownBuild) {
                if ($run.GetValue($ValueName, $null, [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames) -ceq $registered) {
                    $run.SetValue($ValueName, ('"' + $InstalledExe + '"' + $arguments), [Microsoft.Win32.RegistryValueKind]::String)
                } else { Write-Warning 'The NR sign-in entry changed during deployment and was not modified.' }
            } else { Write-Warning 'The existing NR sign-in entry belongs to a different executable and was not changed.' }
        } elseif ($null -ne $registered) { Write-Warning 'The existing NR sign-in entry was not recognized and was not changed.' }
    } finally { $run.Dispose() }
}
