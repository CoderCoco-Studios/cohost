#!/usr/bin/env bash
# Builds the images the Compose smoke builds, into the builder's cache, importing a layer cache from a directory and exporting the
# result back to it (cache mode max, so the intermediate stages are stored). Run in CI by the compose-smoke workflow before
# `mise run smoke` on a docker-container builder; the smoke's own `up --build` then finds every unchanged stage cached.
# Reads docker-compose.yml as it is: the cache options come from here, not from the Compose file. Nothing outside the cache
# directory changes, and the smoke does not need this script.
# Usage: scripts/compose-smoke-cache.sh [service...]
# @spec DEPLOY-CI-018
set -euo pipefail
cd "$(dirname "$0")/.."
SERVICES=("$@"); [ ${#SERVICES[@]} -gt 0 ] || SERVICES=(salience affect avatar tools)
dir=${COHOST_SMOKE_CACHE_DIR:-$HOME/.cache/cohost-smoke-buildx}
docker buildx version
docker buildx inspect
# Bake asks for filesystem entitlements to read and write the cache directories; grant the cache directory's parent only.
docker buildx bake --allow "fs=$(dirname "$dir")" -f docker-compose.yml \
  --set "*.cache-from=type=local,src=$dir" \
  --set "*.cache-to=type=local,dest=$dir.new,mode=max" \
  --load \
  "${SERVICES[@]}"
# --load makes the runtime image's inputs (the prod and build stages) local results in the builder, not lazy entries of the imported cache.
# A COPY --from reads the content of its source stage, so the smoke's own build needs the native stage's result in the builder too; it is
# not an input of the runtime image, so a second build brings it in: the first service's native stage, exported to nowhere.
docker buildx bake --allow "fs=$(dirname "$dir")" -f docker-compose.yml \
  --set "*.cache-from=type=local,src=$dir" \
  --set "${SERVICES[0]}.target=native" \
  --set "${SERVICES[0]}.output=type=tar,dest=/dev/null" \
  "${SERVICES[0]}"
# The export goes to a new directory and replaces the old one, so the cache holds only what this build used and wrote.
rm -rf "$dir"
mv "$dir.new" "$dir"
du -sh "$dir"
