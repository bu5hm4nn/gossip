param(
    [Parameter(Mandatory)][string]$OutputDirectory,
    [ValidateSet('x64', 'arm64')][string]$Architecture = 'x64'
)

$rustTarget = if ($Architecture -eq 'arm64') { 'aarch64-pc-windows-msvc' } else { 'x86_64-pc-windows-msvc' }
$vsTarget = if ($Architecture -eq 'arm64') { 'arm64' } else { 'amd64' }
$fileArch = if ($Architecture -eq 'x64') { 'x86_64' } else { 'arm64' }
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
$originalRustFlags = $env:CARGO_ENCODED_RUSTFLAGS
Push-Location $root
try {
    $epoch = $env:SOURCE_DATE_EPOCH
    if (-not $epoch) { $epoch = git show -s --format=%ct HEAD }
    if ($epoch -notmatch '^\d+$') { throw 'Invalid SOURCE_DATE_EPOCH' }
    $fileTime = [DateTimeOffset]::FromUnixTimeSeconds([long]$epoch).UtcDateTime
    . (Join-Path $PSScriptRoot 'release-toolchain.ps1')
    $vs = Get-ReleaseVisualStudio
    $hostArch = if ([Runtime.InteropServices.RuntimeInformation]::OSArchitecture -eq 'Arm64') { 'arm64' } else { 'amd64' }
    $rustHost = if ($hostArch -eq 'arm64') { 'aarch64-pc-windows-msvc' } else { 'x86_64-pc-windows-msvc' }
    Import-Module (Join-Path $vs 'Common7/Tools/Microsoft.VisualStudio.DevShell.dll')
    Enter-VsDevShell -VsInstallPath $vs -SkipAutomaticLocation -DevCmdArguments "-arch=$vsTarget -host_arch=$hostArch -winsdk=10.0.26100.0 -vcvars_ver=14.44"
    $selectedTarget = if ($env:VSCMD_ARG_TGT_ARCH -eq 'x64') { 'amd64' } else { $env:VSCMD_ARG_TGT_ARCH }
    if ($selectedTarget -ne $vsTarget -or $env:VCToolsVersion -notlike '14.44.*' -or $env:WindowsSDKVersion.TrimEnd('\') -ne '10.0.26100.0') {
        throw "Release builds require the MSVC 14.44 $Architecture toolset and Windows SDK 10.0.26100.0."
    }
    if ($Architecture -eq 'arm64' -and -not (Get-Command clang -ErrorAction SilentlyContinue)) {
        throw 'The ARM64 build requires clang on PATH (used by ring).'
    }
    $rustBin = python packaging/install-release-rust.py $rustHost (Join-Path $stage.FullName 'rustup') --extra-std $rustTarget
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
        $clang = (Get-Command clang -CommandType Application | Select-Object -First 1).Source
        & $clang --version | Add-Content $inputs
        "clang.exe sha512=$((Get-FileHash -Algorithm SHA512 -LiteralPath $clang).Hash.ToLowerInvariant())" | Add-Content $inputs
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
    $lld = Join-Path $sysroot "lib/rustlib/$rustHost/bin/rust-lld.exe"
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
    $linkFlags = @('-C', "linker=$lld", '-C', 'linker-flavor=lld-link',
        '-C', 'link-arg=/threads:1', '-C', 'link-arg=/Brepro', '-C', 'link-arg=/DEBUG:NONE')
    if ($Architecture -eq 'x64') {
        # Stabilize the position of Rust's shared panic type descriptor. /WX
        # rejects a stale order-file symbol when the pinned Rust changes.
        $order = Join-Path $PSScriptRoot 'x64-link-order.txt'
        "x64-link-order.txt sha512=$((Get-FileHash -Algorithm SHA512 -LiteralPath $order).Hash.ToLowerInvariant())" | Add-Content $inputs
        $linkFlags += '-C', "link-arg=/ORDER:@$order", '-C', 'link-arg=/WX'
    }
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
    $flavor = (Get-Content packaging/release-flavor -Raw).TrimEnd("`r", "`n")
    if ($flavor -cnotmatch '\A[a-z0-9]+\z') { throw 'Invalid packaging/release-flavor' }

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
        wix build -acceptEula wix7 -arch $Architecture -pdbtype none gossip.wxs -o $msi
    } finally {
        Pop-Location
    }
    python (Join-Path $PSScriptRoot 'normalize_msi.py') $msi $epoch
    Move-Item -LiteralPath $msi -Destination $output -Force
} finally {
    Pop-Location
    $env:Path = $originalPath
    $env:CARGO_ENCODED_RUSTFLAGS = $originalRustFlags
    Remove-Item -LiteralPath $stage.FullName -Recurse -Force
}
