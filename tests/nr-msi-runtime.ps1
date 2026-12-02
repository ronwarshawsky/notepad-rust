param(
    [Parameter(Mandatory = $true)][ValidateSet('install', 'uninstall')] [string] $Action,
    [Parameter(Mandatory = $true)][string] $TestRoot
)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$testRoot = [IO.Path]::GetFullPath($TestRoot)
$targetRoot = [IO.Path]::GetFullPath((Join-Path $root 'target')).TrimEnd('\') + '\'
if (-not $testRoot.StartsWith($targetRoot, [StringComparison]::OrdinalIgnoreCase)) { throw 'Test path is outside the project target directory.' }
$installDir = Join-Path $testRoot 'installed'
$toml = Get-Content -LiteralPath (Join-Path $root 'Cargo.toml') -Raw
if ($toml -notmatch '(?m)^version\s*=\s*"([^"]+)"') { throw 'Package version not found.' }
$msiPath = Join-Path $root ('target\installer\nr-' + $Matches[1] + '-x64.msi')
$installer = New-Object -ComObject WindowsInstaller.Installer
$database = $installer.OpenDatabase($msiPath, 0)
$view = $database.OpenView("SELECT ``Value`` FROM ``Property`` WHERE ``Property``='ProductCode'")
$view.Execute()
$product = $view.Fetch().StringData(1)
$view.Close()
if ($Action -eq 'install') {
    if ($installer.ProductState($product) -ne -1 -or (Test-Path -LiteralPath $testRoot)) { throw 'Test product or directory already exists; refusing to replace it.' }
    $defaultExe = Join-Path $env:LOCALAPPDATA 'Programs\NR\rust-notepad.exe'
    $menu = Join-Path ([Environment]::GetFolderPath('Programs')) 'NR - Rust Notepad\NR - Rust Notepad.lnk'
    $registry = Get-ItemProperty 'HKCU:\Software\RustNotepad\Installer' -ErrorAction SilentlyContinue
    if ((Test-Path -LiteralPath $defaultExe) -or (Test-Path -LiteralPath $menu) -or $null -ne $registry) { throw 'An existing NR installation or installer registration was found; refusing the MSI test.' }
    New-Item -ItemType Directory -Path $testRoot | Out-Null
    $arguments = @('/i', ('"' + $msiPath + '"'), '/qn', '/norestart', ('INSTALLFOLDER="' + $installDir + '"'), '/L*v', ('"' + (Join-Path $testRoot 'install.log') + '"'))
    $process = Start-Process -FilePath 'msiexec.exe' -ArgumentList $arguments -WindowStyle Hidden -Wait -PassThru
    if ($process.ExitCode -ne 0) { throw "MSI installation failed with exit code $($process.ExitCode)." }
    if ($installer.ProductState($product) -ne 5) { throw 'Windows Installer did not report the product installed.' }
    $exe = Join-Path $installDir 'rust-notepad.exe'
    $source = Join-Path $root 'target\nr-deploy-build\x86_64-pc-windows-msvc\release\rust-notepad.exe'
    if (-not (Test-Path -LiteralPath $exe -PathType Leaf)) { throw 'MSI did not install the NR executable into the requested directory.' }
    if ((Get-FileHash -LiteralPath $exe -Algorithm SHA256).Hash -ne (Get-FileHash -LiteralPath $source -Algorithm SHA256).Hash) { throw 'MSI executable differs from the release build.' }
    $license = Join-Path $installDir 'LICENSE.txt'
    if (-not (Test-Path -LiteralPath $license -PathType Leaf) -or (Get-FileHash -LiteralPath $license -Algorithm SHA256).Hash -ne (Get-FileHash -LiteralPath (Join-Path $root 'LICENSE') -Algorithm SHA256).Hash) { throw 'MSI license is missing or differs from the source.' }
    $thirdPartyLicense = Join-Path $installDir 'NOTEPAD-MANAGER-LICENSE.txt'
    if (-not (Test-Path -LiteralPath $thirdPartyLicense -PathType Leaf) -or (Get-FileHash -LiteralPath $thirdPartyLicense -Algorithm SHA256).Hash -ne (Get-FileHash -LiteralPath (Join-Path $root 'NOTEPAD-MANAGER-LICENSE') -Algorithm SHA256).Hash) { throw 'MSI third-party license is missing or differs from the source.' }
    $menu = Join-Path ([Environment]::GetFolderPath('Programs')) 'NR - Rust Notepad\NR - Rust Notepad.lnk'
    if (-not (Test-Path -LiteralPath $menu -PathType Leaf)) { throw 'MSI Start menu shortcut is missing.' }
    $shortcut = (New-Object -ComObject WScript.Shell).CreateShortcut($menu)
    if ($shortcut.TargetPath -ine $exe) { throw 'MSI Start menu shortcut points to a different executable.' }
    Write-Host "MSI installed and verified: $exe"
} else {
    if ($installer.ProductState($product) -ne 5 -or -not (Test-Path -LiteralPath (Join-Path $installDir 'rust-notepad.exe') -PathType Leaf)) { throw 'Expected test installation is absent; refusing to uninstall another product.' }
    $session = Join-Path $testRoot 'session.sqlite'
    if (-not (Test-Path -LiteralPath $session -PathType Leaf)) { throw 'Expected real test session is missing.' }
    $sessionHash = (Get-FileHash -LiteralPath $session -Algorithm SHA256).Hash
    $arguments = @('/x', $product, '/qn', '/norestart', '/L*v', ('"' + (Join-Path $testRoot 'uninstall.log') + '"'))
    $process = Start-Process -FilePath 'msiexec.exe' -ArgumentList $arguments -WindowStyle Hidden -Wait -PassThru
    if ($process.ExitCode -ne 0) { throw "MSI uninstall failed with exit code $($process.ExitCode)." }
    if ($installer.ProductState($product) -ne -1) { throw 'Windows Installer still reports the test product installed.' }
    if (Test-Path -LiteralPath (Join-Path $installDir 'rust-notepad.exe')) { throw 'MSI executable remains after uninstall.' }
    $menu = Join-Path ([Environment]::GetFolderPath('Programs')) 'NR - Rust Notepad\NR - Rust Notepad.lnk'
    if (Test-Path -LiteralPath $menu) { throw 'MSI shortcut remains after uninstall.' }
    if (-not (Test-Path -LiteralPath $session -PathType Leaf) -or (Get-FileHash -LiteralPath $session -Algorithm SHA256).Hash -ne $sessionHash) { throw 'MSI uninstall changed the test session.' }
    Write-Host 'MSI uninstalled and verified; session data was not removed.'
}
