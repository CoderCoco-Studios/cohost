import { createHash } from "node:crypto";

// What the AppImage smoke start must show (desktop-app DESK-BLD-014, DESK-BLD-015), apart from the process that is started, so that a test
// runs these rules over made-up observations.

/** The warning the app writes to standard error when it cannot open the window (DESK-HEAD-001, run.rs). */
export const HEADLESS_WARNING = "the window cannot be opened, so the app runs without one";

/** The status of an app that stopped on SIGTERM: 128 plus the signal number (DESK-PROC-010). */
export const SIGTERM_STATUS = 143;

export interface Observed {
  /** The status of `GET /health` on the full-surface listener; undefined when the request failed. */
  health: number | undefined;
  /** Everything the app wrote to standard error. */
  stderr: string;
  /** How the app ended after SIGTERM. */
  exit: { code: number | null; signal: string | null };
}

/** The reasons the smoke start fails; empty when it passes. */
export function smokeFailures(o: Observed): string[] {
  const out: string[] = [];
  if (o.health !== 200) out.push(`GET /health on the full-surface listener answered ${o.health ?? "nothing"}, not 200`);
  if (!o.stderr.includes(HEADLESS_WARNING)) out.push(`standard error holds no warning "${HEADLESS_WARNING}"`);
  if (o.exit.code !== SIGTERM_STATUS) out.push(`the app ended with status ${o.exit.code ?? "none"}${o.exit.signal ? ` (signal ${o.exit.signal})` : ""} after SIGTERM, not ${SIGTERM_STATUS}`);
  return out;
}

/**
 * What runs in the container: the AppImage unpacked (as extract-and-run does) and its `AppRun` run, with the directories its `AppRun` puts on
 * `PATH` (`usr/bin`, `usr/sbin`, `usr/games`, `bin`, `sbin`) that the bundle does not hold made, because a test run refuses a `PATH` entry it cannot resolve (the stack's executor, DSRV-LOC-001).
 * `$0` is the AppImage and the arguments are the app's. The container's `PATH` is the daemon's, which holds no `sh`, so the script names its own tools
 * and hands the app the daemon's `PATH` again (`AppRun` starts with `env bash` and calls `dirname` and `readlink` before it sets `PATH`, which the daemon's `PATH` cannot find: bash is named by path, and the few system tools it needs are linked into the unpacked `usr/bin`, a directory under the temporary directory, so the app's `PATH` still names nothing outside it).
 */
const UNPACK_AND_RUN = 'P=$PATH; PATH=/usr/bin:/bin; d=$(mktemp -d) && (cd "$d" && "$0" --appimage-extract >/dev/null && mkdir -p squashfs-root/usr/bin squashfs-root/usr/sbin squashfs-root/usr/games squashfs-root/bin squashfs-root/sbin && for t in dirname readlink basename cat sed grep uname id ls env; do ln -s "/usr/bin/$t" "squashfs-root/usr/bin/$t" 2>/dev/null || :; done) && PATH="$d/squashfs-root/usr/bin:$P" exec /bin/bash "$d/squashfs-root/AppRun" "$@"';

const quote = (s: string): string => `'${s.replace(/'/g, "'\\''")}'`;

/**
 * The script that stands in for the AppImage as the conformance daemon's binary: it runs the AppImage unpacked (no FUSE; see UNPACK_AND_RUN) in the build image,
 * on the host's network so the daemon reaches its ports, as the caller's user, with the daemon's environment and nothing else, and `exec`s
 * `docker run` so a signal reaches the app (`docker run` proxies it) and the app's status is the script's. The AppImage leaves some libraries
 * to the host (the graphics ones its webview loads), which the image holds and a bare CI runner does not; the runner installs nothing for it.
 * The container has no passwd entry for the caller, so the library would take the home directory from `HOME`, which the daemon points at its
 * temporary directory, and the location guard refuses a temporary directory that contains the home directory (DSRV-LOC-008): `HOME` is a
 * directory that does not exist, as the runner's own home is not under the daemon's. The daemon's `PATH` holds one fake directory, so the system directories come first: the daemon's fake `docker` must not be the one that runs the app.
 * `tmp` is the directory the daemon's files lie under, and the AppImage's directory is read-only inside.
 */
export function wrapperScript(appImage: string, image: string, tmp: string): string {
  const dir = appImage.slice(0, appImage.lastIndexOf("/"));
  return [
    "#!/bin/sh",
    'APP_PATH="$PATH"',
    'PATH="/usr/bin:/bin:$PATH"',
    "export PATH",
    'args=""',
    "for name in $(awk 'BEGIN { for (n in ENVIRON) print n }'); do",
    '  case "$name" in PATH|HOME|_|PWD|SHLVL|OLDPWD) ;; *) args="$args --env $name" ;; esac',
    "done",
    `exec docker run --rm --network host --user "$(id -u):$(id -g)" --workdir "$PWD" --env PATH="$APP_PATH" --env HOME=/home/cohost-smoke --env APPIMAGE_EXTRACT_AND_RUN=1 $args \\`,
    `  --volume ${quote(tmp)}:${quote(tmp)} --volume ${quote(dir)}:${quote(dir)}:ro ${quote(image)} /bin/sh -c ${quote(UNPACK_AND_RUN)} ${quote(appImage)} "$@"`,
    "",
  ].join("\n");
}

/** Whether the files of an unpacked AppImage hold the webview's shared libraries (DESK-BLD-002): WebKitGTK and its JavaScript engine. */
export function bundlesWebview(files: string[]): boolean {
  const has = (re: RegExp) => files.some((f) => re.test(f));
  return has(/(^|\/)libwebkit2gtk-4\.1\.so(\.\d+)*$/) && has(/(^|\/)libjavascriptcoregtk-4\.1\.so(\.\d+)*$/);
}

/** The name of the build image `mise run app:build` makes from a Dockerfile (mise.toml: the first 16 hex digits of its SHA-256). */
export function imageTag(dockerfile: Buffer): string {
  return `cohost-app-build:${createHash("sha256").update(dockerfile).digest("hex").slice(0, 16)}`;
}
