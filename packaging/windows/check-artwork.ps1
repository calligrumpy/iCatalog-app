param([string]$BinaryDir, [string]$Target, [switch]$Installer)
$ErrorActionPreference = 'Stop'
# Older recovery tags predate the executable checksum.
$verifyExecutable = Test-Path -LiteralPath 'crates/icatalog-media/examples/desktop_icons/main.rs'
if (!$verifyExecutable -and !$Installer) { return }
$stamp = Join-Path $BinaryDir 'icons/icatalog-ui.sha256'
$source = Join-Path $BinaryDir 'icons/app-icon.svg'
$ui = Join-Path $BinaryDir 'icatalog-ui.exe'
if (!(Test-Path -LiteralPath $source -PathType Leaf) -or
    (Get-FileHash -LiteralPath $source).Hash -ne (Get-FileHash -LiteralPath 'packaging/icons/app-icon.svg').Hash -or
    ($verifyExecutable -and (!(Test-Path -LiteralPath $stamp -PathType Leaf) -or
        (Get-Content -LiteralPath $stamp -Raw) -ne ('sha256:' + (Get-FileHash -LiteralPath $ui).Hash)))) {
    throw "Missing or stale desktop artwork or executable. Run task release:build -- --target $Target first."
}
