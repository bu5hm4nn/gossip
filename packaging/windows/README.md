# Windows installers

See the [rebuild instructions](../../docs/REPRODUCIBLE_RELEASES.md#rebuild-and-attest-to-one-platform)
for the tool inventory and WiX license setup. On native Windows x64 or ARM64,
run `cargo package-release --check` from the checkout root, then
`cargo package-release` for that machine's MSI. Install the native Visual Studio
C++ tools and SDK first so Cargo can link its small command launcher. To check
without compiling the launcher, run
`./packaging/windows/build_msi.ps1 -CheckOnly -Architecture x64 -OutputDirectory dist`
(use `arm64` on Windows ARM64).

For the ARM64 MSI, put `clang.exe` from the official
[LLVM 22.1.8 Windows ARM64 release](https://github.com/llvm/llvm-project/releases/tag/llvmorg-22.1.8)
on `PATH`. The archive `clang+llvm-22.1.8-aarch64-pc-windows-msvc.tar.xz`
has SHA-256 `de718c58ebbc5f61d58c17b90457fcf42983bc2c4a4aba3e010d108713bfd7f1`;
keep its `bin` and `lib/clang` directories together. The recipe verifies
the `clang.exe` hash before building.

The underlying `build_msi.ps1` script sets the MSI version and product code
without editing the WiX template.

To install, double-click the MSI or run `msiexec /i path\to\gossip.msi`.
Gossip requires the Microsoft Visual C++ Redistributable for the installer's
architecture: [x64](https://aka.ms/vc14/vc_redist.x64.exe) or
[ARM64](https://aka.ms/vc14/vc_redist.arm64.exe). If the MSI reports a missing
prerequisite, install the redistributable and rerun the MSI. If an older preview
is already installed and Windows reports `VCRUNTIME140.dll` missing, install
the redistributable and launch Gossip again; no MSI reinstall is needed.

To uninstall, use **Settings → Apps → Installed apps**, or run
`msiexec /x path\to\gossip.msi` with the same MSI.

For release verification, see the [installer smoke tests](../RELEASE.md#installer-smoke-tests-run-inside-the-test-machine).
