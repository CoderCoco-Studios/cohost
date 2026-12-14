---
node: high-level-design
---

# Decision: cohost runs as an installed app, with no checkout

## Context

Today cohost runs only from a git checkout. The desktop app resolves one workspace root (`COHOST_APP_ROOT`, set by `mise run app`, or the nearest `pnpm-workspace.yaml` above the working directory) and reads everything below it at runtime:

| What | Where in the checkout | Used for |
| --- | --- | --- |
| Dashboard UI | `services/dashboard/dist-ui` | Served per request (DSRV-LOC-009, DESK-BLD-012) |
| Docs site | `docs/.vitepress/dist` | Served per request |
| Seed configuration | `config/*.example.*` | Copied into a new settings store (DSRV-LOC-005) |
| Data | `data/` (store, backups, projections, control files, logs, memory, chat, avatar) | Everything the app and the containers write |
| Compose files | `docker-compose.yml`, `docker-compose.gpu.yml` | Every Compose command, run with the checkout as its working directory |
| Container files | `docker/tts-pocket/entrypoint.sh` (bind mount), `docker/stt-nemotron/`, `docker/stt-kyutai/` (build contexts) | Engine containers |
| Desktop audio helper | `target/release/cohost-desktop-audio` | The helper the app starts (DSRV-HLP-002) |
| Service images | the root `Dockerfile` with the whole source tree as its context | 16 cohost services, built on every Launch (`up -d --build`) |

The master key already lives outside the checkout (`~/.config/cohost`). No cohost image is published: the workflows build and test, and none of them pushes an image.

The owner wants cohost to be a program that is installed and launched: "a binary that is installed that someone launches to load the app". A checkout stays the way cohost is developed, but running cohost must not need one, on Linux first and on Windows later. This widens the HLD's Target Users, which today say that packaging cohost for other streamers is not a goal.

## Decision Elements

Gates:

- **No checkout at runtime** (owner direction). An option in which the installed app reads a file from a git checkout, needs mise, pnpm, Node or a Rust toolchain on the host, or builds a cohost service image from source fails.
- **One code path for development and release** (owner direction: the checkout still runs cohost for development). An option in which the checkout and the install run different server code, as opposed to the same code over different locations, fails.
- **Every Compose command is built by the one argv builder** (inherited, [config in one place](config-in-one-place.md)).
- **The app is the one operator surface** (inherited, [one operator surface](one-operator-surface.md)). Installing is a command; operating the installed app is not.
- **Works on Windows later without a redesign** (owner direction). The layout must have a Windows form that needs no new concept.

Weighted criteria:

- **Install and update are one artifact per platform** (major): what a user downloads is one file.
- **A release is reproducible and pinned** (major): an installed app of version X runs the images of version X, and nothing else.
- **Development stays fast** (moderate): a change to a service, the UI or the docs is picked up by `mise run app` without a release.
- **Less new machinery** (moderate): the packaging the project already has (Tauri's bundler, GitHub Actions, Compose) does the work.

## Options in the Domain

### Everything compiled into one binary

The UI, the docs site, the seed files, the Compose files and the container files are embedded in the executable, which writes the Compose and container files out at start. A true single executable, but the audio helper is a second executable anyway, a docs change rebuilds the app, and development needs a second path that reads the checkout instead of the embedded copy, which fails the one-path gate unless development also rebuilds on every UI change.

### The app downloads its files on first run

A small binary fetches a versioned bundle from the release on first start. It needs a network at first launch, its files can drift from the binary's version, and it adds a download and verification step the bundler already solves.

### A resources folder beside the app (chosen)

The installer carries a resources folder next to the executable. The app finds it from its own location. A checkout is laid out as the same set of named locations, so development runs the same code over the checkout.

## Selection

A resources folder beside the app (owner decision). It is the only option that passes the one-path gate without a rebuild per change, and Tauri's bundler already places a resources folder for every target cohost will ship (AppImage now, Windows later).

## Design

### Two folders: resources and data

The app works with two folders and no workspace root.

**Resources** are read-only and ship with the app:

| Name | Installed location (under the resources folder) | Checkout location |
| --- | --- | --- |
| UI | `ui/` | `services/dashboard/dist-ui/` |
| Docs | `docs/` | `docs/.vitepress/dist/` |
| Seed | `seed/` | `config/` |
| Compose | `compose/` (`docker-compose.yml`, `docker-compose.gpu.yml`) | the repository root |
| Container files | `docker/` (`tts-pocket/entrypoint.sh`, `stt-nemotron/`, `stt-kyutai/`) | `docker/` |
| Helper | beside the app's executable | `target/release/` |

Where the resources folder is: on Linux, Tauri's resource directory (`$APPDIR/usr/lib/cohost` inside the AppImage); on Windows, the executable's directory. The app computes this from its own executable path, without the window layer, so a headless start finds it too.

The checkout layout is used when, and only when, `COHOST_APP_ROOT` names a directory (as `mise run app` already sets it). There is no walk up from the working directory: the `pnpm-workspace.yaml` search is removed. An installed app ignores where it is started from.

**Data** is writable and per user, and is the same folder in an install and in a checkout:

- Linux: `$XDG_DATA_HOME/cohost`, else `~/.local/share/cohost`.
- Windows: `%LOCALAPPDATA%\cohost`.

Everything now under `<checkout>/data` moves below it unchanged (store, backups, projections, control files, logs, memory, chat, avatar). The master key stays where it is. A test run keeps its own temporary data folder as now (DSRV-LOC-019, -020).

The existing data under a checkout is not migrated: cohost is pre-alpha. The owner moves their `data/` folder once by hand, and the guide says where the data now lives.

### Compose

Compose runs from a copy of its files in the data folder (below), as its project directory, with the files named relative to it. The bind mounts that point at data (the logs folder and the rest) name the data folder through a variable the app sets on every Compose command (for example `COHOST_DATA_DIR`), so the same Compose file works whatever the two folders are.

No container mounts a path inside the resources folder. An AppImage's resources live in a mount or an unpacked cache whose path changes on every start and that the Docker daemon may not be able to read, and the stack outlives the app (DESK-PROC-005), so a container bound to the old path would break. Before every Compose command the app copies the Compose files and the container files from the resources into `<data>/runtime/<version>/` (rewriting them when that version's copy is missing or differs) and runs Compose from that copy. Build contexts are sent by the Compose client, so they are read from the copy too.

