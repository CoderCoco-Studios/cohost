#!/usr/bin/env bash
# One-command speech-path latency baseline (backlog item 6): real Kokoro TTS -> ears -> speaches STT ->
# salience -> cortex (Ollama) -> voice (Kokoro) -> mouth dry-run sink, then the latency report of the app's `GET /latency`.
# No Discord, OBS or accounts. Uses the GPU overlay when nvidia-smi works. Leaves the stack up; `--down` stops it.
# A developer's measuring rig, not a way to operate cohost: it runs plain `docker compose` itself, starts the app's windowless
# build (`target/release/cohost`, built by the task) over the user's data folder for the credentials delivery and the
# report, and stops that app when it exits. It needs a cohost that first-run setup has finished and never sets one up.
# Modes: `http` (default) posts whole clips to the http source; `connector` registers a test connector `perf` and
# streams the clip onto audio.in.perf at real time, then silence, so ears closes the utterance itself and the samples
# carry an `endpoint` row (scripts/dev/perf-connector.ts, CTRL-LAT-030). Which source ears listens to is set through
# COHOST_ISOLATION, because a plain EARS_SOURCES variable has no effect (CFG-ISO-009).
# Usage: mise run perf:baseline -- [--mode connector|http] [--runs N] [--kokoro-image REF] [--down]
set -euo pipefail
cd "$(dirname "$0")/../.."

RUNS=10; DOWN=0; MODE=http; KOKORO=ghcr.io/remsky/kokoro-fastapi-cpu:v0.10.0
while [ $# -gt 0 ]; do
  case "$1" in
    --runs) RUNS="$2"; shift 2 ;;
    --kokoro-image) KOKORO="$2"; shift 2 ;;
    --mode) MODE="$2"; shift 2 ;;
    --down) DOWN=1; shift ;;
    *) echo "usage: $0 [--mode connector|http] [--runs N] [--kokoro-image REF] [--down]" >&2; exit 2 ;;
  esac
done
# @spec CTRL-LAT-030, CTRL-LAT-031
case "$MODE" in
  http) COHOST_ISOLATION='{"EARS_SOURCES":"[http]","MOUTH_DRYRUN_ENABLED":"true"}' ;;
  connector) COHOST_ISOLATION='{"EARS_SOURCES":"[perf]","MOUTH_DRYRUN_ENABLED":"true"}' ;;
  *) echo "usage: $0 [--mode connector|http] [--runs N] [--kokoro-image REF] [--down]" >&2; exit 2 ;;
esac

# Compose would apply a .env in the checkout and Compose's own variables from the shell: refuse the one (the control plane's
# refusal, control-plane CTRL-STACK-037) and drop the others, so the baseline runs the files and profiles named here alone.
if [ -e .env ] || [ -L .env ]; then echo "$(pwd)/.env exists: cohost reads no .env and Compose would apply it; delete it" >&2; exit 1; fi
for v in $(compgen -e | grep '^COMPOSE_' || true); do unset "$v"; done

