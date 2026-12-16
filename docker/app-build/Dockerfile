# The container `mise run app:build` builds the desktop app in (desktop-app DESK-BLD-001, DESK-BLD-004): Tauri's system packages with
# WebKitGTK 4.1, the Rust toolchain of rust-toolchain.toml and the Tauri CLI, each pinned. The build runs in it as the caller's user with the
# checkout mounted at /work and a cache directory at /cache; nothing is installed on the host. Ubuntu 22.04 is the supported host floor
# (mise.toml: ZIG_GLIBC), so the AppImage runs where the TypeScript services' native addons do.
FROM ubuntu:22.04@sha256:b000e69a50ff940390233025e7a337fb8469b509e2334fa4d018ac30f3e18cdb

ENV DEBIAN_FRONTEND=noninteractive

# What Tauri 2 needs to build on Linux (WebKitGTK 4.1 and GTK 3 with their development files), what the AppImage bundler needs (file, patchelf,
# xz, the SVG loader), the GStreamer plugins the bundler copies into the AppImage so the webview plays audio (desktop-app DESK-BLD-030: the base
# and good plugins and the PulseAudio sink; the core elements come with WebKitGTK's own GStreamer) and a C toolchain for the dependencies that
# compile C (the bundled SQLite).
# @spec DESK-BLD-030
RUN apt-get update \
    && apt-get install --yes --no-install-recommends \
        build-essential ca-certificates curl file git gstreamer1.0-plugins-base gstreamer1.0-plugins-good gstreamer1.0-pulseaudio \
        libayatana-appindicator3-dev librsvg2-dev libssl-dev libwebkit2gtk-4.1-dev libxdo-dev patchelf pkg-config xz-utils \
    && rm -rf /var/lib/apt/lists/*

# The Rust toolchain: the version of rust-toolchain.toml (a test holds the two equal), installed by the rustup release named here and checked
# against its published checksum. rustup, the toolchain and the CLI live under /opt, readable by any user; the build's caches are under /cache.
ARG RUST_VERSION=1.100.0
ARG RUSTUP_VERSION=1.29.3
ARG RUSTUP_INIT_SHA256=b1c8cb14e30889e7e2999e6b69e62d9e9b9ffc0f4df8180564d306d9680e6c55
ENV RUSTUP_HOME=/opt/rustup \
    CARGO_HOME=/opt/cargo \
    PATH=/opt/cargo/bin:$PATH
RUN curl --proto '=https' --tlsv1.2 --fail --silent --show-error --location \
        --output /tmp/rustup-init "https://static.rust-lang.org/rustup/archive/${RUSTUP_VERSION}/x86_64-unknown-linux-gnu/rustup-init" \
    && echo "${RUSTUP_INIT_SHA256}  /tmp/rustup-init" | sha256sum --check - \
    && chmod +x /tmp/rustup-init \
    && /tmp/rustup-init -y --no-modify-path --profile minimal --default-toolchain "${RUST_VERSION}" \
    && rm /tmp/rustup-init \
    && chmod -R a+rX /opt/rustup /opt/cargo

# The Tauri CLI, at the version of the `tauri` crate the app depends on (desktop-app DESK-BLD-004, DESK-BLD-019, DESK-BLD-020). The install's
# registry (index, crate archives and sources) is a cache mount, locked because cargo's package-cache lock lives outside it, so the layer holds
# the `cargo-tauri` binary and not the registry; the app build keeps its own registry under /cache.
# @spec DESK-BLD-019, DESK-BLD-020
RUN --mount=type=cache,target=/opt/cargo/registry,sharing=locked \
    cargo install tauri-cli --version =2.13.0 --locked \
    && chmod -R a+rX /opt/cargo

# The toolchain the build uses, whatever rust-toolchain.toml of the mounted checkout says: that file also names a Windows target the app build
# does not need and would download.
ENV RUSTUP_TOOLCHAIN=${RUST_VERSION}
WORKDIR /work
