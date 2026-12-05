import type http from "node:http";
import { handleUnlock, hasSession, pass, pathOf, UnlockLinks, type Gate } from "./access.js";
import { EventPayloads, LineId, type Bus, type BusEvent, type Publisher } from "@cohost/bus";
import { findWorkspaceRoot, urls, type Logger, configSection } from "@cohost/config";
import { personalityUnits, writeProjections, type Store } from "@cohost/store";
import { SERVICE_MANIFEST, unitDescriptors, type ServiceController, type ServiceHealth, type StackActionKind, type StartMode } from "@cohost/control";
import { BodyNotUtf8, BodyTooLarge, notUtf8, readText } from "./body.js";
import { AppliedView } from "./applied.js";
import { handleDocs, locateDocsDir } from "./docs.js";
import { handleInject } from "./inject.js";
import { handleAvatarPage, handleUi, locateUiDir } from "./static.js";
import { handleOptions, type OptionsDeps } from "./options.js";
import { handleEgress } from "./egress.js";
import { handleMouthRouting } from "./routing.js";
import { handleModels, type ModelRoutes } from "./model-routes.js";
import { ModelStore, modelsDir } from "./models.js";
import { handleToolAnswer } from "./tools-routes.js";
import { handleSecrets } from "./secrets.js";
import { handleConfig } from "./settings.js";
import { handleExpressions } from "./expressions.js";
import type { StackService } from "./stack.js";
import { uploadLimits, type UploadLimits } from "./uploads.js";
import { ViewersClient, handleViewers } from "./viewers.js";

export interface DashboardDeps {
  /** `putUpload` stores injected uploads in Redis. */
  bus: Publisher & Pick<Bus, "putUpload">;
  log: Logger;
  /** The built UI (`dist-ui/`): `index.html` is read per request. Defaults to the one beside the server's `dist/`; tests pin it. */
  uiDir?: string;
  cohostName: string;
  /** The voice service, which holds the audio. */
  voiceUrl: string;
  /** Upload size caps and TTL (`dashboard.inject`). Defaults to the config schema's defaults. */
  uploads?: UploadLimits;
  /** Request/reply client for the Viewers page; the feed hands it memory's replies. Defaults to a private client that never hears one. */
  viewers?: ViewersClient;
  /** The settings store, opened by the dashboard (settings-store STORE-PKG-001): settings, documents, credentials and the gate. */
  store: Store;
  /** The workspace root the personality projections are written under (STORE-PROJ-006); the one found from the working directory by default. */
  root?: string;
  /** Derived per-service health (HealthTracker snapshot). */
  services: () => ServiceHealth[];
  /**
   * The one lock (the store's token verifier and session key, DASH-SRV-CTRL-011) and the service controller. Every mutation passes
   * the gate, and the stack and lifecycle routes are served on every run (DASH-SRV-CTRL-001).
   */
  control: { gate: Gate; runtime: string; advanced: boolean; controller: ServiceController };
  /** The unlock link's nonces (DASH-SHELL-UNL-002); a private set by default. */
  unlock?: UnlockLinks;
  /** The pick-list routes' backing servers. Defaults to `urls.tts()` and `urls.ollama()` and a 3 s timeout; tests pin them. */
  options?: Partial<OptionsDeps>;
  /** The stack state and action slot (`GET /stack`, `POST /stack/*`, and the slot the lifecycle routes share). */
  stack: StackService;
  /** The built docs site (`docs/.vitepress/dist`). Defaults to the one under the workspace root; tests pin it. */
  docsDir?: string;
  /** The avatar model store, the applied view and `dashboard.models.max_bytes`. Defaults to the data dir's store and an empty view. */
  models?: { store: ModelStore; applied: AppliedView; maxBytes: number };
  /** `GET /avatar/renderer`'s snapshot (the relay's status); absent in a test that does not run the relay. */
  renderer?: () => object;
}

const LIFECYCLE = /^\/services\/([^/]+)\/(start|stop|restart)$/;
const REFUSAL_STATUS = { unknown: 404, forbidden: 403 } as const;
const STACK_ACTION = /^\/stack\/(launch|rebuild|stop|restart|consolidate)$/;

