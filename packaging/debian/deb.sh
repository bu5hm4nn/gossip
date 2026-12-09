#!/usr/bin/env bash
set -euo pipefail

if [[ ${1:-} == --check ]]; then
    source "$(dirname "$0")/../check-tools.sh"
    check_cargo
    check_executable cc 'Install a native C toolchain (on Debian, build-essential) so Cargo can link the launcher.'
    check_executable git 'Install Git and put it on PATH.'
    check_executable sha512sum 'Install GNU Coreutils.'
    if command -v docker >/dev/null; then
        printf '[ok] Docker CLI\n'
        check_requirement 'Docker Buildx' 'Install the Docker Buildx plugin.' docker buildx version
        if engine=$(docker info --format '{{.OSType}}/{{.Architecture}}' 2>/dev/null); then
            case "$engine" in
                linux/x86_64|linux/amd64) printf '[ok] amd64 Linux Docker engine\n' ;;
                *) check_requirement 'Docker engine' "Select an amd64 Linux engine (found $engine)." false ;;
            esac
        else
            check_requirement 'Docker engine' 'Start Docker and give your account daemon access.' false
        fi
    else
        check_executable docker 'Install Docker with the Buildx plugin.'
    fi
    finish_preflight
    exit
fi

cd "$(git -C "$(dirname "$0")" rev-parse --show-toplevel)"
output=${1:-packaging/debian}
commit=$(git rev-parse HEAD)
epoch=$(git show -s --format=%ct "$commit")

# Only send committed inputs, not local Cargo settings, credentials or caches.
git -c tar.umask=0022 archive "$commit" | DOCKER_BUILDKIT=1 docker build --platform linux/amd64 \
  --build-arg "GOSSIP_BUILD_COMMIT=$commit" --build-arg "SOURCE_DATE_EPOCH=$epoch" \
  --output "$output" --file packaging/debian/Dockerfile -
