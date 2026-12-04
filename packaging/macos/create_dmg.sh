#!/usr/bin/env bash
# Create a deterministic HFS+/ISO image, then wrap it in a checksummed UDIF.
set -euo pipefail
umask 022
export LC_ALL=C TZ=UTC

[[ $# == 3 ]] || { echo 'usage: create_dmg.sh APP_DIRECTORY PAYLOAD_RECEIPT OUTPUT.dmg' >&2; exit 2; }
source_dir=$1
receipt=$2
output=$3
[[ "$output" == *.dmg && -d "$source_dir/Gossip.app" && -s "$receipt" ]]
epoch=${SOURCE_DATE_EPOCH:?Set SOURCE_DATE_EPOCH to the source commit timestamp}
[[ "$epoch" =~ ^[0-9]+$ ]]
stamp=$(date -u -r "$epoch" +%Y%m%d%H%M%S)00
serial=$(shasum -a 512 "$receipt" | cut -c1-16)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

# Use the same authoring tool locally and in CI; do not inherit user xorriso config.
archive=xorriso-1.5.8.pl02.tar.gz
curl -fsSL --retry 2 "https://ftp.gnu.org/gnu/xorriso/$archive" -o "$work/$archive"
printf '%s  %s\n' '7c1638bbd1521b6d58ee0092db49c5d8577a75d89d38c510627fbfe5ce4b4eb588787e456eb8eced3294d066420c20c5b0282dac4ed0e56b6da2ee50ee18d322' "$work/$archive" | shasum -a 512 -c -
tar -xzf "$work/$archive" -C "$work"
tool="$work/xorriso-1.5.8"
if ! (cd "$tool" && ./configure --disable-libreadline --disable-libedit --disable-zlib --disable-xattr --disable-acl && make -j"${CARGO_BUILD_JOBS:-3}") > "$work/build.log" 2>&1; then
    tail -40 "$work/build.log" >&2
    exit 1
fi
"$tool/xorriso/xorriso" --no_rc -as mkisofs -R -uid 0 -gid 0 \
    -hfsplus -hfsplus-serial-no "$serial" -V Gossip \
    "--modification-date=$stamp" --set_all_file_dates "$stamp" \
    -o "$work/image.iso" "$source_dir"

hdiutil convert "$work/image.iso" -quiet -format UDZO -o "$work/Gossip.dmg"
# UDIF's v4 koly footer has a random 16-byte segment ID at offset 64.
# Derive the ID from this exact single-segment image without its old ID.
python3 - "$work/Gossip.dmg" <<'PY'
import hashlib
from pathlib import Path
import struct
import sys

path = Path(sys.argv[1])
with path.open('r+b') as image:
    image.seek(-512, 2)
    end = image.tell()
    footer = bytearray(image.read(512))
    if struct.unpack_from('>4sII', footer) != (b'koly', 4, 512):
        raise SystemExit('Unexpected UDIF footer')
    if struct.unpack_from('>II', footer, 56) != (1, 1):
        raise SystemExit('Expected one UDIF segment')
    footer[64:80] = bytes(16)
    digest = hashlib.sha512()
    image.seek(0)
    remaining = end
    while remaining:
        block = image.read(min(remaining, 1024 * 1024))
        if not block:
            raise SystemExit('Unexpected end of UDIF data')
        digest.update(block)
        remaining -= len(block)
    digest.update(footer)
    image.seek(end + 64)
    image.write(digest.digest()[:16])
PY
hdiutil verify "$work/Gossip.dmg"
mv -f "$work/Gossip.dmg" "$output"
