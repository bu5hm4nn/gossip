# Run inside a disposable Windows test machine from an elevated PowerShell 7.
param(
    [Parameter(Mandatory)][string]$Installer,
    [Parameter(Mandatory)][ValidateSet('arm64', 'x64')][string]$Architecture
)

$ErrorActionPreference = 'Stop'
$msi = (Get-Item -LiteralPath $Installer).FullName
if ([IO.Path]::GetExtension($msi) -ne '.msi' -or -not (Test-Path -LiteralPath $msi -PathType Leaf)) {
    throw 'Expected an MSI file.'
}
$principal = [Security.Principal.WindowsPrincipal]::new([Security.Principal.WindowsIdentity]::GetCurrent())
if (-not $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
    throw 'Run this test from an elevated PowerShell.'
}
if ($Architecture -eq 'arm64' -and [Runtime.InteropServices.RuntimeInformation]::OSArchitecture -ne 'Arm64') {
    throw 'The ARM64 MSI requires an ARM64 test machine.'
}
foreach ($hive in @('HKLM:', 'HKCU:')) {
    foreach ($key in @('SOFTWARE/Microsoft/Windows/CurrentVersion/Uninstall/*',
                       'SOFTWARE/WOW6432Node/Microsoft/Windows/CurrentVersion/Uninstall/*')) {
        if (Get-ItemProperty -Path "$hive/$key" -ErrorAction SilentlyContinue | Where-Object DisplayName -eq 'Gossip') {
            throw 'Refusing to test on a machine with an existing Gossip installation.'
        }
    }
}

$work = (New-Item -ItemType Directory -Path (Join-Path $env:TEMP ('gossip-install-test-' + [guid]::NewGuid()))).FullName
$destination = Join-Path $work 'Installed Gossip'
$exe = Join-Path $destination 'gossip.exe'
$envBefore = @($env:GOSSIP_DIR, $env:GOSSIP_PROFILE)
$needsUninstall = $false
try {
    Write-Host "Installer smoke test logs: $work"
    $needsUninstall = $true
    $install = Start-Process msiexec.exe -Wait -PassThru -ArgumentList ('/i "{0}" /qn /norestart /l*v "{1}" INSTALLDIR="{2}"' -f $msi, (Join-Path $work 'install.log'), $destination)
    if ($install.ExitCode -ne 0) { throw "MSI installation returned $($install.ExitCode)." }
    $pe = [IO.File]::ReadAllBytes($exe)
    $header = [BitConverter]::ToInt32($pe, 60)
    $expected = if ($Architecture -eq 'arm64') { 0xaa64 } else { 0x8664 }
    if ([BitConverter]::ToUInt32($pe, $header) -ne 0x4550 -or
        [BitConverter]::ToUInt16($pe, $header + 4) -ne $expected) {
        throw "The installed executable is not a Windows $Architecture PE."
    }
    $env:GOSSIP_DIR = (New-Item -ItemType Directory -Path (Join-Path $work 'profile')).FullName
    $env:GOSSIP_PROFILE = 'installer-test'
    $stdout = Join-Path $work 'stdout.log'
    $app = Start-Process $exe -ArgumentList 'help' -RedirectStandardOutput $stdout `
        -RedirectStandardError (Join-Path $work 'stderr.log') -PassThru
    if (-not $app.WaitForExit(30000)) {
        $app.Kill()
        $app.WaitForExit()
        throw 'The installed executable did not exit within 30 seconds.'
    }
    if ($app.ExitCode -ne 0 -or -not (Select-String -LiteralPath $stdout -SimpleMatch 'Usage:   gossip ' -Quiet)) {
        throw 'The installed executable did not print its help output successfully.'
    }
} finally {
    $env:GOSSIP_DIR, $env:GOSSIP_PROFILE = $envBefore
    if ($needsUninstall) {
        $uninstall = Start-Process msiexec.exe -Wait -PassThru -ArgumentList ('/x "{0}" /qn /norestart /l*v "{1}"' -f $msi, (Join-Path $work 'uninstall.log'))
        if ($uninstall.ExitCode -ne 0 -or (Test-Path -LiteralPath $exe)) {
            throw "MSI uninstall check failed (exit $($uninstall.ExitCode)); see $work."
        }
    }
}
Write-Host 'PASS: Windows install, headless startup, and uninstall'
