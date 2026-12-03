param([Parameter(Mandatory)][string]$OutputDirectory)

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
    Enter-VsDevShell -VsInstallPath $vs -SkipAutomaticLocation -DevCmdArguments "-arch=amd64 -host_arch=$hostArch -winsdk=10.0.26100.0 -vcvars_ver=14.44"
    if ($env:VSCMD_ARG_TGT_ARCH -notin @('x64', 'amd64') -or $env:VCToolsVersion -notlike '14.44.*' -or $env:WindowsSDKVersion.TrimEnd('\') -ne '10.0.26100.0') {
        throw 'Release builds require the MSVC 14.44 x64 toolset and Windows SDK 10.0.26100.0.'
    }
    $rustBin = python packaging/install-release-rust.py x86_64-pc-windows-msvc (Join-Path $stage.FullName 'rustup')
    $env:Path = "$rustBin;$env:Path"
    $inputs = Join-Path $output 'build-inputs.txt'
    @("msvc=$env:VCToolsVersion", "msvc-host=$hostArch", "windows-sdk=$env:WindowsSDKVersion") | Add-Content $inputs
    rustc -vV | Add-Content $inputs
    cargo build --locked --release -p gossip --features lang-cjk
    $versionLine = Get-Content gossip-bin/Cargo.toml | Where-Object { $_ -match '^version = ' } | Select-Object -First 1
    if ($versionLine -notmatch '^version = "(?<full>(?<core>\d+\.\d+\.\d+)(?:-[0-9A-Za-z.-]+)?)"$') {
        throw 'Cargo package version cannot be mapped to an MSI version.'
    }
    $version = $Matches.full
    $msiVersion = $Matches.core
    if ($version -ne $msiVersion) { $version += '-' + (git rev-parse --short=12 HEAD) }

    # Keep the existing installer layout, component IDs, and UpgradeCode. Give
    # each numeric version a stable ProductCode, not a random GUID on every run.
    $recipe = Join-Path $PSScriptRoot 'gossip.0.14.0.wxs'
    [xml]$wxs = Get-Content -LiteralPath $recipe -Raw
    $package = $wxs.Wix.Package
    $upgradeCode = $package.GetAttribute('UpgradeCode')
    $productKey = [Text.Encoding]::UTF8.GetBytes("$upgradeCode/$msiVersion")
    $id = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($productKey)).Substring(0, 32)
    $package.SetAttribute('ProductCode', [Guid]::ParseExact($id, 'N').ToString('B'))
    $package.SetAttribute('Version', $msiVersion)
    $package.SummaryInformation.SetAttribute('Description', "Gossip $version Installer")
    $wxs.Save((Join-Path $stage.FullName 'gossip.wxs'))
    Copy-Item target/release/gossip.exe, packaging/windows/gossip.ico -Destination $stage.FullName
    $hash = (Get-FileHash -Algorithm SHA256 target/release/gossip.exe).Hash.ToLowerInvariant()
    Set-Content -Path (Join-Path $output 'payload.sha256') -Value "$hash  gossip.exe" -Encoding ascii

    Push-Location $stage.FullName
    try {
        wix build -acceptEula wix7 -arch x64 gossip.wxs -o (Join-Path $output "gossip-$version-x86_64.msi")
    } finally {
        Pop-Location
    }
} finally {
    Pop-Location
    $env:Path = $originalPath
    Remove-Item -LiteralPath $stage.FullName -Recurse -Force
}
