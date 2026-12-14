#!/bin/sh
# Builds the desktop app as an AppImage; runs inside the container of docker/app-build/Dockerfile, started by `mise run app:build` as the
# caller's user with the checkout read-only at /work, build/app writable below it and the cache directory at /cache. With
# scripts/app-bundle-in-container.sh it is one of the two scripts that run `cargo` themselves (the image has no mise; DEPLOY-TOOL-013); it
# writes build/app/cohost.AppImage
# (desktop-app DESK-BLD-001, DESK-BLD-002, DESK-BLD-007, DESK-BLD-009, DESK-BLD-012).
# @spec DESK-BLD-001, DESK-BLD-002, DESK-BLD-007, DESK-BLD-009, DESK-BLD-012
set -eu

# Where cargo keeps its registry and its build output, apart from the host's own target/, and where the bundler keeps the tools it downloads.
export CARGO_HOME=/cache/cargo
export CARGO_TARGET_DIR=/cache/target
export HOME=/cache/home
# Tauri's code generation names no build script of this crate: it writes into this one directory (src/window_layer.rs).
export OUT_DIR=/cache/tauri-out
# The bundler's tools are AppImages themselves; with no FUSE in the container they unpack and run (DESK-BLD-003 is the same for the app).
export APPIMAGE_EXTRACT_AND_RUN=1
# The bundler's strip cannot read the sections current toolchains write, and the AppImage needs no stripped copy.
export NO_STRIP=true
mkdir -p "$CARGO_HOME" "$CARGO_TARGET_DIR" "$HOME" "$OUT_DIR" /work/build/app

cd /work/crates/cohost-desktop
# The AppImage only: no other bundle, with the window layer on and the lockfile as it is (the checkout is mounted read-only). The frontend is
# the server's own address, so nothing is bundled of the UI or the docs.
cargo tauri build --ci --bundles appimage --features window -- --locked

built=$(ls "$CARGO_TARGET_DIR"/release/bundle/appimage/*.AppImage)
test -n "$built"
cp "$built" /work/build/app/cohost.AppImage
chmod 755 /work/build/app/cohost.AppImage
ls -l /work/build/app/cohost.AppImage
