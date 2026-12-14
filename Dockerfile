# One Dockerfile for every TypeScript service. Select with --build-arg SERVICE=<name>.
# The workspace is built once and the production dependencies installed once; every service image holds the same runtime tree,
# in layers ordered so that a source edit changes only the last, small one.  @spec DEPLOY-IMG-001, DEPLOY-IMG-014
# The build stages run the same mise.toml tasks a developer runs; this file runs no cargo, pnpm, npm, corepack
# or tsc command of its own and names no toolchain version except ARG MISE_VERSION and the runtime's node: tag,
# both held to mise.toml by the toolchain test (DEPLOY-TOOL-002).  @spec DEPLOY-IMG-006
# Do NOT `pnpm prune --prod` here: on pnpm 10 it empties services/*/node_modules and drops the
# @cohost/* workspace links, so every service dies with ERR_MODULE_NOT_FOUND (#6). The production dependencies come from a
# production install in the prod stage, whose links are made by the install itself, and no per-service `pnpm deploy`
# gives an image a tree of its own.  @spec DEPLOY-IMG-003

# mise itself: the release mise.toml's min_version names, signature- and checksum-verified before it is unpacked.
# Debian 13 (trixie) is the release the runtime's node image is built on. No C toolchain: Zig links the addon.
# libatomic1: the official Node binary links it dynamically (the node: runtime image already carries it).
# @spec DEPLOY-TOOL-020
FROM debian:13.8-slim AS toolchain
ARG MISE_VERSION=2026.11.14
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates curl gnupg libatomic1 \
    && rm -rf /var/lib/apt/lists/*
COPY scripts/fetch-mise.sh scripts/mise-release-key.asc /tmp/fetch-mise/
RUN /tmp/fetch-mise/fetch-mise.sh "$MISE_VERSION" /usr/local/bin/mise && rm -rf /tmp/fetch-mise
ENV MISE_TRUSTED_CONFIG_PATHS=/app MISE_YES=1
WORKDIR /app

# Rust addon: only Rust (from rust-toolchain.toml) and Zig (from mise.toml), installed through mise from
# mise.lock, then the build:native task. No package.json, Node or napi CLI in this stage.
# @spec DEPLOY-IMG-001, DEPLOY-TOOL-018
FROM toolchain AS native
COPY rust-toolchain.toml mise.toml mise.lock ./
RUN mise install --locked rust zig
COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
COPY scripts/zig-cc scripts/zig-cxx scripts/zig-ar ./scripts/
RUN --mount=type=cache,target=/root/.local/share/mise/cargo/registry \
    --mount=type=cache,target=/root/.local/share/mise/zig-cache \
    --mount=type=cache,target=/app/target \
    MISE_TASK_RUN_AUTO_INSTALL=false mise run build:native

# Node (mise.toml) and pnpm (package.json packageManager) through mise, then every package of the lockfile into pnpm's store in a
# layer that only the lockfile, the workspace file, the tool files and the toolchain stage key (a source edit under packages/ or
# services/ downloads no package). The store stays at pnpm's default location, outside /app, in this stage's layers.
# @spec DEPLOY-IMG-001, DEPLOY-IMG-009, DEPLOY-IMG-010, DEPLOY-TOOL-018
FROM toolchain AS fetch
ENV CI=true
COPY mise.toml mise.lock package.json ./
RUN mise install --locked node pnpm
COPY pnpm-lock.yaml pnpm-workspace.yaml ./
RUN MISE_TASK_RUN_AUTO_INSTALL=false mise run install:fetch

# The whole workspace, built: stage:runtime runs build:ts (whose install dependency runs pnpm install --frozen-lockfile and links
# from the store, then tsc -b) and copies the built output into build/runtime/, the one directory of this stage the runtime keeps.
# @spec DEPLOY-IMG-001, DEPLOY-TOOL-028
FROM fetch AS build
COPY tsconfig.base.json tsconfig.json ./
COPY scripts/stage-runtime.mjs ./scripts/
COPY packages ./packages
COPY services ./services
COPY --from=native /app/packages/bus/native/cohost-bus.linux-x64-gnu.node ./packages/bus/native/cohost-bus.linux-x64-gnu.node
COPY --from=native /app/build/native ./build/native
RUN MISE_TASK_RUN_AUTO_INSTALL=false mise run stage:runtime

# The package.json of each project and nothing else, so an edit that touches no manifest leaves this stage's output, and the
# production install keyed on it, unchanged. A plain filesystem command, not a build step, so no mise task.  @spec DEPLOY-IMG-012
FROM toolchain AS manifests
COPY packages /src/packages
COPY services /src/services
RUN find /src -type f ! -regex '/src/[^/]*/[^/]*/package\.json' -delete && find /src -mindepth 2 -type d -empty -delete

