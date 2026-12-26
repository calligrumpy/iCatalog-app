param(
    [Parameter(Mandatory = $true)]
    [ValidateSet('x86_64-pc-windows-msvc', 'aarch64-pc-windows-msvc')]
    [string]$Target,
    [string]$InstallerVersion
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

$version = (Select-String -Path crates/icatalog-cli/Cargo.toml -Pattern '^version = "([^"]+)"$').Matches[0].Groups[1].Value
$uiVersion = (Select-String -Path crates/icatalog-ui/Cargo.toml -Pattern '^version = "([^"]+)"$').Matches[0].Groups[1].Value
$versionMatch = [regex]::Match($version, '^(\d+)\.(\d+)\.(\d+)(?:-[0-9A-Za-z.]+)?$')
if ($version -cne $uiVersion -or !$versionMatch.Success) {
    throw 'CLI and UI versions must match (X.Y.Z or X.Y.Z-prerelease, without build metadata).'
}
$packageVersion = if ($InstallerVersion) { $InstallerVersion } else { $version }
$msiVersion = (& "$PSScriptRoot/msi-version.ps1" -Version $packageVersion).Trim()
$binaryDir = if ($env:ICATALOG_RELEASE_BINARY_DIR) { $env:ICATALOG_RELEASE_BINARY_DIR } else { "target/$Target/release" }
$outputDir = if ($env:ICATALOG_RELEASE_OUTPUT_DIR) { $env:ICATALOG_RELEASE_OUTPUT_DIR } else { 'target/release-assets' }
$arch = if ($Target -eq 'x86_64-pc-windows-msvc') { 'x64' } else { 'arm64' }
foreach ($name in @('icatalog.exe', 'icatalog-ui.exe')) {
    if (!(Test-Path -LiteralPath (Join-Path $binaryDir $name) -PathType Leaf)) {
        throw "Missing release binary: $binaryDir/$name"
    }
}
if (!(Get-Command wix -ErrorAction SilentlyContinue)) {
    throw 'WiX 5.0.2 is required. Install it with: dotnet tool install --global wix --version 5.0.2'
}
$wixVersion = (& wix --version).Trim()
if ($LASTEXITCODE -ne 0 -or $wixVersion -notmatch '^5\.0\.2(?:\+|$)') {
    throw "WiX 5.0.2 is required; found $wixVersion"
}

$outputDir = [System.IO.Path]::GetFullPath($outputDir)
$binaryDir = [System.IO.Path]::GetFullPath($binaryDir)
$iconArgs = @()
# Historical recovery builds can predate the desktop artwork helper.
if (Test-Path -LiteralPath 'crates/icatalog-media/examples/desktop_icons.rs') {
    $icon = Join-Path $binaryDir 'icons/icatalog.ico'
    $source = Join-Path $binaryDir 'icons/app-icon.svg'
    if (!(Test-Path -LiteralPath $icon -PathType Leaf) -or
        !(Test-Path -LiteralPath $source -PathType Leaf) -or
        (Get-FileHash -LiteralPath $source).Hash -ne (Get-FileHash -LiteralPath 'packaging/icons/app-icon.svg').Hash) {
        throw "Missing or stale Windows icon. Run task release:build -- --target $Target first."
    }
    $iconArgs = @('-d', "IconFile=$icon")
}
New-Item -ItemType Directory -Force -Path $outputDir | Out-Null
$fragment = Join-Path $outputDir "license-files-$arch.wxs"
$msi = Join-Path $outputDir "icatalog-$packageVersion-windows-$arch.msi"
$lines = [System.Collections.Generic.List[string]]::new()
$lines.Add('<Wix xmlns="http://wixtoolset.org/schemas/v4/wxs"><Fragment><ComponentGroup Id="LicenseFiles">')
$notices = @()
if (Test-Path -LiteralPath licenses -PathType Container) {
    $notices = @(Get-ChildItem -LiteralPath licenses -Recurse -File | Sort-Object FullName)
}
$index = 0
foreach ($notice in $notices) {
    $relative = [System.IO.Path]::GetRelativePath((Resolve-Path -LiteralPath licenses).ProviderPath, $notice.FullName)
    $parent = Split-Path -Path $relative -Parent
    $subdirectory = 'licenses'
    if ($parent) { $subdirectory += '\' + $parent }
    $source = [System.Security.SecurityElement]::Escape($notice.FullName)
    $subdirectory = [System.Security.SecurityElement]::Escape($subdirectory)
    $lines.Add("<Component Id=`"Notice$index`" Directory=`"INSTALLFOLDER`" Subdirectory=`"$subdirectory`"><File Source=`"$source`" KeyPath=`"yes`" /></Component>")
    $index++
}
$lines.Add('</ComponentGroup></Fragment></Wix>')
try {
    [System.IO.File]::WriteAllLines($fragment, $lines, [System.Text.UTF8Encoding]::new($false))
    $wixArch = if ($arch -eq 'x64') { 'x64' } else { 'arm64' }
    & wix build packaging/windows/installer.wxs $fragment -arch $wixArch "-d" "MsiVersion=$msiVersion" "-d" "BinaryDir=$binaryDir" @iconArgs -pdbtype none -o $msi
    if ($LASTEXITCODE -ne 0 -or !(Test-Path -LiteralPath $msi -PathType Leaf)) {
        throw "WiX failed to build $msi"
    }
} finally {
    Remove-Item -LiteralPath $fragment -ErrorAction SilentlyContinue
}