Service images:

- **The installed Compose file names published images only**: `ghcr.io/codercoco-studios/cohost-<service>:<version>@sha256:<digest>`, one per cohost service, version and digest written in by the release workflow. It has no `build:` section for a cohost service, and Launch runs `up` without `--build` for them.
- **The checked-in Compose file** names each cohost service's image as `ghcr.io/codercoco-studios/cohost-<service>:${COHOST_VERSION}`; the release workflow writes the installed copy with the version and the digest filled in. Only linux/amd64 images are published (the supported hosts are x86-64 with an NVIDIA GPU); another architecture is a later change.
- **A development overlay** (`docker-compose.build.yml`, checkout only) adds the `build:` sections with the checkout as context and overrides each `image:` with a local name (`cohost-<build>:dev`), so a local build never takes the published name. The app passes it, with `--build`, only in the checkout layout. Development keeps building images from the working tree.
- **The three engine images built from other projects' sources** (`tts-pocket`, `stt-nemotron`, `stt-kyutai`) are not published until their licences have been checked for redistribution. Until then they are built on the user's machine from the resources' `docker/` contexts (and `tts-pocket`'s git URL), exactly as now; selecting one of those engines is the one case where an installed app builds an image. Publishing them later changes only their Compose entries.

### Launch, Rebuild and versions in an install

- **Launch** in an install pulls the published images it does not have and starts the stack; the stack card reports the pull as its own phase, as it reports a build in a checkout.
- **Rebuild** in an install pulls the published images again, recreates the containers whose image changed, and builds the three locally built engine images as now. In a checkout it is unchanged.
- **A stack from another version.** The stack keeps running when the app quits (DESK-PROC-005), so after the app is updated the running containers can be of the previous version. Every cohost image carries its version as a label. When the app starts, or attaches to a running stack, and a cohost container's version differs from the app's, the stack card says so and offers Launch, which recreates the stack on the app's version. The app does not recreate it unasked.

### Publishing images

A release is a git tag `v<version>`, where the version is the workspace version (DEPLOY-REPO-009). The owner starts the release workflow by hand; it decides the version, pushes the tag and then, for that tag:

1. builds each cohost service image from the root `Dockerfile` (one image per distinct build, so services that share one build share one image) and pushes it to GHCR under the organization, tagged with the version, with the repository's own token (`packages: write`). Each image carries the `org.opencontainers.image.source` label naming the repository, so its package is linked to the repository and, by the organization's package setting, takes the repository's public visibility; no token beyond the repository's own and no manual step is needed. The workflow then pulls one pushed image with no credentials and fails the release if that pull is refused;
2. writes the pushed digests into the installed Compose file;
3. builds the app bundle (the AppImage, with the resources folder) from that Compose file and the built UI and docs;
4. attaches the AppImage to a draft GitHub Release for the tag, which the owner publishes.

A tag whose images fail to build or push publishes no AppImage.

### What the bundle carries

The AppImage carries the resources folder and the helper. This reverses DESK-BLD-011 and DESK-BLD-012 (the AppImage carries neither the UI nor the docs). In a checkout, `mise run app` keeps building the UI, docs and helper into their checkout locations and runs the AppImage with `COHOST_APP_ROOT`, so the AppImage's own resources are not used there.

## Consequences

What it obliges downstream (each in its own segment, through the usual HLD → LLD → EARS → tests → code cascade):

- **HLD.** Target Users: an install, not a checkout, is how cohost is run, and other streamers can install it (packaging stops being a non-goal). The data folder and the published images enter the system design. Non-Goal 7 (not Windows-native) is untouched by this decision; Windows is a later decision of its own.
- **dashboard-server (DSRV-LOC).** Locations become resources plus data, with the two layouts above; the workspace-root walk-up and the `data/` default under the root are removed; the helper's path follows the layout (DSRV-HLP-002).
- **config (CFG-DIR).** The data folder's default moves to the per-user folder.
- **control-plane.** Compose's project directory, the data variable, the development overlay and when `--build` is passed (CTRL-STACK).
- **desktop-app (DESK-BLD, DESK-PROC).** The bundle carries the resources; `COHOST_APP_ROOT` selects the checkout layout and is no longer required for an install to start.
- **deployment.** The Compose files' image names and variables, the development overlay, the release workflow and GHCR publishing, the installer's role (it sets up a development checkout; it is no longer how cohost is run), and the guide's install page.
- **docs-site.** An install page for the AppImage, and where the data lives.

What it forecloses: running an installed cohost of one version against service images of another; and, for the three engine images, an install that needs no image build until their licences are cleared.

## Left open

- Licences of `tts-pocket`, `stt-nemotron` and `stt-kyutai` for publishing their images.
- Other Linux packages (`.deb`) and the Windows installer: later decisions. This one gives each a resources folder by construction.
- Updates (checking for a newer release): out of scope.
- Signing the AppImage and the images: out of scope until there are other users.
