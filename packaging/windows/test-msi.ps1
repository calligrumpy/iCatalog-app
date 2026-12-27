$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

$version = (Select-String -Path crates/icatalog-cli/Cargo.toml -Pattern '^version = "([^"]+)"$').Matches[0].Groups[1].Value
$arch = if ($env:RUST_TARGET -eq 'aarch64-pc-windows-msvc') { 'arm64' } else { 'x64' }
$expectedAssets = @("icatalog-$version-windows-$arch.msi", "icatalog-$version-windows-$arch.zip")
$actualAssets = @(Get-ChildItem -LiteralPath 'target/release-assets' -File | ForEach-Object Name)
if (@($actualAssets | Where-Object { $_ -notin $expectedAssets }).Count -ne 0 -or
    @($expectedAssets | Where-Object { $_ -notin $actualAssets }).Count -ne 0) {
    throw "Windows release assets differ from the expected MSI and ZIP: $($actualAssets -join ', ')."
}
$sourceMsi = (Resolve-Path -LiteralPath "target/release-assets/icatalog-$version-windows-$arch.msi").ProviderPath
$msi = Join-Path $env:RUNNER_TEMP "icatalog-$version-windows-$arch-isolated.msi"
Copy-Item -LiteralPath $sourceMsi -Destination $msi
$installer = New-Object -ComObject WindowsInstaller.Installer
$template = [string]$installer.SummaryInformation($msi, 0).Property(7)
$expectedPlatform = if ($arch -eq 'arm64') { 'Arm64' } else { 'x64' }
if (!$template.StartsWith("$expectedPlatform;", [System.StringComparison]::OrdinalIgnoreCase)) {
    throw "MSI targets $template, expected $expectedPlatform."
}
$installed = Join-Path $env:LOCALAPPDATA 'Programs\iCatalog'
$cli = Join-Path $installed 'icatalog.exe'
$ui = Join-Path $installed 'icatalog-ui.exe'
$log = Join-Path $env:RUNNER_TEMP 'icatalog-msi.log'
$catalogue = Join-Path $env:RUNNER_TEMP 'icatalog-msi-smoke.icatalog'
$portable = Join-Path $env:RUNNER_TEMP 'iCatalog portable with spaces'
Expand-Archive -LiteralPath "target/release-assets/icatalog-$version-windows-$arch.zip" -DestinationPath $portable
$portableHelper = Join-Path $portable 'associate.ps1'
$rcMsi = $null
if ($version -notmatch '-') {
    $rcVersion = "$version-rc.1"
    $rcOutput = Join-Path $env:RUNNER_TEMP 'icatalog-rc-installer'
    $env:ICATALOG_RELEASE_OUTPUT_DIR = $rcOutput
    try {
        & "$PSScriptRoot/build-msi.ps1" -Target $env:RUST_TARGET -InstallerVersion $rcVersion
    } finally {
        Remove-Item Env:ICATALOG_RELEASE_OUTPUT_DIR -ErrorAction SilentlyContinue
    }
    $rcMsi = Join-Path $rcOutput "icatalog-$rcVersion-windows-$arch.msi"
}
$classes = [Microsoft.Win32.Registry]::CurrentUser.CreateSubKey('Software\Classes')
$extension = $classes.CreateSubKey('.icatalog')
$defaultBefore = $extension.GetValue('', $null)
$extension.Close()
$classes.Close()

function Invoke-Msi([string]$arguments) {
    $process = Start-Process -FilePath msiexec.exe -ArgumentList $arguments -Wait -PassThru
    if ($process.ExitCode -ne 0) {
        Get-Content -LiteralPath $log -Tail 80 -ErrorAction SilentlyContinue | Write-Output
        throw "msiexec exited with code $($process.ExitCode)"
    }
}

