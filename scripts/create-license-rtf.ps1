param([Parameter(Mandatory = $true)][string] $OutputPath)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$content = [IO.File]::ReadAllText((Join-Path $root 'LICENSE')) + "`r`n`r`nThird-party notice:`r`n`r`n" + [IO.File]::ReadAllText((Join-Path $root 'NOTEPAD-MANAGER-LICENSE'))
$content += "`r`n`r`nScintilla third-party notice:`r`n`r`n" + [IO.File]::ReadAllText((Join-Path $root 'vendor\scintilla\License.txt'))
$rtf = [Text.StringBuilder]::new('{\rtf1\ansi\deff0{\fonttbl{\f0 Segoe UI;}}\f0\fs18 ')
for ($index = 0; $index -lt $content.Length; $index++) {
    $unit = [int]$content[$index]
    if ($unit -eq 13) {
        if ($index + 1 -lt $content.Length -and [int]$content[$index + 1] -eq 10) { $index++ }
        [void]$rtf.Append('\par ' + "`r`n")
    } elseif ($unit -eq 10) { [void]$rtf.Append('\par ' + "`r`n") }
    elseif ($unit -eq 9) { [void]$rtf.Append('\tab ') }
    elseif ($unit -eq 92 -or $unit -eq 123 -or $unit -eq 125) { [void]$rtf.Append('\').Append([char]$unit) }
    elseif ($unit -ge 32 -and $unit -le 126) { [void]$rtf.Append([char]$unit) }
    else { $signed = if ($unit -ge 32768) { $unit - 65536 } else { $unit }; [void]$rtf.Append('\u').Append($signed).Append('?') }
}
[void]$rtf.Append('}')
[IO.File]::WriteAllText($OutputPath, $rtf.ToString(), [Text.Encoding]::ASCII)
