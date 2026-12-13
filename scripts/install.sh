#!/usr/bin/env bash
# cohost installer — Ubuntu/Debian (native) and WSL2.
#   ./scripts/install.sh    # install Docker, the NVIDIA toolkit and the project's toolchain, then build cohost and its desktop app
# It takes no flag and operates nothing: no Docker Compose command, no image of the stack, no container, no probe, and the
# settings store is never opened. `mise run app` does the rest: its first run sets cohost up and its Launch pulls and starts
# the stack.  @spec DEPLOY-INST-020
set -euo pipefail

cd "$(dirname "$0")/.."
ROOT=$(pwd)

log()  { printf '\033[1;32m==>\033[0m %s\n' "$*"; }
warn() { printf '\033[1;33m!!\033[0m %s\n' "$*"; }
die()  { printf '\033[1;31mxx\033[0m %s\n' "$*"; exit 1; }

# ---------------------------------------------------------------- leftover .env  @spec DEPLOY-INST-018
# begin leftover-env
# cohost reads no .env, but Compose applies one from the checkout: stop before anything else with the control plane's own
# refusal (control-plane CTRL-STACK-037), naming the path and never reading the file.
refuse_leftover_env() {
  if [[ -e "$ROOT/.env" || -L "$ROOT/.env" ]]; then
    die "$ROOT/.env exists: cohost reads no .env and Compose would apply it; delete it"
  fi
}
# end leftover-env
refuse_leftover_env

# ---------------------------------------------------------------- detect env  @spec DEPLOY-INST-001
IS_WSL=0
if grep -qi microsoft /proc/version 2>/dev/null; then IS_WSL=1; fi
. /etc/os-release || die "cannot read /etc/os-release"
case "${ID:-}" in
  ubuntu|debian) ;;
  *) warn "Tested on Ubuntu/Debian; you're on ${ID:-unknown}. Continuing anyway." ;;
esac
log "Platform: $PRETTY_NAME  (WSL2: $IS_WSL)"

HAS_NVIDIA=0
if command -v nvidia-smi >/dev/null 2>&1 && nvidia-smi >/dev/null 2>&1; then
  HAS_NVIDIA=1
  log "NVIDIA GPU: $(nvidia-smi --query-gpu=name,memory.total --format=csv,noheader | head -1)"
elif [[ $IS_WSL -eq 1 ]]; then
  warn "nvidia-smi not found in WSL. Install the NVIDIA Windows driver (it exposes CUDA to WSL2) and re-run."
else
  warn "No NVIDIA GPU detected — stack will run CPU-only (slow but functional)."
fi

# ---------------------------------------------------------------- docker  @spec DEPLOY-INST-002, DEPLOY-INST-010
if ! command -v docker >/dev/null 2>&1; then
  if [[ $IS_WSL -eq 1 ]]; then
    warn "Docker not found. On WSL the easiest path is Docker Desktop for Windows with the WSL2 backend"
    warn "enabled for this distro (Settings > Resources > WSL integration). Installing docker-ce in-distro instead..."
  fi
  log "Installing docker-ce"
  sudo apt-get update -qq
  sudo apt-get install -y -qq ca-certificates curl gnupg
  sudo install -m 0755 -d /etc/apt/keyrings
  curl -fsSL "https://download.docker.com/linux/$ID/gpg" | sudo gpg --dearmor -o /etc/apt/keyrings/docker.gpg
  sudo chmod a+r /etc/apt/keyrings/docker.gpg
  echo "deb [arch=$(dpkg --print-architecture) signed-by=/etc/apt/keyrings/docker.gpg] https://download.docker.com/linux/$ID $VERSION_CODENAME stable" \
    | sudo tee /etc/apt/sources.list.d/docker.list >/dev/null
  sudo apt-get update -qq
  sudo apt-get install -y -qq docker-ce docker-ce-cli containerd.io docker-buildx-plugin docker-compose-plugin
  sudo usermod -aG docker "$USER" || true
  if [[ $IS_WSL -eq 1 ]]; then sudo service docker start || true; else sudo systemctl enable --now docker; fi
  # This shell does not have the new group yet, so the app build below, which runs in a container, would fail.
  die "Installed Docker and added $USER to the docker group — log out and back in, then re-run ./scripts/install.sh."
fi
docker compose version >/dev/null 2>&1 || die "docker compose plugin missing"

