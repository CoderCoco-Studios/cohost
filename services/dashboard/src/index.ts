/**
 * dashboard — a host process (`mise run dashboard`), http://localhost:3000
 *
 * - Live feed of everything on the bus, brain status, avatar preview
 * - Stack panel: Launch / Stop / Restart-all for the Compose stack, and per-service control, behind the one lock (the control token)
 * - Audio sink: plays the co-host's voice. Add http://<ai-pc-ip>:3001/?sink=1 (by IP address, or by a name listed in dashboard.allowed_hosts; DASH-HOST-009) as an OBS Browser Source
 *   (with "control audio via OBS") and the voice lands on stream with no virtual cables.
 * - Mute / unmute / make it say something / wipe context
 * - Settings, credentials and the personality, read from and written to the settings store
 *
 * Two listeners: the full surface on the `--host` address (default 127.0.0.1) and a LAN listener on all interfaces
 * that serves only the sink page and its audio.
 *
 * The entry first reads its arguments (`--host <address>`, `--advanced`, `--open`; DASH-SRV-CTRL-012), then opens the settings store (running config recovery mode while it cannot be used, `recovery.ts`) and then makes one
 * call to the shared bootstrap with the store's configuration; the service itself is `service.ts`.
 */
import { createLogger } from "@cohost/config";
import { runService } from "@cohost/shared";
import { dashboardService } from "./service.js";
import { startDashboard } from "./recovery.js";
import { firstOnly, openInBrowser } from "./opener.js";
import { parseDashboardArgs } from "./args.js";

// An argument the dashboard does not take ends the process before the settings store is opened or anything is bound.
// @spec DASH-SRV-CTRL-012
const parsed = parseDashboardArgs(process.argv.slice(2));
if (!parsed.ok) {
  process.stderr.write(`dashboard: ${parsed.why}\n${parsed.usage}\n`);
  process.exit(2);
}
const { host, advanced } = parsed.flags;

/** `mise run dashboard --open`: the start unlock link goes to the browser opener once the listener is bound (DASH-SHELL-UNL-014). */
// @spec DASH-SHELL-UNL-014
// One opener for the whole process: recovery mode and the normal mode after it share it, so only the first line is opened.
const open = parsed.flags.open ? firstOnly((url: string, warn: (msg: string) => void): void => { void openInBrowser(url, { warn }); }) : undefined;

// @spec DASH-SRV-HTTP-016, DASH-HOST-RCV-001
await startDashboard({
  host, advanced,
  makeLog: () => createLogger("dashboard"),
  ...(open ? { open } : {}),
  run: async (store, cfg) => {
    const svc = dashboardService({ store, flags: { host, advanced }, ...(open ? { open } : {}) });
    // The dashboard supplies its own configuration, so it waits for no credentials message (shared-runtime SHARED-BOOT-001).
    await runService({ service: "dashboard", health: svc.health, main: svc.main, log: createLogger("dashboard"), loadConfig: () => cfg });
  },
});
