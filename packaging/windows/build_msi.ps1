param(
    [Parameter(Mandatory)][string]$OutputDirectory,
    [ValidateSet('x64', 'arm64')][string]$Architecture = 'x64',
    [switch]$CheckOnly
)

$rustTarget = if ($Architecture -eq 'arm64') { 'aarch64-pc-windows-msvc' } else { 'x86_64-pc-windows-msvc' }
$vsTarget = if ($Architecture -eq 'arm64') { 'arm64' } else { 'amd64' }
$fileArch = if ($Architecture -eq 'x64') { 'x86_64' } else { 'arm64' }
$peMachine = if ($Architecture -eq 'arm64') { 0xaa64 } else { 0x8664 }

$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
$hostArch = $vsTarget
$requiredArch = if ($Architecture -eq 'arm64') { 'Arm64' } else { 'X64' }
$nativeHost = [Runtime.InteropServices.RuntimeInformation]::OSArchitecture -eq $requiredArch -and
    [Runtime.InteropServices.RuntimeInformation]::ProcessArchitecture -eq $requiredArch
. (Join-Path $PSScriptRoot 'release-toolchain.ps1')

function Enter-ReleaseMsvc {
    $vs = Get-ReleaseVisualStudio $hostArch $Architecture
    Import-Module (Join-Path $vs 'Common7/Tools/Microsoft.VisualStudio.DevShell.dll')
    Enter-VsDevShell -VsInstallPath $vs -SkipAutomaticLocation -DevCmdArguments "-arch=$vsTarget -host_arch=$hostArch -winsdk=10.0.26100.0 -vcvars_ver=14.44" | Out-Null
    $selectedTarget = if ($env:VSCMD_ARG_TGT_ARCH -eq 'x64') { 'amd64' } else { $env:VSCMD_ARG_TGT_ARCH }
    if ($selectedTarget -ne $vsTarget -or $env:VCToolsVersion -notlike '14.44.*' -or ([string]$env:WindowsSDKVersion).TrimEnd('\') -ne '10.0.26100.0') {
        throw "Release builds require the MSVC 14.44 $Architecture toolset and Windows SDK 10.0.26100.0."
    }
    $sdkRoot = $env:WindowsSdkDir
    $sdkVersion = ([string]$env:WindowsSDKVersion).TrimEnd('\')
    foreach ($file in @("Include/$sdkVersion/um/Windows.h", "Lib/$sdkVersion/um/$Architecture/kernel32.lib",
                       "Lib/$sdkVersion/ucrt/$Architecture/ucrt.lib")) {
        if (-not $sdkRoot -or -not (Test-Path -LiteralPath (Join-Path $sdkRoot $file) -PathType Leaf)) {
            throw "Install Windows SDK 10.0.26100.0 headers and $Architecture libraries (missing $file)."
        }
    }
}

function Get-ReleaseClang {
    $clang = Get-Command clang -CommandType Application | Select-Object -First 1
    $digest = (Get-FileHash -Algorithm SHA512 -LiteralPath $clang.Source).Hash.ToLowerInvariant()
    if ($digest -ne '42d093c58309c2387856c7245f8af45bad0fb93fee18e45f533656fd9a210ee758509335a69575aaaae26182a96b39dbc4d82242ac6c4b39a6edd8ac337271db') {
        throw 'Select the official LLVM 22.1.8 Windows ARM64 build on PATH (see packaging/windows/README.md).'
    }
    @{ Version = (& $clang.Source --version); Hash = $digest }
}

$missing = [Collections.Generic.List[string]]::new()
function Test-ReleaseRequirement($name, $guidance, [scriptblock]$probe) {
    try {
        $result = & $probe
        if ($CheckOnly) { Write-Host "[ok] $name" }
        $result
    } catch {
        if (-not $CheckOnly) { throw "$name`: $guidance ($($_.Exception.Message))" }
        $missing.Add("[missing or incompatible] $name`: $guidance")
    }
}

$stage = $null
$originalPath = $env:Path
$originalRustFlags = $env:CARGO_ENCODED_RUSTFLAGS
$originalReleaseFlavor = $env:GOSSIP_RELEASE_FLAVOR
try {
    Test-ReleaseRequirement "Native Windows $Architecture" "Use Windows $Architecture with native PowerShell and Cargo." {
        if (-not $nativeHost) { throw "The release MSI uses native $Architecture tools." }
    }
    if ($CheckOnly) {
        Test-ReleaseRequirement 'Cargo' "Install a native $Architecture Rust toolchain with Cargo." {
            cargo --version | Out-Null
            if ((rustc -vV) -notcontains "host: $rustTarget") { throw 'Non-native Rust bootstrap toolchain' }
        }
    }
    Test-ReleaseRequirement 'Git' 'Install Git and put it on PATH.' { git --version | Out-Null }
    Test-ReleaseRequirement 'Python 3.11+' 'Install Python 3.11 or later and put python on PATH.' { python -c 'import tomllib' }
    Test-ReleaseRequirement 'rustup' 'Install rustup and put it on PATH.' { rustup --version 2>$null | Out-Null }
    Test-ReleaseRequirement 'WiX 7.0.1' 'Install WiX 7.0.1 with a compatible .NET runtime and put wix on PATH.' {
        if ((wix --version) -notmatch '^7\.0\.1(?:\+\S+)?$') { throw 'Incorrect WiX version' }
    }
    Test-ReleaseRequirement 'WiX license' 'Review and accept the WiX terms, then set $env:GOSSIP_WIX_EULA = ''wix7''.' {
        if ($env:GOSSIP_WIX_EULA -cne 'wix7') { throw 'WiX terms not accepted' }
    }
    if ($nativeHost) {
        Test-ReleaseRequirement "MSVC 14.44 ($Architecture) and SDK 10.0.26100.0" 'Install the pinned target tools and SDK in Visual Studio 2022 or 2026.' { Enter-ReleaseMsvc }
    }
    if ($nativeHost -and $Architecture -eq 'arm64') {
        $clang = Test-ReleaseRequirement 'Clang 22.1.8 (Windows ARM64)' 'Select the official Windows ARM64 LLVM 22.1.8 on PATH; see packaging/windows/README.md.' { Get-ReleaseClang }
    }
    if ($CheckOnly) {
        if ($missing.Count) { [Console]::Error.WriteLine(($missing -join "`n")); exit 1 }
        return
    }

    $root = git -C $PSScriptRoot rev-parse --show-toplevel
    Push-Location $root
    $atRoot = $true
    $epoch = $env:SOURCE_DATE_EPOCH
    if (-not $epoch) { $epoch = git show -s --format=%ct HEAD }
    if ($epoch -notmatch '^\d+$') { throw 'Invalid SOURCE_DATE_EPOCH' }
    $fileTime = [DateTimeOffset]::FromUnixTimeSeconds([long]$epoch).UtcDateTime
    $stage = New-Item -ItemType Directory -Path ([IO.Path]::Combine([IO.Path]::GetTempPath(), [Guid]::NewGuid().ToString()))
    $output = (New-Item -ItemType Directory -Path $OutputDirectory -Force).FullName
    $rustBin = python packaging/install-release-rust.py $rustTarget (Join-Path $stage.FullName 'rustup')
    if (-not (Test-Path (Join-Path $rustBin 'rustc.exe'))) { throw 'Verified Rust compiler missing' }
    $env:Path = "$rustBin;$env:Path"
    $inputs = Join-Path $output 'build-inputs.txt'
    @("target=$rustTarget", "msvc=$env:VCToolsVersion", "msvc-host=$hostArch", "windows-sdk=$env:WindowsSDKVersion") | Add-Content $inputs
    foreach ($tool in @('cl.exe', 'link.exe')) {
        $path = (Get-Command $tool -CommandType Application | Select-Object -First 1).Source
        $version = (Get-Item -LiteralPath $path).VersionInfo.FileVersion
        $digest = (Get-FileHash -Algorithm SHA512 -LiteralPath $path).Hash.ToLowerInvariant()
        "$tool version=$version sha512=$digest" | Add-Content $inputs
    }
    if ($Architecture -eq 'arm64') {
        $clang.Version | Add-Content $inputs
        "clang.exe sha512=$($clang.Hash)" | Add-Content $inputs
    }
    & (Join-Path $rustBin 'rustc.exe') -vV | Add-Content $inputs

    # Apply to dependencies as well as Gossip. The paths appear in panic
    # strings and in locations for Cargo-generated bindings, not just in PDBs.
    $cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $env:USERPROFILE '.cargo' }
    $cargoHome = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($cargoHome)
    $checkout = (Get-Item -LiteralPath $root).FullName
    # CARGO_ENCODED_RUSTFLAGS replaces the flags in .cargo/config.toml.
    $env:CARGO_ENCODED_RUSTFLAGS = @(
        '--cfg', 'tokio_unstable',
        "--remap-path-prefix=$checkout=/gossip",
        "--remap-path-prefix=$($checkout.Replace('\', '/'))=/gossip",
        "--remap-path-prefix=$cargoHome=/cargo",
        "--remap-path-prefix=$($cargoHome.Replace('\', '/'))=/cargo"
    ) -join [char]0x1f

    # Use the verified Rust toolchain's LLD on both targets, with fixed
    # parallelism and reproducible PE metadata. We do not ship a PDB.
    $sysroot = & (Join-Path $rustBin 'rustc.exe') --print sysroot
    $lld = Join-Path $sysroot "lib/rustlib/$rustTarget/bin/rust-lld.exe"
    if (-not (Test-Path -LiteralPath $lld -PathType Leaf)) { throw 'Verified Rust linker missing.' }
    "rust-lld.exe sha512=$((Get-FileHash -Algorithm SHA512 -LiteralPath $lld).Hash.ToLowerInvariant())" | Add-Content $inputs
    foreach ($name in @('libcmt.lib', 'msvcrt.lib', 'vcruntime.lib', 'ucrt.lib', 'kernel32.lib')) {
        $library = $env:LIB.Split(';', [StringSplitOptions]::RemoveEmptyEntries) |
            ForEach-Object { Join-Path $_ $name } |
            Where-Object { Test-Path -LiteralPath $_ -PathType Leaf } |
            Select-Object -First 1
        if ($library) {
            "$name sha512=$((Get-FileHash -Algorithm SHA512 -LiteralPath $library).Hash.ToLowerInvariant())" | Add-Content $inputs
        }
    }
    # The pinned Rust compiler emits the same shared panic type descriptor
    # symbol for both targets. /WX rejects a stale entry on compiler upgrades.
    $order = Join-Path $PSScriptRoot 'link-order.txt'
    "link-order.txt sha512=$((Get-FileHash -Algorithm SHA512 -LiteralPath $order).Hash.ToLowerInvariant())" | Add-Content $inputs
    $linkFlags = @('-C', "linker=$lld", '-C', 'linker-flavor=lld-link',
        '-C', 'link-arg=/threads:1', '-C', 'link-arg=/Brepro', '-C', 'link-arg=/DEBUG:NONE',
        '-C', "link-arg=/ORDER:@$order", '-C', 'link-arg=/WX')
    $flavor = (Get-Content packaging/release-flavor -Raw).TrimEnd("`r", "`n")
    if ($flavor -cnotmatch '\A[a-z0-9]+\z') { throw 'Invalid packaging/release-flavor' }
    $env:GOSSIP_RELEASE_FLAVOR = $flavor
    & (Join-Path $rustBin 'cargo.exe') rustc --locked --release -p gossip --bin gossip --features lang-cjk --target $rustTarget --target-dir target -- @linkFlags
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
    foreach ($file in @('gossip.exe', 'gossip.ico')) {
        (Get-Item -LiteralPath (Join-Path $stage.FullName $file)).LastWriteTimeUtc = $fileTime
    }
    $hash = (Get-FileHash -Algorithm SHA512 $binaryPath).Hash.ToLowerInvariant()
    Set-Content -Path (Join-Path $output 'payload.sha512') -Value "$hash  gossip.exe" -Encoding ascii

    $msi = Join-Path $stage.FullName "gossip-$version-$flavor-windows-$fileArch.msi"
    Push-Location $stage.FullName
    try {
        wix build -acceptEula wix7 -arch $Architecture -d "RuntimeArchitecture=$Architecture" -pdbtype none gossip.wxs -o $msi
    } finally {
        Pop-Location
    }
    python (Join-Path $PSScriptRoot 'normalize_msi.py') $msi $epoch
    Move-Item -LiteralPath $msi -Destination $output -Force
} finally {
    if ($atRoot) { Pop-Location }
    $env:Path = $originalPath
    $env:CARGO_ENCODED_RUSTFLAGS = $originalRustFlags
    $env:GOSSIP_RELEASE_FLAVOR = $originalReleaseFlavor
    if ($stage) { Remove-Item -LiteralPath $stage.FullName -Recurse -Force }
}
