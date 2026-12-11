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
 * The script that stands in for the AppImage as the conformance daemon's binary: it unpacks and runs the AppImage (no FUSE on a CI runner) and
 * `exec`s it so a signal reaches the app. The daemon's `PATH` holds one fake directory, so the system directories are appended for the
 * AppImage's own shell script.
 */
export function wrapperScript(appImage: string): string {
  const quoted = `'${appImage.replace(/'/g, "'\\''")}'`;
  return `#!/bin/sh\nPATH="$PATH:/usr/bin:/bin"\nAPPIMAGE_EXTRACT_AND_RUN=1\nexport PATH APPIMAGE_EXTRACT_AND_RUN\nexec ${quoted} "$@"\n`;
}

/** Whether the files of an unpacked AppImage hold the webview's shared libraries (DESK-BLD-002): WebKitGTK and its JavaScript engine. */
export function bundlesWebview(files: string[]): boolean {
  const has = (re: RegExp) => files.some((f) => re.test(f));
  return has(/(^|\/)libwebkit2gtk-4\.1\.so(\.\d+)*$/) && has(/(^|\/)libjavascriptcoregtk-4\.1\.so(\.\d+)*$/);
}
