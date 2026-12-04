# RELEASE

## GitHub Actions

[Package Gossip](../.github/workflows/build.yml) builds Debian amd64, separate Apple Silicon and Intel DMGs, and separate Windows x64 and ARM64 MSIs. Both macOS packages build sequentially on one Apple Silicon runner. The Intel DMG is cross-built; runtime behavior is untested on Intel hardware. These recipes are being brought up independently of the WebKit video branch. Installer names use `gossip-<Cargo version>-<os>-<arch>.<ext>` (`linux`, `macos`, or `windows`; `arm64` or `x86_64`). The Cargo version may include `-unstable`; branch names and commit IDs stay out of filenames. Use the CI artifact's `build-inputs.txt` to identify the source commit. It does not sign, notarize, or publish packages.

- **PR preview:** Create the `build:linux`, `build:macos` (both architectures), and `build:windows` (both architectures) repository labels. Add one to a PR to build that package with read-only permissions. Results are temporary Actions artifacts. Remove and re-add the label to rebuild after a push.
- **Rehearsal:** In Actions → **Package Gossip** → **Run workflow**, select a branch, choose `verify` (the default), and leave the tag blank. It runs two clean builds per platform and compares the pre-signing payloads, including the complete macOS DMGs. Download `verified-release` if they match. No tag, release environment, or write permissions are needed; no draft is created. GitHub requires the workflow to exist on the default branch before it can be dispatched.
- **Draft release:** Update the Cargo version and lockfile on the default branch. From its current commit, create the corresponding `vMAJOR.MINOR.PATCH` tag, then run the workflow manually on the default branch in `draft` mode with that tag. Only matching pre-signing payloads can reach the draft-release job.
- **Repository setup:** Protect the default branch and release tags. Configure the `release` environment to allow the default branch only and require approval where available. For Windows, review the [WiX 7.0.1 release terms](https://github.com/wixtoolset/wix/releases/tag/v7.0.1) and [EULA instructions](https://docs.firegiant.com/wix/osmf/). Only once the repository owner accepts them, set the Actions repository variable `GOSSIP_WIX_EULA` to `wix7`; otherwise Windows packaging fails without installing WiX.
- **Before publishing:** Have another builder reproduce the candidate payloads with the [public verification recipes](../docs/REPRODUCIBLE_RELEASES.md#rebuild-and-attest-to-one-platform). Inspect and smoke-test the installers. Sign and notarize where appropriate outside this workflow. Regenerate the final `SHA512SUMS.txt` if signing changes the installers, then sign that manifest locally with `gpg --digest-algo SHA512 --armor --detach-sign SHA512SUMS.txt`. Keep the independent build attestations separate from the final installer manifest. Publish the reviewed draft manually. AppImage and Flatpak still use the manual recipes below.

See [Reproducible Gossip releases](../docs/REPRODUCIBLE_RELEASES.md) for the comparison boundary and how independent builds fit in.

---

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

- `gossip-$VERSION-linux-x86_64.deb`
- `gossip-$VERSION-macos-arm64.dmg`
- `gossip-$VERSION-macos-x86_64.dmg`
- `gossip-$VERSION-windows-arm64.msi`
- `gossip-$VERSION-windows-x86_64.msi`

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
