#!/usr/bin/env bash
# Run inside a disposable Debian amd64 test machine, not on the build host.
set -euo pipefail
[[ $# == 1 && -f "$1" ]] || { echo "Usage: $0 /path/to/gossip.deb" >&2; exit 2; }
package=$(realpath "$1")
[[ $(dpkg --print-architecture) == amd64 &&
   $(dpkg-deb -f "$package" Package) == gossip &&
   $(dpkg-deb -f "$package" Architecture) == amd64 ]] || {
    echo 'Expected a Gossip amd64 package on Debian amd64.' >&2; exit 2;
}
if dpkg-query -W gossip >/dev/null 2>&1 || [[ -e /usr/bin/gossip ]]; then
    echo 'Refusing to test on a machine with an existing Gossip installation or package record.' >&2
    exit 2
fi
admin=()
if (( EUID != 0 )); then admin=(sudo); sudo -v; fi
work=$(mktemp -d)
install_attempted=false
cleanup() {
    local status=$?
    if $install_attempted && dpkg-query -W gossip >/dev/null 2>&1; then
        "${admin[@]}" dpkg --purge gossip || status=1
    fi
    rm -rf -- "$work" || status=1
    exit "$status"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
install_attempted=true
"${admin[@]}" dpkg -i -- "$package"
[[ $(dpkg-query -W -f='${Status}' gossip) == 'install ok installed' ]]
mkdir "$work/profile"
GOSSIP_DIR="$work/profile" GOSSIP_PROFILE=installer-test timeout 30s /usr/bin/gossip help > "$work/help.log" 2>&1 || {
    tail -50 "$work/help.log" >&2; exit 1;
}
grep -Fq 'Usage:   gossip ' "$work/help.log" || { tail -50 "$work/help.log" >&2; exit 1; }
"${admin[@]}" dpkg --purge gossip
if dpkg-query -W gossip >/dev/null 2>&1 || [[ -e /usr/bin/gossip ]]; then
    echo 'Gossip is still present after purge.' >&2; exit 1
fi
install_attempted=false
echo 'PASS: Debian install, headless startup, and uninstall'