// @spec DASH-SRV-CTRL-001, DASH-SRV-CTRL-004, DASH-SRV-CTRL-005
/** The dashboard's HTTP routes (the WebSocket feed is wired up in index.ts). */
export function createDashboardHandler(d: DashboardDeps): http.RequestListener {
  /** The one lock: every mutation needs it or a session cookie (DASH-SRV-CTRL-004, DASH-SRV-CTRL-011). */
  const gate = d.control.gate;
  const uploads = d.uploads ?? uploadLimits(configSection("dashboard").parse({}).inject);
  const inject = {
    bus: d.bus,
    uploads,
    stateOf: (unit: string) => d.services().find((s) => s.service === unit)?.state,
    authorize: (req: http.IncomingMessage, res: http.ServerResponse) => pass(gate, req, res),
  };
  const applied = d.models?.applied ?? new AppliedView(d.log);
  const store = d.models?.store ?? new ModelStore(modelsDir());
  const modelRoutes: ModelRoutes = {
    store, applied, maxBytes: d.models?.maxBytes ?? configSection("dashboard").parse({}).models.max_bytes, gate, slot: { busy: false },
  };
  const settings = {
    store: d.store,
    manifest: SERVICE_MANIFEST,
    stack: () => d.stack.snapshot(),
    // @spec DASH-HOST-STACK-018
    onWritten: () => d.stack.rederive(),
    gate,
    body: readText,
    models: { store, applied },
  };
  const secrets = { gate, store: d.store, manifest: SERVICE_MANIFEST, stack: settings.stack, onWritten: settings.onWritten, log: d.log };
  const options: OptionsDeps = { urls: d.options?.urls ?? urls, config: () => d.store.config(), ...(d.options?.timeoutMs ? { timeoutMs: d.options.timeoutMs } : {}) };
  const viewers = { client: d.viewers ?? new ViewersClient(d.bus), gate };
  const uiDir = d.uiDir ?? locateUiDir(); // once, at startup; its files are read per request (DASH-SRV-BUILD-005)
  const docsDir = d.docsDir ?? locateDocsDir(); // once, at startup (DASH-SRV-DOCS-001)
  const unlock = { gate, links: d.unlock ?? new UnlockLinks() };
  const root = d.root ?? findWorkspaceRoot() ?? process.cwd();
  const handle = async (req: http.IncomingMessage, res: http.ServerResponse): Promise<void> => {
    try {
      const url = new URL(req.url ?? "/", "http://x");
      // @spec DASH-SRV-HTTP-001, DASH-SRV-BUILD-003, DASH-SRV-BUILD-004, DASH-SRV-BUILD-005
      if (handleUi(uiDir, d.cohostName, req, res, url)) return;
      // @spec DASH-AV-AVP-001, DASH-AV-AVP-002
      if (handleAvatarPage(uiDir, req, res, url)) return;
      // @spec DASH-AV-AVR-018
      if (req.method === "GET" && url.pathname === "/avatar/renderer" && d.renderer) {
        res.writeHead(200, { "content-type": "application/json", "cache-control": "no-store" });
        res.end(JSON.stringify(d.renderer()));
        return;
      }
      // @spec DASH-SRV-DOCS-001, DASH-SRV-DOCS-011
      if (handleDocs(docsDir, req, res, url)) return;
      // @spec DASH-SHELL-UNL-003, DASH-SHELL-UNL-004, DASH-SHELL-UNL-006
      if (await handleUnlock(unlock, req, res, url)) return;
      // @spec DASH-SRV-SINK-001
      if (req.method === "GET" && url.pathname.startsWith("/audio/")) {
        const up = await fetch(`${d.voiceUrl}${url.pathname}`);
        const audio = Buffer.from(await up.arrayBuffer()); // whole body first: a failed read must still be answerable with a 500
        res.writeHead(up.status, { "content-type": up.headers.get("content-type") ?? "audio/wav", "cache-control": "no-store" });
        res.end(audio);
        return;
      }
      // @spec DASH-VIEWERS-001, DASH-VIEWERS-002, DASH-VIEWERS-003, DASH-VIEWERS-004, DASH-VIEWERS-005, DASH-VIEWERS-006, DASH-VIEWERS-007, DASH-VIEWERS-008, DASH-VIEWERS-009
      if (await handleViewers(viewers, req, res, url)) return;
      // @spec DASH-SET-EXP-001, DASH-SET-EXP-002, DASH-SET-EXP-003, DASH-SRV-CTRL-004, DASH-SRV-CTRL-005
      if (await handleExpressions({ store: d.store, manifest: SERVICE_MANIFEST, stack: () => d.stack.snapshot(), gate, body: readText, root, log: d.log }, req, res, url)) return;
      // @spec DASH-AV-MDL-004, DASH-AV-MDL-008, DASH-AV-MDL-009, DASH-AV-MDL-010, DASH-AV-MDL-015, DASH-AV-MDL-033
      if (await handleModels(modelRoutes, req, res, url)) return;
      // @spec DASH-SET-TOOL-001, DASH-SET-TOOL-002
      if (await handleToolAnswer({ bus: d.bus, gate }, req, res, url)) return;
      // @spec MOD-TEST-002, MOD-TEST-003, MOD-TEST-004, MOD-TEST-005, MOD-TEST-006, DASH-SRV-INJ-008
      if (await handleInject(inject, req, res, url)) return;
      // @spec DASH-SRV-ROUTE-001, DASH-SRV-ROUTE-002, DASH-SRV-ROUTE-003
      if (await handleMouthRouting({ bus: d.bus, authorize: inject.authorize, body: readText }, req, res, url)) return;
      // @spec DASH-SET-SECRET-001, DASH-SET-SECRET-002, DASH-SET-SECRET-003, DASH-SET-SECRET-004, DASH-SET-SECRET-005, DASH-SET-SECRET-006, DASH-SET-SECRET-007, DASH-SET-SECRET-008, DASH-SET-SECRET-009, DASH-SET-SECRET-010, DASH-SET-SECRET-011, DASH-SET-SECRET-012
      if (await handleSecrets(secrets, req, res, url)) return;
      // @spec DASH-SET-OPT-001, DASH-SET-OPT-002, DASH-SET-OPT-003, DASH-SET-OPT-004
      if (await handleOptions(options, req, res, url)) return;
      // @spec DASH-HOST-EGR-001, DASH-HOST-EGR-002, DASH-HOST-EGR-003, DASH-HOST-EGR-004
      if (handleEgress(() => d.store.config(), req, res, url)) return;
      // @spec DASH-HOST-RCV-004, DASH-HOST-RCV-029, STORE-KEY-010
      if (url.pathname === "/recovery" && req.method === "GET") {
        res.writeHead(200, { "content-type": "application/json", "cache-control": "no-store" });
        res.end(JSON.stringify({ active: false, ...(d.store.recoveryKeyUnconfirmed() ? { recoveryKeyUnconfirmed: true } : {}) }));
        return;
      }
      // @spec DASH-HOST-RCV-029, STORE-KEY-010
      if (req.method === "POST" && url.pathname === "/recovery/key-confirmed") {
        if (!(await pass(gate, req, res, "json"))) return;
        req.resume();
        d.store.confirmRecoveryKey();
        d.log.info("the recovery key is marked as saved");
        res.writeHead(204, { "cache-control": "no-store" });
        res.end();
        return;
      }
      // @spec DASH-HOST-RCV-010
      if (req.method === "POST" && url.pathname.startsWith("/recovery/")) {
        req.resume();
        res.writeHead(409, { "content-type": "application/json", "cache-control": "no-store" });
        res.end(JSON.stringify({ ok: false, detail: "the dashboard is not in config recovery mode: the settings store can be used" }));
        return;
      }
      // @spec MOD-CFG-001, MOD-CFG-003, MOD-CFG-007, MOD-CFG-016
      if (await handleConfig(settings, req, res, url)) return;
      // @spec DASH-SRV-FEED-006
      if (req.method === "GET" && url.pathname === "/services") {
        res.writeHead(200, { "content-type": "application/json", "cache-control": "no-store" });
        res.end(JSON.stringify({ services: d.services() }));
        return;
      }
      // @spec DASH-SRV-HTTP-014, MOD-MAN-007
      if (req.method === "GET" && url.pathname === "/services/manifest") {
        res.writeHead(200, { "content-type": "application/json", "cache-control": "no-store" });
        res.end(JSON.stringify({ units: unitDescriptors() }));
        return;
      }
      // @spec DASH-SRV-CTRL-007
      if (req.method === "GET" && url.pathname === "/services/control") {
        res.writeHead(200, { "content-type": "application/json", "cache-control": "no-store" });
        res.end(JSON.stringify({ runtime: d.control.runtime, advanced: d.control.advanced, unlocked: hasSession(gate, req) }));
        return;
      }
      // @spec DASH-SRV-SVC-001, DASH-SRV-SVC-002, DASH-SRV-SVC-003, DASH-SRV-CTRL-001
      const life = req.method === "POST" ? LIFECYCLE.exec(url.pathname) : null;
      if (life) {
        const ctl = d.control;
        if (!(await pass(gate, req, res))) return;
        let id: string;
        try { id = decodeURIComponent(life[1]!); } catch { res.writeHead(404, { "content-type": "application/json" }); res.end(JSON.stringify({ ok: false, detail: "unknown service" })); return; } // @spec DASH-SRV-HTTP-013
        const opts = parseLifecycleBody(await readText(req));
        if (!opts) { res.writeHead(400); res.end("bad request body"); return; }
        const action = life[2] as "start" | "stop" | "restart";
        const release = d.stack.tryAcquire(`service-${action}`); // @spec DASH-HOST-STACK-003
        if (!release) { res.writeHead(409, { "content-type": "application/json" }); res.end(JSON.stringify({ ok: false, detail: d.stack.busyDetail() })); return; }
        let out;
        try { out = await ctl.controller[action](id, opts); } finally { release(); }
        if (out.refused) {
          res.writeHead(REFUSAL_STATUS[out.refused], { "content-type": "application/json" });
          res.end(JSON.stringify({ ok: false, detail: out.detail }));
          return;
        }
        res.writeHead(200, { "content-type": "application/json" });
        res.end(JSON.stringify({ ok: out.ok, ...(out.detail ? { detail: out.detail } : {}) }));
        return;
      }
      // @spec DASH-HOST-STACK-001, DASH-HOST-STACK-018, DASH-SRV-CTRL-005
      // The last snapshot: the route is ungated, so it never reads the store (the derivation follows probes and writes).
      if (req.method === "GET" && url.pathname === "/stack") {
        res.writeHead(200, { "content-type": "application/json", "cache-control": "no-store" });
        res.end(JSON.stringify(d.stack.snapshot()));
        return;
      }
      // The LAN listener never reaches this route (DASH-HOST-002): build output can name host paths and settings.
      // @spec DASH-HOST-STACK-021, DASH-HOST-STACK-022
      if (req.method === "GET" && url.pathname === "/stack/log") {
        if (!(await pass(gate, req, res, "json"))) return;
        const file = d.stack.logFile();
        if (!file) {
          res.writeHead(404, { "content-type": "application/json", "cache-control": "no-store" });
          res.end(JSON.stringify({ ok: false, detail: "no build log" }));
          return;
        }
        res.writeHead(200, { "content-type": "text/plain; charset=utf-8", "cache-control": "no-store", "content-disposition": `attachment; filename="${file.name}"` });
        res.end(file.text);
        return;
      }
      // @spec DASH-HOST-STACK-002, DASH-HOST-STACK-003, DASH-HOST-STACK-004, DASH-HOST-STACK-005, DASH-SRV-CTRL-001, DASH-SRV-CTRL-004
      const stackAct = req.method === "POST" ? STACK_ACTION.exec(url.pathname) : null;
      if (stackAct) {
        const ctl = d.control;
        if (!(await pass(gate, req, res))) return;
        req.resume(); // any body is ignored: nothing from the request reaches an argv
        const out = d.stack.request(stackAct[1] as StackActionKind, ctl.controller);
        res.writeHead(out.ok ? 202 : out.status, { "content-type": "application/json" });
        res.end(JSON.stringify(out.ok ? { ok: true, action: out.action } : { ok: false, detail: out.detail }));
        return;
      }
      // @spec DASH-SRV-HTTP-005
      if (req.method === "GET" && url.pathname === "/personality") {
        res.writeHead(200, { "content-type": "text/plain; charset=utf-8" });
        res.end(d.store.personality() ?? "");
        return;
      }
      // @spec DASH-SRV-HTTP-006, STORE-PROJ-006
      if (req.method === "PUT" && url.pathname === "/personality") {
        if (!(await pass(gate, req, res))) return;
        const written = await d.store.writeWithRetry({ personality: await readText(req) });
        if (!written.ok) {
          res.writeHead(written.conflict ? 409 : 400, { "content-type": "application/json", "cache-control": "no-store" });
          res.end(JSON.stringify(written.conflict ? { ok: false, etag: String(written.revision) } : { ok: false, issues: written.issues }));
          return;
        }
        // The document is saved: a projection that cannot be written is a warning, and the units still reload what they hold.
        let warning: string | undefined;
        try { writeProjections(d.store, root, personalityUnits()); } catch (err) {
          warning = `the personality is saved, but its projections could not be rewritten: ${err instanceof Error ? err.message : String(err)}; units that start now read the previous text`;
          d.log.warn({ err }, warning);
        }
        await d.bus.publish("control", { cmd: "reload_personality" });
        res.writeHead(204, warning ? { "x-cohost-warning": warning.replace(/[^\x20-\x7e]/g, "?").slice(0, 500) } : {}); res.end();
        return;
      }
      // @spec DASH-SRV-HTTP-007, DASH-SRV-HTTP-008, DASH-SRV-HTTP-017, DASH-SAY-001, DASH-SAY-002, DASH-SAY-003, DASH-SAY-004, DASH-SAY-005, DASH-SAY-006, DASH-SAY-007, DASH-SAY-008, DASH-SAY-009, DASH-SAY-024
      if (req.method === "POST" && url.pathname === "/control") {
        if (!(await pass(gate, req, res))) return;
        const body = JSON.parse(await readText(req)) as Record<string, unknown>;
        const refusal = sayRefusal(body);
        if (refusal) { res.writeHead(400, { "content-type": "text/plain" }); res.end(refusal); return; }
        const { cmd, text, target, route, id, voice, speed, preview } = body as { cmd: BusEvent<"control">["data"]["cmd"]; text?: string; target?: string; route?: string[]; id?: string; voice?: string; speed?: number; preview?: true };
        // A preview goes to the dashboard tab that minted it: its route is ["dashboard"], set when the body has none (DASH-SAY-007).
        const lineRoute = route ?? (preview === true ? ["dashboard"] : undefined);
        await d.bus.publish("control", {
          cmd,
          ...(text !== undefined ? { text } : {}),
          ...(target !== undefined ? { target } : {}),
          ...(lineRoute !== undefined ? { route: lineRoute } : {}),
          ...(id !== undefined ? { id } : {}),
          // A line's own voice and speed, unchanged; what the schema rejects is a failure of the publish (DASH-SAY-008).
          ...(voice !== undefined ? { voice } : {}),
          ...(speed !== undefined ? { speed } : {}),
          // The preview flag, unchanged; a value that is not the literal true is a failure of the publish (DASH-SAY-024).
          ...(preview !== undefined ? { preview } : {}),
        });
        // A say is answered with the line id the page minted (DASH-SAY-001); every other cmd with 204.
        if (cmd === "say") { res.writeHead(202, { "content-type": "application/json" }); res.end(JSON.stringify({ id })); }
        else { res.writeHead(204); res.end(); }
        return;
      }
      // @spec DASH-SRV-SINK-002
      if (req.method === "POST" && url.pathname === "/sink") {
        const body = JSON.parse(await readText(req)) as { event?: unknown; id: string; seq?: unknown; interrupted?: unknown; final?: unknown; spokenText?: unknown; unsaidText?: unknown; preview?: unknown };
        const { event, id } = body;
        if (event !== "playing" && event !== "done") { res.writeHead(400); res.end("event must be 'playing' or 'done'"); return; } // @spec DASH-SRV-SINK-003
        // @spec DASH-SAY-SINK-005
        const seq = body.seq;
        if (typeof seq !== "number" || !Number.isInteger(seq) || seq < 0) { res.writeHead(400); res.end("seq must be a non-negative integer"); return; }
        // A report is checked against the event's schema here, so a value it refuses (a `preview` other than the literal true,
        // a malformed flag) is a failure as in DASH-SRV-HTTP-004 and nothing is published. A preview's reports carry its flag
        // onto the events (DASH-SAY-SINK-008).
        const flags = {
          ...(body.preview !== undefined ? { preview: body.preview } : {}), // @spec DASH-SAY-SINK-008
        };
        if (event === "playing") await d.bus.publish("voice.playing", EventPayloads["voice.playing"].parse({ id, seq, sink: "dashboard", ...flags })); // @spec DASH-SRV-SINK-002
        else {
          // @spec DASH-SRV-SINK-002, DASH-SAY-SINK-006, DASH-SAY-SINK-007, DASH-SAY-SINK-008
          await d.bus.publish("voice.done", EventPayloads["voice.done"].parse({
            id, seq, sink: "dashboard", ...flags,
            ...(body.interrupted !== undefined ? { interrupted: body.interrupted } : {}),
            ...(body.spokenText !== undefined ? { spokenText: body.spokenText } : {}),
            ...(body.unsaidText !== undefined ? { unsaidText: body.unsaidText } : {}),
            ...(body.final !== undefined ? { final: body.final } : {}),
          }));
        }
        res.writeHead(204); res.end();
        return;
      }
      // @spec DASH-SRV-HTTP-002
      if (url.pathname === "/health") { res.writeHead(200); res.end("ok"); return; }
      // @spec DASH-SRV-HTTP-003
      res.writeHead(404); res.end("not found");
    } catch (err) {
      // @spec DASH-SRV-HTTP-011
      if (err instanceof BodyTooLarge) { sendUnlessStarted(res, 413, "body too large"); return; }
      // @spec DASH-SRV-HTTP-018
      if (err instanceof BodyNotUtf8) { notUtf8(res); return; }
      // @spec DASH-SRV-HTTP-004
      d.log.error({ err, path: pathOf(req) }, "request failed"); // the path only: a query string can hold a nonce (DASH-SHELL-UNL-002)
      sendUnlessStarted(res, 500, String(err));
    }
  };
  return (req, res) => { void handle(req, res).catch((err: unknown) => d.log.error({ err, path: pathOf(req) }, "request handler failed")); };
}