try {
    if ($rcMsi) {
        Invoke-Msi "/i `"$rcMsi`" /qn /norestart /L*v `"$log`""
        & $cli init $catalogue
        if ($LASTEXITCODE -ne 0) { throw 'RC failed to create the upgrade test catalogue.' }
    }
    Invoke-Msi "/i `"$msi`" /qn /norestart /L*v `"$log`""
    if ($rcMsi) {
        $downgrade = Start-Process -FilePath msiexec.exe -ArgumentList "/i `"$rcMsi`" /qn /norestart /L*v `"$log`"" -Wait -PassThru
        if ($downgrade.ExitCode -ne 1603 -or
            !(Select-String -LiteralPath $log -SimpleMatch 'A newer version of iCatalog is already installed.' -Quiet)) {
            throw "Expected MSI downgrade rejection, got exit code $($downgrade.ExitCode)."
        }
    }
    if (!(Test-Path -LiteralPath $cli -PathType Leaf) -or !(Test-Path -LiteralPath $ui -PathType Leaf)) {
        throw 'MSI did not install both binaries.'
    }
    # Recovery builds can package older tags that predate the executable icon.
    if (Test-Path -LiteralPath 'crates/icatalog-ui/app.rc') {
        foreach ($exe in @($ui, (Join-Path $portable 'icatalog-ui.exe'))) {
            $icon = [System.Drawing.Icon]::ExtractAssociatedIcon($exe)
            if ($null -eq $icon) { throw "Missing application icon in $exe" }
            $icon.Dispose()
        }
    }
    $installedVersion = & $cli --version
    if ($LASTEXITCODE -ne 0 -or $installedVersion -cne "icatalog $version") { throw 'Installed CLI version is incorrect.' }
    if (!$rcMsi) {
        & $cli init $catalogue
        if ($LASTEXITCODE -ne 0) { throw 'Installed CLI failed to create a catalogue.' }
    }
    & $cli open $catalogue
    if ($LASTEXITCODE -ne 0) { throw 'Installed CLI failed to reopen a catalogue.' }
    $menu = Join-Path $env:APPDATA 'Microsoft\Windows\Start Menu\Programs\iCatalog\iCatalog.lnk'
    if (!(Test-Path -LiteralPath $menu -PathType Leaf)) { throw 'Missing Start menu shortcut.' }
    $shell = New-Object -ComObject Shell.Application
    $menuFolder = $shell.NameSpace((Split-Path -Path $menu -Parent))
    $menuItem = $menuFolder.ParseName((Split-Path -Path $menu -Leaf))
    if ([string]$menuItem.ExtendedProperty('System.AppUserModel.ID') -cne 'iCatalog.Desktop') {
        throw 'Start menu shortcut is missing the notification AppUserModelID.'
    }
    $classes = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('Software\Classes')
    try {
        $open = $classes.OpenSubKey('iCatalog.MSI.Catalogue\shell\open\command')
        if ($null -eq $open) { throw 'Missing catalogue open command.' }
        try {
            if ($open.GetValue('') -cne ('"{0}" "%1"' -f $ui)) { throw 'Incorrect catalogue open command.' }
        } finally { $open.Close() }
        $extension = $classes.OpenSubKey('.icatalog')
        try {
            if ($extension.GetValue('', $null) -cne $defaultBefore) { throw 'MSI changed the default catalogue handler.' }
        } finally { $extension.Close() }
    } finally { $classes.Close() }
    & $portableHelper Register
} finally {
    Invoke-Msi "/x `"$msi`" /qn /norestart /L*v `"$log`""
}
if (Test-Path -LiteralPath $cli -PathType Leaf) { throw 'Uninstall left the CLI behind.' }
$classes = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('Software\Classes')
try {
    if ($null -ne $classes.OpenSubKey('iCatalog.MSI.Catalogue')) { throw 'Uninstall left the ProgID behind.' }
    $portableOpen = $classes.OpenSubKey('iCatalog.Catalogue\shell\open\command')
    if ($null -eq $portableOpen) { throw 'MSI uninstall removed portable registration.' }
    try {
        $portableExe = Join-Path $portable 'icatalog-ui.exe'
        if ($portableOpen.GetValue('') -cne ('"{0}" "%1"' -f $portableExe)) { throw 'Portable open command changed.' }
    } finally { $portableOpen.Close() }
    $openWith = $classes.OpenSubKey('.icatalog\OpenWithProgids')
    if ($null -eq $openWith -or $openWith.GetValueNames() -cnotcontains 'iCatalog.Catalogue') { throw 'Portable Open with registration was removed.' }
    $openWith.Close()
} finally { $classes.Close() }
$software = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('Software')
try {
    $registered = $software.OpenSubKey('RegisteredApplications')
    if ($null -eq $registered -or $registered.GetValue('iCatalog') -cne 'Software\iCatalog\Capabilities') { throw 'Portable Default Apps registration was removed.' }
    $registered.Close()
} finally { $software.Close() }
& $portableHelper Unregister
Invoke-Msi "/i `"$msi`" /qn /norestart /L*v `"$log`""
try {
    & $portableHelper Register
    & $portableHelper Unregister
    $classes = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('Software\Classes')
    try {
        if ($null -eq $classes.OpenSubKey('iCatalog.MSI.Catalogue')) { throw 'Portable unregister removed MSI registration.' }
        $openWith = $classes.OpenSubKey('.icatalog\OpenWithProgids')
        if ($null -eq $openWith -or $openWith.GetValueNames() -cnotcontains 'iCatalog.MSI.Catalogue') { throw 'Portable unregister removed MSI Open with entry.' }
        $openWith.Close()
    } finally { $classes.Close() }
    $software = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('Software')
    try {
        $registered = $software.OpenSubKey('RegisteredApplications')
        if ($null -eq $registered -or $registered.GetValue('iCatalog (installed)') -cne 'Software\iCatalog\MSI\Capabilities') { throw 'Portable unregister removed MSI Default Apps entry.' }
        $registered.Close()
    } finally { $software.Close() }
} finally {
    Invoke-Msi "/x `"$msi`" /qn /norestart /L*v `"$log`""
}
