param([Parameter(Mandatory = $true)][string]$Version)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

$match = [regex]::Match($Version, '^(\d+)\.(\d+)\.(\d+)(?:-(alpha|beta|rc)(?:\.(\d+))?)?$')
if (!$match.Success) {
    throw "Unsupported MSI release version: $Version. Use X.Y.Z or X.Y.Z-alpha.N, beta.N, or rc.N."
}
$major = [int]::Parse($match.Groups[1].Value)
$minor = [int]::Parse($match.Groups[2].Value)
$patch = [int]::Parse($match.Groups[3].Value)
$number = if ($match.Groups[5].Success) { [int]::Parse($match.Groups[5].Value) } else { 0 }
if ($major -gt 255 -or $minor -gt 255 -or $patch -gt 64 -or $number -gt 199) {
    throw "MSI release version exceeds supported range: $Version. Major/minor must be at most 255, patch at most 64, and prerelease number at most 199."
}
$stage = switch ($match.Groups[4].Value) {
    'alpha' { 0 }
    'beta' { 200 }
    'rc' { 400 }
    default { 999 }
}
if ($match.Groups[4].Success -and $number -eq 0) {
    throw "Number the prerelease from 1: $Version"
}
'{0}.{1}.{2}' -f $major, $minor, ($patch * 1000 + $stage + $number)
