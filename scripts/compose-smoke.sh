#!/usr/bin/env bash
# Compose smoke check: build the TS service images, verify they come up healthy and that the runtime image holds what every service
# needs (regression guard for #6, where `pnpm prune --prod` dropped @cohost/* links and every container crash-looped).
# Only services that need no models/credentials: redis + salience affect avatar (the dashboard runs on the host, not in Compose), then tools to check its redis-only network (DEPLOY-NET-004).
# Each service must reach Compose health status `healthy` with restarts=0 within SMOKE_WAIT seconds (default 60).
# A test of the base Compose file built from the working tree: every Compose command is `docker compose -p cohost-smoke -f
# docker-compose.yml -f docker-compose.build.yml`, run directly and not by the app, so the GPU overlay, the derived profiles and
# the Stack settings play no part. The development overlay builds the cohost-<build>:dev images from this checkout, so the run
# adds no images of its own. Its own project, cohost-smoke, keeps the closing `down -v` away from the owner's cohost stack and its
# volumes.
# Usage: scripts/compose-smoke.sh [service...]
# @spec DEPLOY-CI-002
set -euo pipefail
cd "$(dirname "$0")/.."
SERVICES=("$@"); [ ${#SERVICES[@]} -gt 0 ] || SERVICES=(salience affect avatar)
dc() { docker compose -p cohost-smoke -f docker-compose.yml -f docker-compose.build.yml "$@"; }

# The data folder the Compose file mounts from is a new temporary directory, the source the overlay builds from is this checkout,
# and the version is the workspace's: the app sets all three on every Compose command it runs in a checkout, and the run sets them
# itself.
COHOST_DATA_DIR=$(mktemp -d "${TMPDIR:-/tmp}/cohost-smoke-data.XXXXXX")
COHOST_SOURCE_DIR=$PWD
COHOST_VERSION=$(node -p 'require("./package.json").version')
export COHOST_DATA_DIR COHOST_SOURCE_DIR COHOST_VERSION
# The folders the services write to are made here, as the app makes them, so they belong to this user and not to root.
mkdir -p "$COHOST_DATA_DIR/logs" "$COHOST_DATA_DIR/chat" "$COHOST_DATA_DIR/avatar"

# The run uses no credential: scripts/dev/smoke-project.ts opens a temporary settings store of its own, seeded from the committed
# examples, and writes every unit's projection under projections/ in that data folder (the directories the Compose file mounts),
# so `up` finds them.
# @spec DEPLOY-SECRET-011
cleanup() { dc down -v >/dev/null 2>&1 || true; rm -rf "$COHOST_DATA_DIR" 2>/dev/null || true; }
trap cleanup EXIT
tsx scripts/dev/smoke-project.ts "$COHOST_DATA_DIR" >/dev/null

# deliver <service>...: every waiting service gets an empty credentials message for its own unit through `docker exec -i`
# into its /run/cohost tmpfs, as the control plane delivers one (settings-store STORE-DLV-003); a unit that declares no
# credential and no state key gets none and does not wait.
deliver() {
  local s id
  for s in "$@"; do
    case "$s" in mouth|redis) continue ;; esac
    id=$(dc ps -q "$s")
    [ -n "$id" ] || continue
    printf '{"format":1,"unit":"%s","revision":0,"credentials":{}}' "$s" |
      docker exec -i "$id" sh -c 'umask 077 && cat > /run/cohost/.credentials.json.tmp && mv /run/cohost/.credentials.json.tmp /run/cohost/credentials.json'
  done
}

dc up -d --build redis "${SERVICES[@]}"
deliver "${SERVICES[@]}"
deadline=$((SECONDS + ${SMOKE_WAIT:-60}))   # one budget for all services; a healthy stack passes in about 15 s

fail=0
# wait_healthy <service>: ok when the service reaches `healthy` with no restart within the shared budget; returns 1 otherwise.
# @spec DEPLOY-IMG-002, DEPLOY-IMG-003
wait_healthy() {
  local s=$1 id state
  id=$(dc ps -aq "$s")   # -a: a service that already exited must still be found and reported
  if [ -z "$id" ]; then echo "FAIL $s (no container)"; dc logs --tail 20 "$s" || true; return 1; fi
  while :; do
    state=$(docker inspect -f '{{.State.Status}} {{if .State.Health}}{{.State.Health.Status}}{{else}}no-healthcheck{{end}} restarts={{.RestartCount}}' "$id")
    if [ "$state" = "running healthy restarts=0" ]; then echo "ok   $s"; return 0; fi
    # Only "still starting, never restarted" can recover; a restart, an exit or an unhealthy verdict cannot.
    if [ "$state" = "running starting restarts=0" ] && (( SECONDS < deadline )); then sleep 1; continue; fi
    echo "FAIL $s ($state)"; dc logs --tail 20 "$s"; return 1
  done
}
for s in "${SERVICES[@]}"; do wait_healthy "$s" || fail=1; done

# The tools network (DEPLOY-NET-004): once the named services are healthy, start tools and check, from inside it, that the bus
# name resolves and that another service's name does not: tools shares a network with redis alone.
if [ $fail -eq 0 ]; then
  dc up -d --build tools
  deliver tools
  if wait_healthy tools; then
    lookup='const dns = require("node:dns"); dns.lookup(process.argv[1], (err) => process.exit(err ? 1 : 0));'
    if dc exec -T tools node -e "$lookup" redis; then echo "ok   tools resolves redis"; else echo "FAIL tools cannot resolve redis"; fail=1; fi
    if dc exec -T tools node -e "$lookup" salience; then echo "FAIL tools resolves salience (it shares a network with it)"; fail=1; else echo "ok   tools does not resolve salience"; fi
  else
    fail=1
  fi
fi

# The checks of a built image (DEPLOY-IMG-002, -007, -008, -010, -011, -013, -015). Every service image holds the same runtime tree
# (every project's built output, the production node_modules and nothing else), so one built service stands for all of them: only
# linux/x64 is left under onnxruntime-node's bin/napi-v*/, services/ears can load the package, no pnpm store and none of the
# development-only packages are in the image, and every entry module of every service the Compose file builds from the root
# Dockerfile, in every profile, resolves what it imports. The checks override the entrypoint of an already built service and start
# no service. The service is the first named one built from the root Dockerfile: every service is, redis alone is not. (`deliver`
# skips mouth for another reason: its unit declares no credential, so it waits for no message.)
# @spec DEPLOY-IMG-002, DEPLOY-IMG-007, DEPLOY-IMG-008, DEPLOY-IMG-010, DEPLOY-IMG-011, DEPLOY-IMG-013, DEPLOY-IMG-015
if [ $fail -eq 0 ]; then
  img=""
  for s in "${SERVICES[@]}"; do case "$s" in redis) ;; *) img=$s; break ;; esac; done
  if [ -z "$img" ]; then
    echo "skip the built-image checks (no named service is built from the root Dockerfile)"
  else
    onnx='const fs = require("node:fs"), path = require("node:path");
      const pkg = path.dirname(require.resolve("onnxruntime-node/package.json", { paths: ["/app/services/ears"] }));
      const left = [];
      for (const v of fs.readdirSync(path.join(pkg, "bin")).filter((d) => d.startsWith("napi-v")))
        for (const p of fs.readdirSync(path.join(pkg, "bin", v))) for (const a of fs.readdirSync(path.join(pkg, "bin", v, p))) left.push(`${p}/${a}`);
      process.stdout.write(left.join(" ") + "\n");
      process.exit(left.length > 0 && left.every((x) => x === "linux/x64") ? 0 : 1);'
    if left=$(dc run --rm --no-deps -T --entrypoint node "$img" -e "$onnx"); then echo "ok   onnxruntime-node keeps only linux/x64 ($left)"; else echo "FAIL onnxruntime-node binaries: ${left:-the listing failed (see above)}"; fail=1; fi
    if dc run --rm --no-deps -T --entrypoint node -w /app/services/ears "$img" -e 'require("onnxruntime-node")'; then echo "ok   services/ears loads onnxruntime-node"; else echo "FAIL services/ears cannot load onnxruntime-node"; fail=1; fi
    if dc run --rm --no-deps -T --entrypoint sh "$img" -c 'test ! -e /root/.local/share/pnpm && test ! -e /root/.cache/pnpm'; then echo "ok   the image holds no store of pnpm's"; else echo "FAIL the image holds a store of pnpm's (/root/.local/share/pnpm or /root/.cache/pnpm)"; fail=1; fi
    # typescript (a development dependency of the root package), vite (the build tool of the UI and of the docs) and three (the UI's 3D library) stand for the development-only packages.
    if dc run --rm --no-deps -T --entrypoint sh "$img" -c 'test -d /app/node_modules/.pnpm && ! ls /app/node_modules/.pnpm | grep -E "^(typescript|vite|three)@"'; then echo "ok   the image holds no typescript, vite or three"; else echo "FAIL the image holds a development-only package (typescript, vite or three) or no virtual store"; fail=1; fi
    if dc run --rm --no-deps -T --entrypoint sh "$img" -c 'left=$(find /app -name node_modules -prune -o \( -name src -o -name "tsconfig*.json" -o -name "*.tsbuildinfo" -o -name "*.d.ts" -o -name dist-ui \) -print); [ -z "$left" ] || { echo "$left"; exit 1; }'; then echo "ok   the image holds no sources, tsconfig, declaration or build-state files"; else echo "FAIL the image holds sources, tsconfig, declaration or build-state files (listed above)"; fail=1; fi
    # A service's built code is the entry module its package.json names; a package that names none (the web UI and tests of the
    # Rust server) builds no dist.
    built='const fs = require("node:fs"), path = require("node:path");
      const missing = [];
      for (const d of fs.readdirSync("/app/services")) {
        const { main } = JSON.parse(fs.readFileSync(path.join("/app/services", d, "package.json"), "utf8"));
        if (main && !fs.existsSync(path.join("/app/services", d, main))) missing.push(`${d}/${main}`);
      }
      process.stdout.write(missing.join("\n") + (missing.length ? "\n" : ""));
      process.exit(missing.length ? 1 : 0);'
    if dc run --rm --no-deps -T --entrypoint node "$img" -e "$built"; then echo "ok   every service directory holds the entry module its package.json names"; else echo "FAIL a service directory holds no built code (listed above)"; fail=1; fi
    # The entry modules come from the Compose file itself: the file each service's command and healthcheck run, every profile listed (config starts nothing).
    # An empty list is a failure: a check over no entry proves nothing.
    entries=$(dc --profile '*' config --format json | node scripts/check-image-imports.mjs --entries) || entries=""
    if [ -z "$entries" ]; then
      echo "FAIL no entry modules found in the Compose config: the import check would check nothing"; fail=1
    # The check's source goes in on standard input; it is not in the image. It starts no service and needs no Redis.
    elif out=$(dc run --rm --no-deps -T --entrypoint node "$img" --experimental-import-meta-resolve --input-type=module - $entries < scripts/check-image-imports.mjs 2>&1); then echo "ok   $(printf '%s\n' "$out" | tail -n 1)"; else echo "FAIL the import check of every service's entry modules:"; echo "$out"; fail=1; fi
  fi
fi
exit $fail
