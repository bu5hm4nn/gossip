# Run only on the disposable Windows ARM64 runner.
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
. (Join-Path $PSScriptRoot 'release-toolchain.ps1')

$hostArch = [Runtime.InteropServices.RuntimeInformation]::OSArchitecture
if ($hostArch -ne 'Arm64') { throw 'Expected an ARM64 Windows runner.' }
$vs = Get-ReleaseVisualStudio
$targets = @(Get-ReleaseMsvcTargets $vs arm64)
Write-Host "MSVC 14.44 targets already present in ${vs}: $($targets -join ', ')"
if ('arm64' -notin $targets) { throw 'The runner is missing the expected native MSVC 14.44 ARM64 tools.' }
if ('x64' -notin $targets) {
    $installer = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio/Installer/setup.exe'
    $component = 'Microsoft.VisualStudio.Component.VC.14.44.17.14.x86.x64'
    $process = Start-Process -FilePath $installer -ArgumentList @(
        'modify', '--installPath', ('"{0}"' -f $vs), '--add', $component,
        '--quiet', '--norestart'
    ) -Wait -PassThru
    if ($process.ExitCode -notin @(0, 3010)) {
        throw "Visual Studio Installer could not add $component (exit $($process.ExitCode))."
    }
    if ('x64' -notin @(Get-ReleaseMsvcTargets $vs arm64)) {
        throw "MSVC 14.44 native ARM64-hosted x64 tools or libraries are missing after installing $component."
    }
    Write-Host "MSVC 14.44 x64 cross-tools verified after adding $component."
}
