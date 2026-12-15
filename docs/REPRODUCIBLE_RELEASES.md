# Reproducible Gossip releases on GitHub Actions

[Package Gossip](../.github/workflows/build.yml) runs the same `cargo package-release` command for PR previews and release candidates that independent builders use locally. PR previews run only when requested by label. Manual runs build each installer once on GitHub. The independent comparison is between GitHub's candidates and a clean local rebuild. For a release candidate, dispatch from the default branch with an existing fork release tag; leave the tag blank for a rehearsal. The workflow only uploads artifacts. See the [packaging runbook](../packaging/RELEASE.md) for local signing and manual publication. A successful GitHub run is not proof of reproducibility.

The separate [CI workflow](../.github/workflows/ci.yml) runs Linux Clippy when a PR is opened or reopened and whenever new commits are pushed to it. The `ci:macos` and `ci:windows` labels opt in to Clippy on those platforms; the `build:*` labels request actual packages.

## What is compared

| Target | Recipe and selected build inputs | What the local rebuild must match |
| --- | --- | --- |
| Debian amd64 | [Docker recipe](../packaging/debian/Dockerfile) with an image digest, Debian package snapshots, checksum-pinned `cargo-deb`, Rust 1.100.1, and locked Cargo dependencies. Compile offline from a `git archive` of the selected commit, using fixed container paths. Compress the package with single-threaded `xz` from the pinned Debian snapshot. | The complete `.deb` must match byte for byte. |
| Apple Silicon and Intel macOS | [DMG recipe](../packaging/macos/build_macos.sh) with Rust 1.100.1 and a pinned Xcode/SDK. One Apple Silicon runner builds both architectures sequentially. The Intel DMG is cross-built; Intel runtime behavior is untested. | Both the app receipt (paths, permissions, and file hashes) and the whole pre-signing `.dmg` must match per architecture. The [disk-image recipe](../packaging/macos/create_dmg.sh) pins xorriso 1.5.8.pl02, normalizes filesystem timestamps and the volume serial, and replaces `hdiutil`'s random UDIF segment ID with a content-derived one. |
| Windows x64 and ARM64 | [MSI recipe](../packaging/windows/build_msi.ps1) with Rust 1.100.1, WiX 7.0.1, MSVC 14.44, and SDK 10.0.26100.0. ARM64 also needs `clang`. Separate x64 and ARM64 Windows runners each build a native MSI. | Both the executable SHA-512 receipt and the complete unsigned MSI must match for each architecture. |

The job records build inputs and uses the source commit timestamp as `SOURCE_DATE_EPOCH`. It uploads unsigned candidates and SHA-512 checksums; a local mismatch blocks signing. If hashes diverge, look for embedded paths, timestamps, toolchain drift, or package metadata before considering a release. The [Windows recipe](../packaging/windows/build_msi.ps1) remaps checkout and Cargo paths, links the executable deterministically without a PDB reference, and normalizes timestamps and the package code in the unsigned MSI. It records MSVC compiler and linker versions and SHA-512 digests, plus the Clang version and digest for ARM64. Both architectures use single-threaded LLD from the verified Rust toolchain and record its hash and hashes of selected runtime libraries. Both targets use the same [one-symbol order file](../packaging/windows/link-order.txt) to stabilize the placement of Rust's panic type descriptor. LLD warnings are fatal so a missing symbol cannot silently disable this fix; revalidate the order file on both targets when updating Rust. Match those inputs to the hosted build receipt before comparing outputs. Compare packages before platform signing or notarization. A runner label is not an immutable image.

## Independent verification

