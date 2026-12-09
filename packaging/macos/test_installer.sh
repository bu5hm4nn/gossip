#!/usr/bin/env bash
# Exercise the disk image on a native machine of the packaged architecture.
set -euo pipefail
[[ $# == 1 && -f "$1" && $(uname -s) == Darwin ]] || { echo "Usage on macOS: $0 /path/to/gossip.dmg" >&2; exit 2; }
if [[ $(sysctl -n sysctl.proc_translated 2>/dev/null || true) == 1 ]]; then
    echo 'Run this test from a native shell, not under Rosetta.' >&2; exit 2
fi
image=$1
work=$(mktemp -d)
mounted=false
cleanup() {
    local status=$?
    if $mounted && ! hdiutil detach "$work/mount"; then
        echo "Could not detach $work/mount; leaving the test directory intact." >&2
        exit 1
    fi
    rm -rf -- "$work" || status=1
    exit "$status"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
mkdir -p "$work/mount" "$work/Test Applications" "$work/profile"
hdiutil verify "$image"
hdiutil attach -readonly -nobrowse -mountpoint "$work/mount" "$image"
mounted=true
app="$work/Test Applications/Gossip.app"
ditto "$work/mount/Gossip.app" "$app"
hdiutil detach "$work/mount"
mounted=false
executable="$app/Contents/MacOS/gossip-bin"
[[ -x "$app/Contents/MacOS/Gossip" && -x "$executable" && $(lipo -archs "$executable") == "$(uname -m)" ]] || {
    echo 'Expected a complete app bundle for the native architecture.' >&2; exit 1;
}
GOSSIP_DIR="$work/profile" GOSSIP_PROFILE=installer-test "$executable" help > "$work/help.log" 2>&1 || {
    tail -50 "$work/help.log" >&2; exit 1;
}
grep -Fq 'Usage:   gossip ' "$work/help.log" || { tail -50 "$work/help.log" >&2; exit 1; }
echo 'PASS: macOS disk image, application copy, and headless startup'
