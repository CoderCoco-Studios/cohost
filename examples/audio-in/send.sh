#!/bin/sh
# Send one WAV clip to cohost's ears `http` source with curl, print the reply, and exit 0 only on a 200.
#   mise run example:audio-send:sh -- <file> [<url>]
#   (default url http://127.0.0.1:8765/audio)
# The ears listener key, which the app shows on the Store page under Settings, comes on standard input. Run from a terminal with nothing piped in, the script asks for it without
# echo. The key is never an argument of a command, so it does not show in the process list.
if [ "$#" -lt 1 ] || [ "$#" -gt 2 ]; then
  echo "usage: sh send.sh <file> [<url>]" >&2
  exit 2
fi
file="$1"
url="${2:-http://127.0.0.1:8765/audio}"

# The listener key: asked for without echo on a terminal, read from standard input to its end otherwise.
if [ -t 0 ]; then
  trap 'stty echo; exit 130' INT TERM
  stty -echo
  printf 'ears listener key: ' >&2
  IFS= read -r key
  stty echo
  trap - INT TERM
  echo >&2
else
  key="$(cat)"
fi
key="$(printf '%s' "$key" | tr -d '[:space:]')"
if [ -z "$key" ]; then
  echo "send.sh: no listener key on standard input: the app's Store page, under Settings, shows the listener key" >&2
  exit 1
fi

# region send
reply="$(mktemp)"
# curl reads the Authorization header from its standard input (-H @-); printf is the shell's own, so no command line holds the key.
status="$(printf 'Authorization: Bearer %s\n' "$key" | curl -sS -o "$reply" -w '%{http_code}' -X POST \
  -H 'content-type: audio/wav' -H @- --data-binary "@$file" "$url")" || { rm -f "$reply"; exit 1; }
cat "$reply"
echo
rm -f "$reply"
[ "$status" = "200" ]
# endregion send
