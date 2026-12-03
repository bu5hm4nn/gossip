#!/usr/bin/env bash
set -euo pipefail

cd "$(git -C "$(dirname "$0")" rev-parse --show-toplevel)"
output=${1:-packaging/debian}
commit=$(git rev-parse HEAD)
epoch=$(git show -s --format=%ct "$commit")

# Only send committed inputs, not local Cargo settings, credentials or caches.
git -c tar.umask=0022 archive "$commit" | DOCKER_BUILDKIT=1 docker build --platform linux/amd64 \
  --build-arg "GOSSIP_BUILD_COMMIT=$commit" --build-arg "SOURCE_DATE_EPOCH=$epoch" \
  --output "$output" --file packaging/debian/Dockerfile -
