#!/bin/sh
# The window smoke of the installed app (desktop-app DESK-BLD-031), the second half of `mise run app:bundle:check`: starts the AppImage
# given as $1 with a virtual display in a fresh ubuntu:24.04 container, a newer distribution than the one the app is built in, that holds
# only what the install guide tells a user to install (the two graphics libraries) and a display server. The app must answer /health,
# must not fall back to running without a window (which it also does when the webview's process ends), and must still be running
# 20 seconds after it answered. Nothing of the app's data outlives the container.
set -eu
image="$(realpath "$1")"
proxy=""
for v in http_proxy https_proxy no_proxy HTTP_PROXY HTTPS_PROXY NO_PROXY; do
  if printenv "$v" >/dev/null; then proxy="$proxy -e $v"; fi
done
# shellcheck disable=SC2086
exec docker run --rm -i ${COHOST_SMOKE_DOCKER_ARGS:-} $proxy -v "$image:/cohost.AppImage:ro" ubuntu:24.04 sh -s <<'INNER'
set -eu
export DEBIAN_FRONTEND=noninteractive
HOST_LIBRARIES="libegl1 libgles2 libgl1 libgbm1 libdrm2 libx11-6 libx11-xcb1 libxcb1 libwayland-client0 libfontconfig1 libfreetype6 libharfbuzz0b libfribidi0 libexpat1"
apt-get update -qq
# The libraries an AppImage leaves to the host, as the What you need page lists them (deployment DEPLOY-HOST-008).
apt-get install -y -qq --no-install-recommends xvfb xauth curl $HOST_LIBRARIES >/dev/null
export HOME=/tmp/home APPIMAGE_EXTRACT_AND_RUN=1
mkdir -p "$HOME"
xvfb-run -a /cohost.AppImage >/tmp/out 2>/tmp/err &
pid=$!
fail() {
  echo "app:bundle:check: window smoke: $1" >&2
  echo "--- standard error of the app" >&2
  cat /tmp/err >&2
  exit 1
}
answered=""
for _ in $(seq 60); do
  if curl -fsS -o /dev/null --noproxy '*' http://127.0.0.1:3000/health 2>/dev/null; then answered=1; break; fi
  kill -0 "$pid" 2>/dev/null || fail "the app exited before it answered /health"
  sleep 1
done
[ -n "$answered" ] || fail "the app did not answer /health within 60 seconds"
sleep 20
kill -0 "$pid" 2>/dev/null || fail "the app exited within 20 seconds of answering /health"
if grep -q "the window cannot be opened, so the app runs without one" /tmp/err; then
  fail "the window did not open or its web process ended"
fi
curl -fsS -o /dev/null --noproxy '*' http://127.0.0.1:3000/health || fail "the app stopped answering /health"
echo "app:bundle:check: window smoke: the app opened its window on ubuntu:24.04 and kept running"
INNER
