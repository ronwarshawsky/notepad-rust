$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
. (Join-Path $root 'scripts\nr-startup.ps1')
$name = 'NRStartupIntegration-' + [guid]::NewGuid().ToString('N')
$run = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('Software\Microsoft\Windows\CurrentVersion\Run', $true)
if ($null -eq $run) { throw 'Could not open the Windows Run registry key.' }
try {
    if ($null -ne $run.GetValue($name)) { throw 'Test startup value already exists.' }
    $target = Join-Path $root 'target'
    $oldExe = Join-Path $target 'debug\rust-notepad.exe'
    $newExe = Join-Path $target 'startup-test\rust-notepad.exe'
    $session = Join-Path $target 'startup-test\session.sqlite'
    $oldValue = '"' + $oldExe + '" --session-path "' + $session + '"'
    $newValue = '"' + $newExe + '" --session-path "' + $session + '"'
    $run.SetValue($name, $oldValue, [Microsoft.Win32.RegistryValueKind]::String)
    Update-NRStartupEntry -InstalledExe $newExe -TargetRoot $target -ValueName $name -OldPaths @($oldExe)
    if ($run.GetValue($name) -cne $newValue) { throw 'NR startup entry was not migrated with its session path intact.' }
    $foreign = '"C:\Foreign\rust-notepad.exe" --session-path "C:\Foreign\notes.sqlite"'
    $run.SetValue($name, $foreign, [Microsoft.Win32.RegistryValueKind]::String)
    Update-NRStartupEntry -InstalledExe $newExe -TargetRoot $target -ValueName $name -OldPaths @()
    if ($run.GetValue($name) -cne $foreign) { throw 'A foreign startup entry was changed.' }
    $run.SetValue($name, $oldValue, [Microsoft.Win32.RegistryValueKind]::ExpandString)
    Update-NRStartupEntry -InstalledExe $newExe -TargetRoot $target -ValueName $name -OldPaths @($oldExe)
    if ($run.GetValueKind($name) -ne [Microsoft.Win32.RegistryValueKind]::ExpandString -or $run.GetValue($name) -cne $oldValue) { throw 'An unrecognized startup value was changed.' }
    $run.DeleteValue($name)
    Update-NRStartupEntry -InstalledExe $newExe -TargetRoot $target -ValueName $name -OldPaths @()
    if ($null -ne $run.GetValue($name)) { throw 'Deployment enabled a disabled startup entry.' }
    Write-Host 'Real Windows startup registry migration and foreign-entry protection passed.'
} finally {
    $run.DeleteValue($name, $false)
    $run.Dispose()
}
