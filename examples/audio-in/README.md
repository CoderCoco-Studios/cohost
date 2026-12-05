# Audio in

Clients that send a clip to the ears `http` source, and two scripts that
convert a recording into the WAV ears reads without resampling.

| Path | What it is |
| --- | --- |
| `send_clip.py` | Python 3 client, standard library only |
| `send-clip.ts` | TypeScript client, Node built-ins only; runs with `node` on Node 22.18 or later |
| `send.sh` | The same request with `curl` |
| `to-wav-sox.sh` | Converts any audio `sox` reads to 16 kHz mono 16-bit WAV |
| `to-wav-ffmpeg.sh` | The same with `ffmpeg` |

Each client sends the ears listener key as its bearer. The key comes on the
client's standard input: `mise run config:listener-key` prints it from the
settings store, so pipe that into a client. You set no environment variable,
and the key is never an argument of a command. Run from the checkout, giving
the clip's path from the repository root:

```sh
mise run config:listener-key | mise run example:audio-send:py -- clip.wav
mise run config:listener-key | mise run example:audio-send:ts -- clip.wav
mise run config:listener-key | mise run example:audio-send:sh -- clip.wav
```

Run with nothing piped in, a client asks for the key without showing it. With
no key it exits 1. The control token is never given to a client.
The explanation is on the
[Send audio to ears page](https://codercoco-studios.github.io/cohost/advanced/extend/audio-in).
