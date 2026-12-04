#!/usr/bin/env bash
set -euo pipefail
umask 022

root=$(git -C "$(dirname "$0")" rev-parse --show-toplevel)
output=${1:-$(dirname "$0")}
mkdir -p "$output"
output=$(cd "$output" && pwd)
cd "$root"
export SOURCE_DATE_EPOCH=${SOURCE_DATE_EPOCH:-$(git show -s --format=%ct HEAD)}

stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
if [[ -z "${DEVELOPER_DIR:-}" && -d /Applications/Xcode_26.3.app/Contents/Developer ]]; then
    export DEVELOPER_DIR=/Applications/Xcode_26.3.app/Contents/Developer
fi
xcode_version=$(xcodebuild -version)
sdk_version=$(xcrun --sdk macosx --show-sdk-version)
if [[ "$xcode_version" != $'Xcode 26.3\nBuild version 17C529' || "$sdk_version" != 26.2 ]]; then
    if [[ "${GOSSIP_ALLOW_UNPINNED_XCODE:-}" != 1 ]]; then
        printf 'Release build requires Xcode 26.3 (17C529) and macOS SDK 26.2.\n' >&2
        exit 1
    fi
    printf 'Using a non-release Xcode/SDK for a local smoke test.\n' >&2
fi
arch=$(uname -m)
case "$arch" in
    arm64) rust_target=aarch64-apple-darwin ;;
    x86_64) rust_target=x86_64-apple-darwin ;;
    *) printf 'Unsupported macOS architecture: %s\n' "$arch" >&2; exit 1 ;;
esac
rust_bin=$(python3 packaging/install-release-rust.py "$rust_target" "$stage/rustup")
export PATH="$rust_bin:$PATH"
{
    rustc -vV
    printf '%s\nmacOS SDK %s\n' "$xcode_version" "$sdk_version"
} >> "$output/build-inputs.txt"

export MACOSX_DEPLOYMENT_TARGET=11.0
# Cargo's encoded flags retain paths containing spaces and replace the default
# rustflags from .cargo/config.toml, so carry over tokio_unstable explicitly.
root=$(pwd -P)
mkdir -p "${CARGO_HOME:-$HOME/.cargo}"
cargo_home=$(cd "${CARGO_HOME:-$HOME/.cargo}" && pwd -P)
export CARGO_ENCODED_RUSTFLAGS="$(printf '%s\037%s\037%s\037%s' --cfg tokio_unstable \
    "--remap-path-prefix=$root=/gossip" "--remap-path-prefix=$cargo_home=/cargo")"
export CC_SHELL_ESCAPED_FLAGS=1
export CFLAGS="-ffile-prefix-map=\"$root\"=/gossip -ffile-prefix-map=\"$cargo_home\"=/cargo"
# Have Apple's linker omit the STABS debug map before computing the UUID
# and ad-hoc signature. Rust path remapping does not cover N_OSO object paths,
# and stripping after linking can leave their effects in the UUID.
cargo rustc --locked --release -p gossip --bin gossip --features lang-cjk \
    --target "$rust_target" --target-dir target -- -C strip=none -C link-arg=-Wl,-S
binary="target/$rust_target/release/gossip"
[[ "$(lipo -archs "$binary")" == "$arch" ]] || { printf 'Unexpected architecture in %s\n' "$binary" >&2; exit 1; }
if ! nm -ap "$binary" | awk '$5 == "OSO" { found = 1 } END { exit found ? 1 : 0 }'; then
    printf 'Cannot verify that the executable is free of linker debug-map paths: %s\n' "$binary" >&2
    exit 1
fi

version=$(awk -F '"' '/^version = / { print $2; exit }' gossip-bin/Cargo.toml)
bundle_version=${version%%-*}
case "$version" in
    *-*) version="$version-$(git rev-parse --short=12 HEAD)" ;;
esac

app_stage="$stage/image"
app="$app_stage/Gossip.app/Contents"
install -d "$app/MacOS" "$app/Resources"
install -m 755 "$binary" "$app/MacOS/gossip-bin"
install -m 755 packaging/macos/macos_launch.sh "$app/MacOS/Gossip"
install -m 644 logo/gossip.png logo/gossip.svg "$app/Resources"
sed "s/__VERSION__/$bundle_version/g" packaging/macos/Info.plist > "$app/Info.plist"
plutil -lint "$app/Info.plist"

# Record the app independently of its disk image: relative paths, permissions
# and every file's hash.
(
    cd "$app_stage"
    find Gossip.app -type d -o -type f | LC_ALL=C sort | while IFS= read -r entry; do
        printf '%s ' "$(stat -f '%Lp' "$entry")"
        if [[ -f "$entry" ]]; then
            shasum -a 512 "$entry"
        else
            printf '%s/\n' "$entry"
        fi
    done
) > "$output/payload.sha512"

bash packaging/macos/create_dmg.sh "$app_stage" "$output/payload.sha512" \
    "$output/gossip-$version-Darwin-$arch.dmg"
