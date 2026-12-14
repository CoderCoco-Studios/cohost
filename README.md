# cohost

A locally hosted AI VTuber co-host for your stream. It watches your game
through OBS, reads Twitch chat, sits in your Discord voice channel, remembers
people and running jokes across streams, and drives a 2D (VTube Studio) or 3D
(VRM / VMC) avatar. Every piece is its own container on a Redis bus, so nothing
is monolithic and anything can be swapped.

## Quick start

cohost runs as an installed app: download the AppImage from the
[latest release](https://github.com/CoderCoco-Studios/cohost/releases/latest)
and follow [Your first run](https://coder-coco.mintlify.app/cohost/guide/install/first-run).
This quick start runs it from a development checkout instead.

Try it with no accounts: no Twitch, Discord, OBS, GPU or API key. You need
Linux or WSL2 (Ubuntu or Debian). The installer sets up Docker and mise, which
installs the project's Node, pnpm, Rust, Zig and Python, then builds cohost
and its app. It may ask you to log out and back in once; run it again after
that. When it finishes, open a new shell so mise is active, and run the last
line there.

```bash
git clone https://github.com/CoderCoco-Studios/cohost.git
cd cohost
./scripts/install.sh
mise run app
```

In a checkout, `mise run app` is the one command that operates cohost:
everything else is done in its window (the first run, and the first after an update, builds the
app and takes minutes). The window walks through first-run setup: it creates
the settings store, sets the control token, cohost's one lock, and shows the
recovery key. Keep both in your password manager. With no window it prints an
unlock link, `Unlock this browser: http://127.0.0.1:3000/unlock?n=...`, for a
browser on the same machine. Press Launch, which builds the images from the
checkout and downloads the models. To reach mock mode, edit no file: on the
Services screen, press Start (or Restart) on `chat`, `memory`, `cortex` and `voice` and switch on
**Isolated** in each dialog, which gives each a stand-in backend.
For real accounts, follow
[Install for real](https://coder-coco.mintlify.app/cohost/guide/install/real-install).

## Documentation

The docs live in `mintlify/` and are published at
[coder-coco.mintlify.app/cohost](https://coder-coco.mintlify.app/cohost/).
Preview them locally with `mise run docs:mintlify`.

- [What is cohost?](https://coder-coco.mintlify.app/cohost/start/what-is-cohost)
- [What you need](https://coder-coco.mintlify.app/cohost/guide/install/prerequisites)
- [Developer setup](https://coder-coco.mintlify.app/cohost/advanced/dev-setup)
- [How specs work](https://coder-coco.mintlify.app/cohost/project/spec-driven)

The same docs are also on [GitHub Pages](https://codercoco-studios.github.io/cohost/).

## License

AGPL-3.0-only, with a commercial licence available from CoderCoco. See
[LICENSE](LICENSE), [COMMERCIAL.md](COMMERCIAL.md) and
[CONTRIBUTING.md](CONTRIBUTING.md).