# The production dependencies of what Compose runs, installed over the manifests from the store the fetch stage filled: no source
# is in this stage, so a source edit reuses it. install:prod replaces the fetch stage's node_modules, which holds every package.
# @spec DEPLOY-IMG-011, DEPLOY-TOOL-027, DEPLOY-TOOL-018
FROM fetch AS prod
COPY --from=manifests /src/ ./
RUN MISE_TASK_RUN_AUTO_INSTALL=false mise run install:prod

# The image is linux/x64 only and only services/ears loads onnxruntime-node, a package that holds every platform's binaries
# under bin/napi-v<N>/<platform>/<arch>: keep linux/x64 alone. A plain filesystem command, not a build step, so no mise task.
# The build fails when linux/x64 is absent or nothing was deleted, so a changed package layout is not shipped whole.
# @spec DEPLOY-IMG-007
RUN set -e; deleted=0; \
    for d in /app/node_modules/.pnpm/onnxruntime-node@*/node_modules/onnxruntime-node/bin/napi-v*; do \
      [ -d "$d/linux/x64" ] || { echo "onnxruntime-node: no linux/x64 under $d" >&2; exit 1; }; \
      others=$(find "$d" -mindepth 2 -maxdepth 2 ! -path "$d/linux/x64"); \
      for o in $others; do rm -rf "$o"; deleted=$((deleted + 1)); done; \
      find "$d" -mindepth 1 -maxdepth 1 -type d -empty -delete; \
      left=$(find "$d" -mindepth 1 ! -path "$d/linux" ! -path "$d/linux/x64" ! -path "$d/linux/x64/*"); \
      [ -z "$left" ] || { echo "onnxruntime-node: left under $d: $left" >&2; exit 1; }; \
    done; \
    [ "$deleted" -gt 0 ] || { echo "onnxruntime-node: no other platform's binaries found to delete" >&2; exit 1; }

# The runtime carries neither mise, pnpm, Zig nor a Rust toolchain. Its Node is exactly mise.toml's. The layers hold, in order of
# how rarely they change: the manifests and the workspace file, the production node_modules, each project's manifest and its
# node_modules (the @cohost/* links), then the built output. @spec DEPLOY-IMG-013, DEPLOY-IMG-014
FROM node:26.13.1-trixie-slim AS runtime
ARG SERVICE
ENV NODE_ENV=production SERVICE=${SERVICE}
# A program's data folder is cohost under XDG_DATA_HOME: /var/lib/cohost, where the Compose files mount the host data folder's
# logs, chat, avatar and memory directories. No pnpm command runs in this stage. @spec DEPLOY-IMG-017
ENV XDG_DATA_HOME=/var/lib
WORKDIR /app
COPY --from=prod /app/package.json /app/pnpm-workspace.yaml ./
COPY --from=prod /app/node_modules ./node_modules
COPY --from=prod /app/packages ./packages
COPY --from=prod /app/services ./services
COPY --from=build /app/build/runtime ./
# The app's version labels the image: the app reads dev.codercoco.cohost.version from a running container to tell a stack of
# another version (control-plane CTRL-STACK-067), and the source label links the published package to the repository. A build
# names the version or fails. Taken after the copies, so a new version reuses every layer above. @spec DEPLOY-IMG-016
ARG VERSION
RUN test -n "$VERSION" || { echo "the build argument VERSION is required: the cohost version this image is built at" >&2; exit 1; }
LABEL dev.codercoco.cohost.version="${VERSION}" \
      org.opencontainers.image.version="${VERSION}" \
      org.opencontainers.image.source="https://github.com/CoderCoco-Studios/cohost"
# The unit's projection is bind-mounted at /app/config at runtime, and the Compose file's command names that folder with
# --config-dir (see docker-compose.yml); this default command names none, so it reads /app/config, `config` under the
# image's working directory. @spec DEPLOY-IMG-002
CMD ["sh", "-c", "exec node services/${SERVICE}/dist/index.js"]
