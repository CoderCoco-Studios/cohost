#!/bin/sh
# Builds the installed app's AppImage, which carries its resources; runs inside the container of docker/app-build/Dockerfile, started by
# `mise run app:bundle` as the caller's user with the checkout read-only at /work, build/app writable below it (the staged resources in
# build/app/resources) and the cache directory at /cache. Its one argument is the AppImage's file name under build/app.
# It builds the desktop audio helper in the same container as the app, so both have the image's C library as their floor, and gives it to
# the bundler as an external program, which installs it beside the app's executable in usr/bin; a second Tauri configuration, merged over
# the app's own, adds the staged folder as the bundle's resources, which the bundler places at usr/lib/cohost (desktop-app DESK-BLD-024).
# @spec DESK-BLD-024
set -eu

name=${1:?usage: app-bundle-in-container.sh <AppImage file name>}

# The same caches and bundler settings as the development build (scripts/app-build-in-container.sh).
export CARGO_HOME=/cache/cargo
export CARGO_TARGET_DIR=/cache/target
export HOME=/cache/home
export OUT_DIR=/cache/tauri-out
export APPIMAGE_EXTRACT_AND_RUN=1
export NO_STRIP=true
bundle=/work/build/app/bundle
mkdir -p "$CARGO_HOME" "$CARGO_TARGET_DIR" "$HOME" "$OUT_DIR" "$bundle/bin"
test -d /work/build/app/resources

# The helper, named with the target triple the bundler expects of an external program; it drops the suffix when it installs it.
cd /work
cargo build --release --locked -p cohost-desktop-audio
cp "$CARGO_TARGET_DIR/release/cohost-desktop-audio" "$bundle/bin/cohost-desktop-audio-x86_64-unknown-linux-gnu"

# The staged folder's contents become the resources folder itself ("<dir>/": "" keeps its structure).
cat > "$bundle/tauri.bundle.json" <<'EOF'
{
  "bundle": {
    "resources": { "/work/build/app/resources/": "" },
    "externalBin": ["/work/build/app/bundle/bin/cohost-desktop-audio"]
  }
}
EOF

# The merged configuration changes only what the bundler packs: the binary is the development build's code (the app finds its resources from
# its own path at run time), so a binary cargo kept from `app:build` is the same program.
# Earlier bundles are removed first, so the one AppImage left is this build's.
rm -rf "$CARGO_TARGET_DIR/release/bundle/appimage"
cd /work/crates/cohost-desktop
cargo tauri build --ci --bundles appimage --features window --config "$bundle/tauri.bundle.json" -- --locked

built=$(ls "$CARGO_TARGET_DIR"/release/bundle/appimage/*.AppImage)
test -n "$built"
cp "$built" "/work/build/app/$name"
chmod 755 "/work/build/app/$name"
ls -l "/work/build/app/$name"