[Bitcoin Core's Guix build script](https://github.com/bitcoin/bitcoin/blob/19209e520634ea5e55757895229fe2881105b71e/contrib/guix/guix-build) builds in a Guix environment and maps the checkout to `/bitcoin` rather than exposing the builder's host checkout path. Its [release process](https://github.com/bitcoin/bitcoin/blob/19209e520634ea5e55757895229fe2881105b71e/doc/release-process.md) separates non-codesigned rebuilds from attaching detached Windows and macOS platform signatures. Its public [`guix.sigs`](https://github.com/bitcoin-core/guix.sigs) repository records each builder's signed checksums for both stages, including the final distributed files.

For Gossip, the first milestone is byte-identical pre-signing payloads from the same public recipes on independent machines. Keep per-builder signatures separate from the maintainer's final installer checksum signature. A final installer does not count as independently reproduced until it also matches byte for byte. Do not compare the ZIP wrappers created by Actions.

### Rebuild and attest to one platform

From the root of a fresh checkout of the verified release tag, run:

```sh
cargo package-release --check
cargo package-release --compare /path/to/release-candidates
```

Omit `--compare` to just build. The default is one installer for the native
OS and architecture. Use `--target macos-x86_64` on Apple Silicon for the
Intel DMG. On Windows, use the native host that matches the MSI architecture.
`--pkg` can specify `deb`, `dmg`, or `msi` explicitly. The default output is
`dist/<pkg>-<os>-<arch>/`; use `--out` to select an empty directory. The command
prints the source commit and installer SHA-512 and writes `SHA512SUMS.txt`.
It does not install host tools, manage VMs, or sign anything.

#### Prerequisites checked before building

All targets need Cargo to run the command and Git to verify the checkout.
The bootstrap Cargo toolchain is not used to compile Gossip. If Cargo
cannot start yet, check directly from the checkout: `bash packaging/debian/deb.sh --check`,
`bash packaging/macos/build_macos.sh --check`, or the [Windows preflight command](../packaging/windows/README.md). Each marks available tools `[ok]` and gives installation guidance only for missing or incompatible requirements.

| Package and target | Build host and tools |
| --- | --- |
| `deb` / `linux-x86_64` | amd64 Linux, Bash, Coreutils, a native C toolchain to link the Cargo launcher (Debian: `build-essential`), and a running amd64 Linux Docker engine with Buildx. Build dependencies are provided by the digest-pinned container and Debian snapshot. |
| `dmg` / `macos-arm64` or `macos-x86_64` | Apple Silicon macOS, Bash, Python 3.11+, rustup, and Xcode 26.3 (17C529) with macOS SDK 26.2 and first-launch setup complete. Set `DEVELOPER_DIR` if the pinned Xcode isn't selected. The recipe builds checksum-verified xorriso with Xcode's Clang and make; no separate xorriso installation is needed. |
| `msi` / `windows-arm64` or `windows-x86_64` | Native Windows matching the target (x64 for `windows-x86_64`, ARM64 for `windows-arm64`), native Cargo and PowerShell 7, Python 3.11+, rustup, Visual Studio 2022 or 2026 with MSVC 14.44 for the target, Windows SDK 10.0.26100.0, and WiX 7.0.1 (with a compatible .NET runtime). ARM64 also needs the official LLVM Clang 22.1.8 Windows ARM64 build. See the [Windows setup](../packaging/windows/README.md). |

On Windows, x64 users can reproduce the x64 MSI without ARM64 tools. An x64
build under Windows ARM emulation does not use the release host configuration.
Intel Mac builds use the ARM64 host toolchain, without Rosetta.

1. Verify the release tag and check it out into a fresh checkout.
2. Run `cargo package-release` for your target. It sets the build commit and source timestamp and invokes the same underlying recipes as CI.
3. Obtain `release-source.txt`, receipts, and build inputs from the `release-candidates` Actions artifact. Confirm the tag and commit match your checkout. Match the candidate toolchain inputs and compare your complete unsigned installer with its entry in `SHA512SUMS.txt`. The macOS and Windows payload receipts cover the app bundle and executable respectively, not the installer; check both. Never use a macOS smoke build with an alternate SDK as release evidence.
4. For example, on macOS create and sign the attestation below. Use `linux`, `macos-intel`, `windows` (x64), or `windows-arm64` instead for those targets. The helper rejects a different source commit or nonmatching receipt; it cannot prove you actually compiled it. Submit the statement, detached signature and your public key fingerprint through the release's announced attestation channel once one is available. Each builder submits and signs their own record.

```sh
python3 packaging/attest-build.py "$(git rev-parse HEAD)" macos \
  dist/dmg-macos-arm64/payload.sha512 /path/to/release-candidates macos-attestation.txt
gpg --digest-algo SHA512 --armor --detach-sign macos-attestation.txt
```

Another reviewer can verify the detached signature and compare the statement's commit, scope, and receipt with their own build. Verify the signing key fingerprint independently; a matching signature alone does not establish the builder's identity.

### Draft an unsigned Nostr attestation

The [Nostr build attestation guide](BUILD_ATTESTATIONS.md) explains how to draft,
mine, sign, and publish a claim for the executable you built. That workflow is
separate from the installer comparison and GPG receipt above.

## Toolchain trust boundary

Use the official prebuilt Rust release as a trusted input; we do not plan to bootstrap Rust itself. The [Rust 1.100.1 release manifest](https://static.rust-lang.org/dist/channel-rust-1.100.1.toml) has SHA-256 `5b7037aed7436905b9c8ebc5af92554df9e045408a294a8f08f216ff7687d273` and lists the archive hashes for `rustc`, Cargo, and `rust-std` on each target. Verify the archives against that manifest when provisioning release toolchains. Matching `rustc --version` alone is not enough: use the same official distribution locally and in CI, rather than mixing in Homebrew-built Rust. Verify the native SDK and linker separately.

[`install-release-rust.py`](../packaging/install-release-rust.py) checks the pinned manifest and the compiler, Cargo, and host standard library archives (plus the target standard library for cross-builds) before provisioning rustup from a temporary local mirror. All three packaging recipes use this helper. Reproducible platform-signed installers and a public location for collecting builder attestations are follow-up milestones.

Signing credentials never enter the build jobs. The current recipe emits `payload.sha512` and `SHA512SUMS.txt`; older SHA-256 receipts are not interchangeable. Final signed or notarized artifacts need their own checksums; matching pre-signing inputs does not imply matching signatures or signed installer bytes. The draft must be reviewed before manual publication.

## Remaining release checks

- Reproduce and smoke-test all five installers from the exact release tag before publishing. AppImage and Flatpak are outside the automated comparison gate.
- When a release changes video playback, smoke-test playback and confirm it stops when leaving the feed. If the change is intended to remove native media dependencies, check the target-specific dependency graph as well as the packaged app; `otool -L` alone cannot detect static linkage.
- For native pre-signing comparisons outside Actions, pin and verify the linker/SDK as well as Rust, and normalize embedded checkout paths as needed. The Windows runner image is recorded, not pinned by digest.

Reproducible binaries do not imply identical playback environments. Record OS and webview runtime versions in smoke-test results. WKWebView comes from macOS; WebView2 and WebKitGTK have separate update and dependency paths.
