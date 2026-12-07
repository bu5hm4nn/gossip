# RELEASE

## GitHub Actions

[Package Gossip](../.github/workflows/build.yml) builds Debian amd64, separate Apple Silicon and Intel DMGs, and separate Windows x64 and ARM64 MSIs. Both macOS packages build sequentially on one Apple Silicon runner. The Intel DMG is cross-built; runtime behavior is untested on Intel hardware. These recipes are being brought up independently of the WebKit video branch. Installer names use `gossip-<Cargo version>-<flavor>-<os>-<arch>.<ext>` (`linux`, `macos`, or `windows`; `arm64` or `x86_64`). The fork identifier (`bu5hm4nn`) comes from [`packaging/release-flavor`](release-flavor), not the branch name. It labels downloads without changing the installed application identity. Branch names and commit IDs stay out of filenames. Use the CI artifact's `build-inputs.txt` to identify the source commit. It does not sign, notarize, or publish packages.

- **PR preview:** Create the `build:linux`, `build:macos` (both architectures), and `build:windows` (both architectures) repository labels. Add one to a PR to build that package with read-only permissions. Results are temporary Actions artifacts. Remove and re-add the label to rebuild after a push.
- **Rehearsal:** In Actions → **Package Gossip** → **Run workflow**, select a branch and leave the tag blank. GitHub requires the workflow to exist on the default branch before you can dispatch it.
- **Release candidates:** Merge the release changes into the default branch. Tag its tip `vMAJOR.MINOR.PATCH-<flavor>` (for example, `v0.15.0-bu5hm4nn`). Run the workflow on the default branch with that existing tag. The workflow checks that the tag matches the committed Cargo version and flavor and points at the commit being built. Rehearsals and tagged runs build each installer once. Download `release-candidates` for the installers, SHA-512 manifest, and build receipts. The independent comparison happens when you rebuild locally. Actions never creates a draft or publishes a release.
- **Repository setup:** Protect the default branch and release tags. For Windows, review the [WiX 7.0.1 release terms](https://github.com/wixtoolset/wix/releases/tag/v7.0.1) and [EULA instructions](https://docs.firegiant.com/wix/osmf/). Only once the repository owner accepts them, set the Actions repository variable `GOSSIP_WIX_EULA` to `wix7`; otherwise Windows packaging fails without installing WiX.
- **Before publishing:** Rebuild from the tag locally using the [public verification recipes](../docs/REPRODUCIBLE_RELEASES.md#rebuild-and-attest-to-one-platform). Confirm all five complete packages match `SHA512SUMS.txt`, then inspect and smoke-test the installers. If platform signing or notarization changes the downloads, keep the pre-signing receipts and regenerate the final `SHA512SUMS.txt`. Sign it locally with `gpg --digest-algo SHA512 --armor --detach-sign SHA512SUMS.txt`. Keep independent build attestations separate from this signature. Create a GitHub draft for the existing tag and attach the five final installers, `SHA512SUMS.txt` and `SHA512SUMS.txt.asc`. Verify the uploaded files and include the signing key fingerprint in the notes before publishing manually. AppImage and Flatpak still use the manual recipes below.

See [Reproducible Gossip releases](../docs/REPRODUCIBLE_RELEASES.md) for the comparison boundary and how independent builds fit in.

---

## Installer smoke tests (run inside the test machine)

Use a clean test machine of your choice, physical or virtual. The scripts take
an installer path and do not create, start, snapshot, or restore VMs. If your
machine supports snapshots, take one before the test and save any logs you want
before rolling back. Only test packages you trust.

| Installer | Guest command |
| --- | --- |
| Debian amd64 (with package dependencies already installed) | `bash packaging/debian/test_installer.sh /path/to/gossip.deb` |
| macOS (run once on native ARM64 and once on native Intel) | `bash packaging/macos/test_installer.sh /path/to/gossip.dmg` |
| Windows (elevated PowerShell 7) | `./packaging/windows/test_installer.ps1 -Installer C:\path\to\gossip.msi -Architecture arm64` (use `x64` for the other MSI) |

Debian and Windows install the package, launch the installed binary with a
throwaway data directory, and verify uninstallation. Windows uses a temporary
install directory and retains MSI and app logs at the path it prints. macOS
verifies and mounts the DMG, copies the app to a temporary Applications folder,
launches the bundled binary, and removes the test copy. All three assert that
Gossip initializes and prints its `help` output. Also launch Gossip normally
from the desktop to check the GUI, shortcuts, and OS security prompts; these
headless tests do not cover those or upgrade behavior. For desktop scenarios,
[seed a read-only identity](../docs/COMMANDS.md#import-a-read-only-identity)
in a throwaway profile and launch it offline if the scenario does not need relays.

## Manual release process

## Phase 1 - Test and stabilize the codebase

### Don't update dependencies

Don't do a `cargo update`. Too risky right before a release.
Do that kind of stuff right *after* releasing.

### Test it on Windows and MacOS.

Yes, actually do this. We often find problems.

### Test it with a new user on Linux, Windows and MacOS.

Many problems come up for new users that we normally never see.

### fmt, clippy, test

```bash
cargo clippy
cargo test
cargo fmt
```

### Update recommended relays

This can be a long external process.

### Update documentation

Update the following

- README.md
- LICENSE.txt may need a copyright range update
- Help page in the UI

### Pre-update the packaging files

- packaging/debian/Dockerfile may need a new rust version
- packaging/windows/gossip.VERSION.wxs will need 3 edits
    - Update the Package.Version near the top
    - Update the SummaryInformation.Description near the bottom
    - Update the Package.ProductCode GUID near the top to a new random one

## Phase 2 - Release

- Create a new release branch (if not a point release)
- Update */Cargo.toml to change the version number
- COMPILE! at least once to get a new Cargo.lock
- Commit the three changed Cargo files with the commit description as the release number, e.g. "0.11.1"
- Tag the relase with a 'v' prefix, e.g. 'v0.11.1'
- Push the branch and the tag to github:

```bash
git push github
git push --tags github
```

## Phase 3 - Build the packages

### Debian

```bash
cd debian
./deb.sh
```

### AppImage

```bash
cd appimage
./build-appimage.sh
```

### Flatpak

- Follow the [Flatpak README](flatpak/README.md)

### Windows

- Follow the [Windows README](windows/README.md)

### MacOS

```bash
cd macos
./build_macos.sh dist-arm64 arm64
./build_macos.sh dist-x86_64 x86_64
```

## Phase 4 - Describe the release

Review the changes from last time, and create a summary description in a README.txt file
and put that into a packaging directory.

## Phase 5 - Bundle

### Copy binaries into the release directory:

The automated recipes produce these installer names:

- `gossip-$VERSION-bu5hm4nn-linux-x86_64.deb`
- `gossip-$VERSION-bu5hm4nn-macos-arm64.dmg`
- `gossip-$VERSION-bu5hm4nn-macos-x86_64.dmg`
- `gossip-$VERSION-bu5hm4nn-windows-arm64.msi`
- `gossip-$VERSION-bu5hm4nn-windows-x86_64.msi`

The legacy Flatpak and AppImage recipes retain their existing names.

Copy these into the release directory.

### Copy these into the release directory:

- gossip/filter.rhai.example
- gossip/LICENSE.txt
- gossip/packaging/
- gossip/docs/README.flatpak.txt
- gossip/docs/README.macos.txt

### Create a changelog and put into the release directory

Substituting for $PREV, $CURRENT and $PACKAGINGDIR:

```bash
    git log --reverse --oneline v$PREV..v$CURRENT > $PACKAGINGDIR/changelog-$CURRENT.txt
```

### Create a file with the SHA hashes

```bash
shasum -a 512 -- *.deb *.dmg *.flatpak *.msi *.AppImage.tar.gz > SHA512SUMS.txt
```

Create an announcement nostr event from the gossip account.

Store it in the release files.

Refer to https://github.com/vicariousdrama/nostrcheck as a tool people could use
to verify it.

## Phase 6 - Publish

On GitHub, make a new release.

Use the git tag of the release

Drag all the files into the release

In the release description, copy the contents of README.txt

Publish as the latest release

## Phase 7 - Update Archlinux User Repository

- Update the AUR packages

## Phase 8 - Announce on NOSTR

- Announce release on nostr under gossip account (using the event created earlier)
- Repost as Mike Dilger