# The stack runs from the Compose files directly, with the profiles the baseline needs (ears, mouth) whatever the settings
# derive, so runs stay comparable. GPU overlay when nvidia-smi works.
files=(-f docker-compose.yml)
if nvidia-smi >/dev/null 2>&1; then files+=(-f docker-compose.gpu.yml); echo "GPU overlay on"; else echo "no GPU: numbers will not be representative"; fi
# The development overlay builds the application images from this checkout, as the app does in the checkout layout.
files+=(-f docker-compose.build.yml)
dc() { docker compose "${files[@]}" --profile ears --profile mouth "$@"; }
# TTS runs on the Kokoro CPU image, as in the recorded baseline (docs/high-level-design.md), so runs stay comparable. The
# GPU overlay's CUDA 12.8 build is unconfirmed on the owner's RTX 5080 (#235); pass --kokoro-image <ref> to measure it.
export KOKORO_IMAGE="$KOKORO" SPEACHES_IMAGE=""
export COHOST_ISOLATION
# The user's data folder, as the app finds it (config CFG-DIR-007), this checkout as the overlay's source and the workspace
# version: the Compose files need all three.
case "${XDG_DATA_HOME:-}" in /*) COHOST_DATA_DIR="$XDG_DATA_HOME/cohost" ;; *) COHOST_DATA_DIR="$HOME/.local/share/cohost" ;; esac
COHOST_SOURCE_DIR=$PWD
COHOST_VERSION=$(node -p 'require("./package.json").version')
export COHOST_DATA_DIR COHOST_SOURCE_DIR COHOST_VERSION

# down sees every container of the project only with every profile active, whatever an earlier run started.
if [ "$DOWN" = 1 ]; then docker compose "${files[@]}" --profile eyes --profile ears --profile mouth --profile discord --profile pocket --profile nemotron --profile kyutai down; exit 0; fi

# @spec DEPLOY-TOOL-030
NOT_SET_UP="cohost is not set up in this checkout: start the app with 'mise run app', finish its first-run setup, close it, and run this again"
# The app would create and seed a missing store: stop before a container or the app is started.
if [ ! -f "$COHOST_DATA_DIR/store/cohost.db" ]; then echo "$NOT_SET_UP" >&2; exit 1; fi

APP_PID=""; APP_LOG="$(mktemp)"; BASE=""
stop_app() {
  if [ -n "$APP_PID" ]; then kill -TERM "$APP_PID" 2>/dev/null || true; wait "$APP_PID" 2>/dev/null || true; APP_PID=""; fi
  rm -f "$APP_LOG"
}
# The app this script started is stopped on every exit, a failure included.
trap stop_app EXIT
# One member of a JSON answer on standard input, by path (`keys.stt_model.value`); nothing when it is absent.
json() { node -e 'let s="";process.stdin.on("data",(d)=>{s+=d}).on("end",()=>{let v;try{v=JSON.parse(s)}catch{return}for(const k of process.argv[1].split("."))v=v==null?undefined:v[k];if(v!==undefined)console.log(typeof v==="string"?v:JSON.stringify(v))})' "$1"; }
# Starts the windowless app over the user's data folder and waits until it answers `GET /health` at the address it prints.
start_app() {
  # COHOST_APP_ROOT names this checkout, so the app uses the checkout layout (desktop-app DESK-PROC-022).
  env -u COHOST_ISOLATION -u KOKORO_IMAGE -u SPEACHES_IMAGE COHOST_APP_ROOT="$PWD" target/release/cohost >"$APP_LOG" 2>&1 &
  APP_PID=$!
  for _ in $(seq 1 120); do
    if ! kill -0 "$APP_PID" 2>/dev/null; then
      wait "$APP_PID" 2>/dev/null || true; APP_PID=""
      cat "$APP_LOG" >&2
      echo "the app exited before it answered: an app already runs on this data directory; close the running app and run this again" >&2
      exit 1
    fi
    BASE="$(grep -oE 'http://(\[[0-9a-fA-F:.]+\]|[0-9A-Za-z.-]+):[0-9]+' "$APP_LOG" | head -1 || true)"
    if [ -n "$BASE" ] && curl -sf "$BASE/health" >/dev/null 2>&1; then
      # A store with no control token: the app is in setup mode and has no latency report to give.
      if [ "$(curl -s "$BASE/setup" | json active)" = true ]; then stop_app; echo "$NOT_SET_UP" >&2; exit 1; fi
      return 0
    fi
    sleep 1
  done
  cat "$APP_LOG" >&2
  echo "the app did not answer GET /health within 120 s" >&2
  exit 1
}
# The latency report of the app's `GET /latency?count=5000`: each entry of `lines`, unchanged.
report() {
  local answer
  answer="$(curl -s "$BASE/latency?count=5000")" || { echo "the app did not answer GET /latency" >&2; return 1; }
  printf '%s' "$answer" | node -e 'let s="";process.stdin.on("data",(d)=>{s+=d}).on("end",()=>{let v;try{v=JSON.parse(s)}catch{v=undefined}if(!v||!Array.isArray(v.lines)){console.error("GET /latency: "+(v&&v.detail?v.detail:s));process.exit(1)}for(const l of v.lines)console.log(l)})'
}

echo "== starting stack (first run pulls images and models: can take a long while)"
dc up -d --build
# The app delivers the credentials the started containers wait for (settings-store STORE-DLV-005).
echo "== starting the app (target/release/cohost) for the credentials and the latency report"
start_app
dc wait models >/dev/null 2>&1 || { echo "model pull failed: docker compose logs models" >&2; exit 1; }

STT_MODEL="$(curl -s "$BASE/config/ears" | json keys.stt_model.value || true)"; STT_MODEL="${STT_MODEL:-Systran/faster-whisper-small}"
echo "== waiting for stt/tts, downloading $STT_MODEL"
until curl -sf -XPOST "localhost:8000/v1/models/$STT_MODEL" >/dev/null 2>&1; do sleep 3; done

DIR="$(mktemp -d)"; CLIP="$DIR/clip.wav"
echo "== making a speech clip"
for _ in $(seq 1 40); do curl -sf localhost:8880/v1/audio/speech -H 'content-type: application/json' \
  -d '{"model":"kokoro","input":"Hey, what do you think about this game so far?","voice":"af_heart","response_format":"wav"}' -o "$CLIP" && break; sleep 3; done
[ -s "$CLIP" ] || { echo "tts never answered: docker compose logs tts" >&2; exit 1; }

if [ "$MODE" = http ]; then dc cp "$CLIP" ears:/tmp/clip.wav >/dev/null; fi
send() {
  if [ "$MODE" = connector ]; then
    mise run -q perf:connector "$CLIP"
    return
  fi
  dc exec -T ears node -e '
    const fs=require("fs");
    fetch("http://127.0.0.1:8765/audio",{method:"POST",headers:{"content-type":"audio/wav"},body:fs.readFileSync("/tmp/clip.wav")})
      .then(r=>console.log("ears:",r.status));'
}

echo "== cold run (models loading), mode $MODE"
send; sleep 40
echo; echo "######## COLD (1 sample)"; report || true

echo; echo "== $RUNS warm runs"
for i in $(seq 1 "$RUNS"); do send; sleep 15; done
echo; echo "######## ALL ($((RUNS + 1)) samples; first is cold)"; report
echo; echo "Stack still up. Stop it: scripts/dev/perf-baseline.sh --down"