# ---------------------------------------------------------------- nvidia container toolkit  @spec DEPLOY-INST-003
if [[ $HAS_NVIDIA -eq 1 ]] && ! docker info 2>/dev/null | grep -qi nvidia; then
  if [[ -f /usr/share/keyrings/nvidia-container-toolkit-keyring.gpg ]] || command -v nvidia-ctk >/dev/null 2>&1; then
    log "nvidia-container-toolkit present"
  else
    log "Installing nvidia-container-toolkit"
    curl -fsSL https://nvidia.github.io/libnvidia-container/gpgkey \
      | sudo gpg --dearmor -o /usr/share/keyrings/nvidia-container-toolkit-keyring.gpg
    curl -fsSL https://nvidia.github.io/libnvidia-container/stable/deb/nvidia-container-toolkit.list \
      | sed 's#deb https://#deb [signed-by=/usr/share/keyrings/nvidia-container-toolkit-keyring.gpg] https://#g' \
      | sudo tee /etc/apt/sources.list.d/nvidia-container-toolkit.list >/dev/null
    sudo apt-get update -qq && sudo apt-get install -y -qq nvidia-container-toolkit
  fi
  sudo nvidia-ctk runtime configure --runtime=docker >/dev/null
  if [[ $IS_WSL -eq 1 ]]; then sudo service docker restart || true; else sudo systemctl restart docker; fi
fi

# ---------------------------------------------------------------- GPU runtime  @spec DEPLOY-INST-019
# begin gpu-runtime
# Launch decides the GPU overlay from stack.gpu; at `auto` it looks for an `nvidia` runtime in `docker info` (control-plane
# CTRL-STACK-033). A GPU Docker still does not list warns here, with the setting that turns the overlay on regardless.
check_gpu_runtime() {
  [[ $HAS_NVIDIA -eq 1 ]] || return 0
  if ! docker info --format '{{json .Runtimes}}' 2>/dev/null | grep -q '"nvidia"'; then
    warn "Docker lists no nvidia runtime, so the GPU overlay will not be detected automatically (stack.gpu auto). Setting stack.gpu to on in the Stack section of the app's Settings screen turns it on."
  fi
}
# end gpu-runtime
check_gpu_runtime

# ---------------------------------------------------------------- system prerequisites  @spec DEPLOY-TOOL-004
# curl and ca-certificates fetch mise; gnupg verifies its signed checksums; libatomic1 is loaded by the Node binary. Nothing else is installed system-wide
# for the project's toolchains: those come from mise.toml, per project.
need_apt=()
command -v curl >/dev/null 2>&1 || need_apt+=(curl)
command -v gpg >/dev/null 2>&1 || need_apt+=(gnupg)
[[ -f /etc/ssl/certs/ca-certificates.crt ]] || need_apt+=(ca-certificates)
# The official Node binary mise installs links libatomic.so.1 dynamically, and mise cannot provide a system library.
# grep reads the cache through a process substitution, not a pipe: under pipefail, grep -q stopping at the first
# match would end a long ldconfig listing with SIGPIPE (141) and libatomic would read as missing.
ldcache() { /sbin/ldconfig -p 2>/dev/null || ldconfig -p 2>/dev/null; }
grep -q 'libatomic\.so\.1 ' < <(ldcache) || need_apt+=(libatomic1)
if [[ ${#need_apt[@]} -gt 0 ]]; then
  log "Installing ${need_apt[*]}"
  sudo apt-get update -qq
  sudo apt-get install -y -qq "${need_apt[@]}"
fi

# ---------------------------------------------------------------- mise and the toolchains  @spec DEPLOY-INST-004, DEPLOY-INST-009, DEPLOY-INST-014
# mise is one per-user binary, ~/.local/bin/mise, at the release mise.toml's min_version names, and is always run
# by its full path, so an older mise elsewhere on the path is never used. It installs Node, pnpm, Rust (from
# rust-toolchain.toml), Zig, Python and watchexec per project from mise.lock; no version of any of them is named here.
# begin mise-setup
MISE="$HOME/.local/bin/mise"
# The release mise.toml's min_version names, read as text (mise may not exist yet).
mise_min_version() { sed -n 's/^min_version[[:space:]]*=[[:space:]]*"\([^"]*\)".*/\1/p' mise.toml | head -n 1; }
# ensure_mise: unless ~/.local/bin/mise is that release, fetch and verify it (scripts/fetch-mise.sh, DEPLOY-TOOL-020).
ensure_mise() {
  local want have
  want=$(mise_min_version)
  [[ -n "$want" ]] || die "cannot read min_version from mise.toml"
  have=$("$MISE" --version 2>/dev/null | awk '{ print $1 }' || true)
  if [[ "$have" == "$want" ]]; then
    log "mise $want is installed ($MISE)"
    return 0
  fi
  log "Installing mise $want to $MISE (signature and checksum verified)"
  "$ROOT/scripts/fetch-mise.sh" "$want" "$MISE" || die "installing mise $want failed (see the message above)"
}
# end mise-setup
ensure_mise
"$MISE" trust "$ROOT/mise.toml" || die "mise trust failed for $ROOT/mise.toml"
log "Installing the project's toolchains (mise install --locked)"
"$MISE" install --locked || die "mise install --locked failed (see the error above)"
# From here on, node, pnpm and cargo are the ones mise.toml selects, whatever the host has on its path.
eval "$("$MISE" activate bash --shims)"

# begin shell-activate
# Add the mise activate line to the login shell's rc file, so a new shell gets the project's tools and tasks.
# @spec DEPLOY-INST-016
activate_shell() {
  local shell_name rc line
  shell_name=$(basename "${SHELL:-}")
  case "$shell_name" in
    zsh) rc="$HOME/.zshrc" ;;
    bash) rc="$HOME/.bashrc" ;;
    *)
      log "Add this line to your shell's startup file so it activates mise (replace <shell> with your shell's name):"
      echo "  eval \"\$(~/.local/bin/mise activate <shell>)\""
      return 0
      ;;
  esac
  line="eval \"\$(~/.local/bin/mise activate $shell_name)\""
  if [[ -f "$rc" ]] && grep -q 'mise activate' "$rc"; then
    return 0
  fi
  printf '\n# mise: per-project toolchains and tasks (added by cohost scripts/install.sh)\n%s\n' "$line" >>"$rc"
  log "Added the mise activate line to $rc (open a new shell for it to apply)"
}
# end shell-activate
activate_shell

