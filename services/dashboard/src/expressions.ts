import type http from "node:http";
import type { Logger } from "@cohost/config";
import type { ServiceDef } from "@cohost/control";
import { expressionsUnits, writeProjections, type Store } from "@cohost/store";
import { pass, type Gate } from "./access.js";
import type { StackSnapshot } from "./stack.js";

export interface ExpressionsDeps {
  /** The settings store: the `expressions` document, the revision, the one write and what a projection reads. */
  store: Store;
  manifest: readonly ServiceDef[];
  /** The latest stack status: which units run. */
  stack: () => Pick<StackSnapshot, "docker" | "services">;
  /** The one lock: every save needs the token or a session cookie (DASH-SRV-CTRL-004). */
  gate: Gate;
  /** The request body as text, capped at 64 KiB (throws past the cap). */
  body: (req: http.IncomingMessage) => Promise<string>;
  /** The workspace root the projections are written under (settings-store STORE-PROJ-002). */
  root: string;
  log: Logger;
}

const PATH = "/avatar/expressions";

const json = (res: http.ServerResponse, status: number, value: unknown): void => {
  res.writeHead(status, { "content-type": "application/json", "cache-control": "no-store" });
  res.end(JSON.stringify(value));
};

const isObject = (v: unknown): v is Record<string, unknown> => typeof v === "object" && v !== null && !Array.isArray(v);

/**
 * The emotion map's routes (design: Emotion map): `GET /avatar/expressions` reads the settings store's `expressions` document as
 * stored, with the store's revision as the etag; `PUT /avatar/expressions` replaces the whole document through the store's one
 * write, which validates it with `ExpressionMapSchema` and compares the etag inside its transaction, then rewrites the projection
 * of every unit that declares the document and lists the running ones to restart. Neither route starts, stops or restarts a
 * unit, and neither changes a setting or a credential. Full-surface listener only: the LAN listener's allow-list (DASH-HOST-002)
 * holds no route of this module.
 */
// @spec DASH-SET-EXP-001, DASH-SET-EXP-002, DASH-SET-EXP-003, DASH-SET-EXP-004, DASH-SET-EXP-005, STORE-PROJ-007
export async function handleExpressions(d: ExpressionsDeps, req: http.IncomingMessage, res: http.ServerResponse, url: URL): Promise<boolean> {
  if (url.pathname !== PATH) return false;
  if (req.method === "GET") {
    json(res, 200, { etag: String(d.store.revision()), expressions: d.store.expressionsRaw() ?? {} });
    return true;
  }
  if (req.method !== "PUT") return false;

  // Host and Origin were checked by the listener (DASH-HOST-004, DASH-HOST-005); then the gate, the size, the body.
  if (!(await pass(d.gate, req, res))) return true;
  const raw = await d.body(req); // over the cap this throws, and the catch-all answers 413 with nothing written
  let input: unknown;
  try { input = JSON.parse(raw); } catch { json(res, 400, { ok: false, issues: [{ path: "", message: "the body is not JSON" }] }); return true; }
  if (!isObject(input) || typeof input.etag !== "string" || !isObject(input.expressions)) {
    json(res, 400, { ok: false, issues: [{ path: "", message: "the body must be { etag: string, expressions: object }" }] });
    return true;
  }
  const expected = /^\d+$/.test(input.etag) ? Number(input.etag) : -1;

  let written;
  try {
    written = await d.store.writeWithRetry({ expressions: input.expressions }, { expectedRevision: expected });
  } catch (e) {
    json(res, 500, { ok: false, detail: e instanceof Error ? e.message : String(e) });
    return true;
  }
  if (!written.ok) {
    if (written.conflict) json(res, 409, { ok: false, etag: String(written.revision) });
    else json(res, 400, { ok: false, issues: written.issues });
    return true;
  }

  // The document is saved: a projection that cannot be written is a warning, and a unit started later gets the map from the
  // projection its own start writes (STORE-PROJ-003).
  const warnings: string[] = [];
  try { writeProjections(d.store, d.root, expressionsUnits()); } catch (err) {
    const warning = `the emotion map is saved, but its projections could not be rewritten: ${err instanceof Error ? err.message : String(err)}; a unit started now reads the map its start projects`;
    d.log.warn({ err }, warning);
    warnings.push(warning);
  }
  const stack = d.stack();
  const running = new Set(stack.docker.ok ? stack.services.filter((s) => s.status === "running").map((s) => s.service) : []);
  const restart = d.manifest.filter((s) => s.documents.includes("expressions") && running.has(s.id)).map((s) => s.id);
  json(res, 200, { ok: true, etag: String(written.revision), restart, warnings });
  return true;
}
