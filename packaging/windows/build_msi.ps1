param(
    [Parameter(Mandatory)][string]$OutputDirectory,
    [ValidateSet('x64', 'arm64')][string]$Architecture = 'x64'
)

$rustTarget = if ($Architecture -eq 'arm64') { 'aarch64-pc-windows-msvc' } else { 'x86_64-pc-windows-msvc' }
$vsTarget = if ($Architecture -eq 'arm64') { 'arm64' } else { 'amd64' }
$peMachine = if ($Architecture -eq 'arm64') { 0xaa64 } else { 0x8664 }

$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
if ($env:GOSSIP_WIX_EULA -cne 'wix7') {
    throw 'WiX 7 requires explicit EULA acceptance. See packaging/RELEASE.md.'
}

$root = git -C $PSScriptRoot rev-parse --show-toplevel
$stage = New-Item -ItemType Directory -Path ([IO.Path]::Combine([IO.Path]::GetTempPath(), [Guid]::NewGuid().ToString()))
$output = (New-Item -ItemType Directory -Path $OutputDirectory -Force).FullName
$originalPath = $env:Path
Push-Location $root
try {
    $vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio/Installer/vswhere.exe'
    $vs = & $vswhere -latest -products '*' -version '[17.0,18.0)' -property installationPath
    if (-not $vs) { throw 'Visual Studio 2022 Build Tools are required.' }
    $hostArch = if ($env:PROCESSOR_ARCHITECTURE -eq 'ARM64' -or $env:PROCESSOR_ARCHITEW6432 -eq 'ARM64') { 'arm64' } else { 'amd64' }
    Import-Module (Join-Path $vs 'Common7/Tools/Microsoft.VisualStudio.DevShell.dll')
    Enter-VsDevShell -VsInstallPath $vs -SkipAutomaticLocation -DevCmdArguments "-arch=$vsTarget -host_arch=$hostArch -winsdk=10.0.26100.0 -vcvars_ver=14.44"
    $selectedTarget = if ($env:VSCMD_ARG_TGT_ARCH -eq 'x64') { 'amd64' } else { $env:VSCMD_ARG_TGT_ARCH }
    if ($selectedTarget -ne $vsTarget -or $env:VCToolsVersion -notlike '14.44.*' -or $env:WindowsSDKVersion.TrimEnd('\') -ne '10.0.26100.0') {
        throw "Release builds require the MSVC 14.44 $Architecture toolset and Windows SDK 10.0.26100.0."
    }
    if ($Architecture -eq 'arm64' -and -not (Get-Command clang -ErrorAction SilentlyContinue)) {
        throw 'The ARM64 build requires clang on PATH (used by ring).'
    }
    $rustBin = python packaging/install-release-rust.py $rustTarget (Join-Path $stage.FullName 'rustup')
    if (-not (Test-Path (Join-Path $rustBin 'rustc.exe'))) { throw 'Verified Rust compiler missing' }
    $env:Path = "$rustBin;$env:Path"
    $inputs = Join-Path $output 'build-inputs.txt'
    @("target=$rustTarget", "msvc=$env:VCToolsVersion", "msvc-host=$hostArch", "windows-sdk=$env:WindowsSDKVersion") | Add-Content $inputs
    if ($Architecture -eq 'arm64') { clang --version | Add-Content $inputs }
    & (Join-Path $rustBin 'rustc.exe') -vV | Add-Content $inputs
    & (Join-Path $rustBin 'cargo.exe') build --locked --release -p gossip --features lang-cjk --target $rustTarget --target-dir target
    $binaryPath = "target/$rustTarget/release/gossip.exe"
    $binary = [IO.File]::ReadAllBytes((Join-Path $root $binaryPath))
    $pe = [BitConverter]::ToInt32($binary, 60)
    if ([BitConverter]::ToUInt32($binary, $pe) -ne 0x4550 -or [BitConverter]::ToUInt16($binary, $pe + 4) -ne $peMachine) {
        throw "Built executable is not a $Architecture PE binary."
    }
    $versionLine = Get-Content gossip-bin/Cargo.toml | Where-Object { $_ -match '^version = ' } | Select-Object -First 1
    if ($versionLine -notmatch '^version = "(?<full>(?<core>\d+\.\d+\.\d+)(?:-[0-9A-Za-z.-]+)?)"$') {
        throw 'Cargo package version cannot be mapped to an MSI version.'
    }
    $version = $Matches.full
    $msiVersion = $Matches.core
    if ($version -ne $msiVersion) { $version += '-' + (git rev-parse --short=12 HEAD) }

    # Keep the installer layout, component IDs, and UpgradeCode. Give each
    # architecture and numeric version its own stable ProductCode.
    $recipe = Join-Path $PSScriptRoot 'gossip.0.14.0.wxs'
    [xml]$wxs = Get-Content -LiteralPath $recipe -Raw
    $package = $wxs.Wix.Package
    $upgradeCode = $package.GetAttribute('UpgradeCode')
    $productKey = [Text.Encoding]::UTF8.GetBytes("$upgradeCode/$msiVersion/$Architecture")
    $id = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($productKey)).Substring(0, 32)
    $package.SetAttribute('ProductCode', [Guid]::ParseExact($id, 'N').ToString('B'))
    $package.SetAttribute('Version', $msiVersion)
    if ($Architecture -eq 'arm64') { $package.SetAttribute('InstallerVersion', '500') }
    $package.SummaryInformation.SetAttribute('Description', "Gossip $version $Architecture Installer")
    $wxs.Save((Join-Path $stage.FullName 'gossip.wxs'))
    Copy-Item $binaryPath, packaging/windows/gossip.ico -Destination $stage.FullName
    $hash = (Get-FileHash -Algorithm SHA256 $binaryPath).Hash.ToLowerInvariant()
    Set-Content -Path (Join-Path $output 'payload.sha256') -Value "$hash  gossip.exe" -Encoding ascii

    Push-Location $stage.FullName
    try {
        wix build -acceptEula wix7 -arch $Architecture gossip.wxs -o (Join-Path $output "gossip-$version-windows-$Architecture.msi")
    } finally {
        Pop-Location
    }
} finally {
    Pop-Location
    $env:Path = $originalPath
    Remove-Item -LiteralPath $stage.FullName -Recurse -Force
}