# ---------------------------------------------------------------- build  @spec DEPLOY-INST-007, DEPLOY-INST-012, DEPLOY-INST-014
# begin build
# task_failed <status> <message>: stops the installer with the failed task's own status.
task_failed() {
  printf '\033[1;31mxx\033[0m %s\n' "$2"
  exit "$1"
}
# Everything the first `mise run app` runs is built here. The build task's install dependency runs
# pnpm install --frozen-lockfile (a lockfile mismatch stops here with pnpm's own error, never a non-frozen install, like CI
# and the Dockerfile), then the native addons and the desktop audio helper (Rust linked through Zig, both from mise.toml),
# tsc -b and the dashboard UI; app:build builds the desktop app's AppImage in its own build container.
# @spec DEPLOY-INST-007
build_all() {
  local status=0
  log "Building the workspace (mise run build)"
  "$MISE" run build || status=$?
  [[ $status -eq 0 ]] || task_failed "$status" "mise run build failed (see the error above); a pnpm-lock.yaml mismatch is fixed in the repository, never by a non-frozen install."
  log "Building the desktop app (mise run app:build)"
  "$MISE" run app:build || status=$?
  [[ $status -eq 0 ]] || task_failed "$status" "mise run app:build failed (see the error above)."
}
# end build
build_all
# The docs the app serves. A failure is a warning: the app still starts and shows a not-built page.
# @spec DEPLOY-INST-015
log "Building the docs site (mise run docs:build)"
"$MISE" run docs:build || warn "mise run docs:build failed (see above); the app serves a 'docs not built' page until it succeeds. Continuing."

# ---------------------------------------------------------------- next steps  @spec DEPLOY-INST-008, DEPLOY-INST-011
# begin next-steps
# @spec DEPLOY-INST-008, DEPLOY-INST-011
print_next_steps() {
  local shell_name
  shell_name=$(basename "${SHELL:-}")
  case "$shell_name" in zsh|bash) ;; *) shell_name="<shell>" ;; esac
  cat <<EOF

Done. Next:
  1. Open a new shell, so the mise activate line applies and the project's tools and tasks are on its path,
     or activate mise in this one:  eval "\$(~/.local/bin/mise activate ${shell_name})"
  2. mise run app

mise run app is the one command that operates cohost. Its window walks through first-run setup, where the control token
and the recovery key are shown once: keep both in your password manager. Then press Launch: it pulls the images and the
models and starts the stack, which takes a long while the first time; the app's build log shows the progress.
mise run app --host <address> makes the dashboard reachable from another machine; the app's start output shows the
address it listens on.

For developers, the dev loop without Docker for the TS services:
  mise run app --advanced                 # then start the infrastructure units on the app's Services screen:
                                          #   redis postgres ollama tts stt (--advanced lets redis and postgres be started there)
  mise run dev                            # every service, rebuilt and restarted when its code changes
  mise watch --restart dev:<service>      # or one service, e.g. dev:cortex

Check this machine's system prerequisites (Docker, the GPU runtime, git, curl, glibc) at any time:
  mise run doctor
EOF
}
# end next-steps
print_next_steps