/** Only `mode` and `isolated` are read from the body; anything else is ignored. Undefined = malformed. */
function parseLifecycleBody(raw: string): { mode?: StartMode; isolated?: boolean } | undefined {
  if (raw.trim() === "") return {};
  let j: unknown;
  try { j = JSON.parse(raw); } catch { return undefined; }
  if (typeof j !== "object" || j === null || Array.isArray(j)) return undefined;
  const { mode, isolated } = j as { mode?: unknown; isolated?: unknown };
  if (mode !== undefined && mode !== "resume" && mode !== "fresh") return undefined;
  if (isolated !== undefined && typeof isolated !== "boolean") return undefined;
  return { mode, isolated };
}

/** Failure responses never throw: if the headers already went out the connection is cut instead. */
function sendUnlessStarted(res: http.ServerResponse, status: number, text: string): void {
  if (res.headersSent) { res.destroy(); return; }
  res.writeHead(status); res.end(text);
}

/**
 * Why a `POST /control` body is refused before anything is published (design: The say path), or undefined. What the event
 * schema rejects is not checked here: it stays a failure of the publish (DASH-SRV-HTTP-004, DASH-SAY-009).
 */
// @spec DASH-SAY-002, DASH-SAY-003, DASH-SAY-004, DASH-SAY-005, DASH-SAY-006
export function sayRefusal(body: Record<string, unknown>): string | undefined {
  if (!body || typeof body !== "object" || Array.isArray(body)) return undefined;
  const say = body.cmd === "say";
  const dashboardOnly = Array.isArray(body.route) && body.route.length === 1 && body.route[0] === "dashboard";
  if (!say) {
    const extra = ["voice", "speed", "preview", "id"].filter((k) => k in body);
    if (extra.length) return `${extra.join(", ")} ${extra.length === 1 ? "is" : "are"} only for cmd "say"`;
    return dashboardOnly ? 'the route ["dashboard"] is only for a preview' : undefined;
  }
  if (!LineId.safeParse(body.id).success) return "a say needs an id that is a UUID version 4";
  if (typeof body.text !== "string" || body.text.trim() === "") return "a say needs a non-blank text";
  if ("target" in body && body.target !== "cortex") return "a say's target can only be cortex";
  if (body.preview === true && "route" in body && !dashboardOnly) return 'a preview\'s route can only be ["dashboard"]';
  if (dashboardOnly && body.preview !== true) return 'the route ["dashboard"] is only for a preview';
  return undefined;
}
