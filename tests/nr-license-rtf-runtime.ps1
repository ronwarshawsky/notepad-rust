$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$rtfPath = Join-Path $root 'target\installer\nr-license.rtf'
Add-Type -AssemblyName System.Windows.Forms
$box = [Windows.Forms.RichTextBox]::new()
try {
    $box.Rtf = [IO.File]::ReadAllText($rtfPath)
    $displayed = $box.Text.Replace("`r`n", "`n").TrimEnd("`r", "`n")
    foreach ($file in @('LICENSE', 'NOTEPAD-MANAGER-LICENSE')) {
        $expected = [IO.File]::ReadAllText((Join-Path $root $file)).Replace("`r`n", "`n").TrimEnd("`r", "`n")
        if (-not $displayed.Contains($expected)) { throw "The rendered installer license omits or changes $file." }
    }
    Write-Host 'Windows RichEdit rendered both installer licenses without changing their text.'
} finally { $box.Dispose() }
