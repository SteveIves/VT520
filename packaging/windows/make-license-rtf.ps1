# Makes the licence text the Windows installer shows: an RTF copy of a plain-text file.
#
#   pwsh make-license-rtf.ps1 LICENSE.md license.rtf
param([Parameter(Mandatory)][string]$Source, [Parameter(Mandatory)][string]$Destination)

function ConvertTo-Rtf([string]$Line) {
    $out = [System.Text.StringBuilder]::new()
    foreach ($ch in $Line.ToCharArray()) {
        $code = [int]$ch
        if ($ch -eq '\' -or $ch -eq '{' -or $ch -eq '}') { [void]$out.Append('\').Append($ch) }
        elseif ($code -gt 127) { [void]$out.Append('\u').Append($(if ($code -lt 32768) { $code } else { $code - 65536 })).Append('?') }
        else { [void]$out.Append($ch) }
    }
    $out.ToString()
}

# The Markdown heading marker is dropped; each line of the licence ends a line in the RTF too.
$lines = Get-Content -LiteralPath $Source -Encoding utf8 | ForEach-Object { ConvertTo-Rtf ($_ -replace '^#+\s*', '') }
$rtf = '{\rtf1\ansi\deff0{\fonttbl{\f0\fswiss Arial;}}\f0\fs20' + "`n" + ($lines -join "\par`n") + "`n}"
[System.IO.File]::WriteAllText($Destination, $rtf, [System.Text.Encoding]::ASCII)
