$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
$script = Join-Path $PSScriptRoot 'msi-version.ps1'
$ordered = @('0.3.0-alpha.1', '0.3.0-alpha.10', '0.3.0-beta.1', '0.3.0-rc.2', '0.3.0-rc.10', '0.3.0')
$mapped = @($ordered | ForEach-Object { & $script -Version $_ })
for ($i = 1; $i -lt $mapped.Count; $i++) {
    if ([version]$mapped[$i - 1] -ge [version]$mapped[$i]) { throw "Incorrect MSI ordering: $($ordered[$i - 1]), $($ordered[$i])" }
}
foreach ($version in @('0.3.0-preview.1', '0.3.0-rc.0', '0.3.0-rc.200', '0.3.65', '256.0.0')) {
    $failed = $false
    try { & $script -Version $version | Out-Null } catch { $failed = $true }
    if (!$failed) { throw "Accepted unsupported MSI version: $version" }
}
