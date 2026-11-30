// The emotion map's routes, `GET` and `PUT /avatar/expressions` (dashboard/settings, design: Emotion map): the settings store's
// `expressions` document read and written whole, validated by `ExpressionMapSchema`, against the store's revision as the etag,
// gated like every save, the projections of the units that declare the document rewritten after a save.
import { test, after } from "node:test";
import assert from "node:assert/strict";
import http from "node:http";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, symlinkSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { FakeBus, recordingLog } from "@cohost/testing";
import { SERVICE_MANIFEST } from "@cohost/control";
import { expressionsUnits, projectionDir, projectionsDir, type Store } from "@cohost/store";
import { createDashboardHandler } from "../src/routes.js";
import { guardFullSurface, lanHandler } from "../src/host.js";
import { gateFor, testControl } from "./control-fixture.js";
import { rawSection, storedSection, testStore } from "./store-fixture.js";
import type { StackService, StackSnapshot } from "../src/stack.js";

const TOKEN = "tok-123-control-token-for-expressions-01";

interface Opts {
  stack?: Partial<StackSnapshot>;
  /** The store's one write throws this error text (a full disk, a locked store). */
  failWrite?: string;
}

async function boot(o: Opts = {}) {
  const st = await testStore({ token: false });
  after(() => st.close());
  const real = st.store;
  const store = o.failWrite === undefined ? real : new Proxy(real, {
    get: (target, key) => {
      if (key === "writeWithRetry") return async () => { throw new Error(o.failWrite); };
      const v = Reflect.get(target, key) as unknown;
      return typeof v === "function" ? (v as (...a: unknown[]) => unknown).bind(target) : v;
    },
  }) as Store;
  const bus = new FakeBus();
  const rec = recordingLog();
  const calls: string[] = [];
  const controller = new Proxy({}, { get: (_t, name) => () => { calls.push(String(name)); throw new Error("the emotion map routes must never drive a unit"); } });
  const snap: StackSnapshot = { state: "up", docker: { ok: true }, bus: "connected", action: null, last: null, services: [], ...o.stack };
  const handler = createDashboardHandler({
    bus, log: rec.log, cohostName: "Coco", voiceUrl: "http://127.0.0.1:1",
    store, root: st.root, services: () => [],
    stack: { snapshot: () => snap, rederive: () => {} } as unknown as StackService,
    control: testControl({ gate: gateFor(TOKEN), controller: controller as never }),
  });
  const mk = (h: http.RequestListener) => new Promise<http.Server>((r) => { const s = http.createServer(h); s.listen(0, "127.0.0.1", () => r(s)); });
  const server = await mk(guardFullSurface(handler, { loopback: true }));
  const lan = await mk(lanHandler(handler));
  after(() => { server.close(); lan.close(); });
  const port = (server.address() as { port: number }).port;
  const lanPort = (lan.address() as { port: number }).port;
  const base = `http://127.0.0.1:${port}`;
  const put = (body: unknown, tok: string | null = TOKEN) =>
    fetch(`${base}/avatar/expressions`, { method: "PUT", body: typeof body === "string" ? body : JSON.stringify(body), headers: tok ? { authorization: `Bearer ${tok}` } : {} });
  const raw = (method: string, headers: Record<string, string>, body = "", p = port) => new Promise<{ status: number; text: string; headers: http.IncomingHttpHeaders }>((resolve, reject) => {
    const req = http.request({ host: "127.0.0.1", port: p, path: "/avatar/expressions", method, headers }, (res) => {
      const chunks: Buffer[] = [];
      res.on("data", (c: Buffer) => chunks.push(c));
      res.on("end", () => resolve({ status: res.statusCode ?? 0, text: Buffer.concat(chunks).toString("utf8"), headers: res.headers }));
    });
    req.on("error", reject);
    req.end(body);
  });
  return {
    ...st, bus, rec, calls, put, raw, lanPort,
    get: () => fetch(`${base}/avatar/expressions`),
    etag: () => String(real.revision()),
    /** The store's revision, sections, credentials and documents: unchanged text means nothing was written. */
    snapshot: () => JSON.stringify({ revision: real.revision(), sections: real.sections(), secrets: real.secretPaths(), expressions: real.expressionsRaw(), personality: real.personality() }),
  };
}

const MAP = {
  "vtube-studio": { happy: "Expr Happy", sad: "Expr Sad", gestures: { wave: "Anim Wave" } },
  browser: { happy: "joy", think: "", gestures: {} },
};

// @spec DASH-SET-EXP-001
test("GET /avatar/expressions answers the stored document as written and the store's revision as the etag, ungated and never cached", async () => {
  const t = await boot();
  const r = await t.get();
  assert.equal(r.status, 200);
  assert.equal(r.headers.get("cache-control"), "no-store");
  const body = (await r.json()) as { etag: string; expressions: Record<string, Record<string, unknown>> };
  assert.equal(body.etag, t.etag());
  assert.deepEqual(body.expressions, t.store.expressionsRaw(), "the seed's document, as stored");
  assert.ok(body.expressions.browser && body.expressions["vtube-studio"] && body.expressions.vmc);
});

// @spec DASH-SET-EXP-001
test("GET /avatar/expressions answers an empty object when the store holds no expressions document", async () => {
  const t = await boot();
  assert.equal(t.store.write({ expressions: null }).ok, true);
  const body = (await (await t.get()).json()) as { etag: string; expressions: unknown };
  assert.deepEqual(body, { etag: t.etag(), expressions: {} });
});

// @spec DASH-SET-EXP-002, STORE-PROJ-007
test("a save stores the whole document, rewrites the projections of the units that declare it, and answers the new etag", async () => {
  const t = await boot();
  rmSync(projectionsDir(t.root), { recursive: true, force: true });
  const before = t.etag();
  const sections = JSON.stringify(t.store.sections());
  const r = await t.put({ etag: before, expressions: MAP });
  assert.equal(r.status, 200);
  const body = (await r.json()) as { ok: boolean; etag: string; restart: string[]; warnings: string[] };
  assert.deepEqual(body, { ok: true, etag: t.etag(), restart: [], warnings: [] });
  assert.notEqual(body.etag, before);
  assert.deepEqual(t.store.expressionsRaw(), MAP, "the whole document is replaced");
  assert.equal(JSON.stringify(t.store.sections()), sections, "no setting changed");
  const units = expressionsUnits();
  assert.deepEqual(units.map((u) => u.id), ["avatar"]);
  assert.deepEqual(readdirSync(projectionsDir(t.root)).toSorted(), units.map((u) => u.composeName).toSorted(), "only the units that declare the document");
  for (const u of units) {
    const p = JSON.parse(readFileSync(join(projectionDir(t.root, u.composeName), "settings.json"), "utf8")) as { documents: { expressions?: unknown }; revision: number };
    assert.deepEqual(p.documents.expressions, MAP, u.id);
    assert.equal(p.revision, t.store.revision(), u.id);
  }
  assert.deepEqual(t.calls, [], "no unit started, stopped or restarted");
  assert.deepEqual(t.bus.published, []);
});

// @spec DASH-SET-EXP-002
test("a save's restart lists the running units that declare the expressions document, in manifest order, and none while Docker is down", async () => {
  const declared = SERVICE_MANIFEST.filter((s) => s.documents.includes("expressions")).map((s) => s.id);
  const running = (await boot({ stack: { services: [
    { service: "cortex", status: "running" }, { service: "avatar", status: "running" },
  ] as StackSnapshot["services"] } }));
  const r = (await (await running.put({ etag: running.etag(), expressions: MAP })).json()) as { restart: string[] };
  assert.deepEqual(r.restart, declared.filter((id) => id === "avatar"));
  const stopped = await boot({ stack: { services: [{ service: "avatar", status: "exited" }] as StackSnapshot["services"] } });
  assert.deepEqual(((await (await stopped.put({ etag: stopped.etag(), expressions: MAP })).json()) as { restart: string[] }).restart, []);
  const noDocker = await boot({ stack: { docker: { ok: false, detail: "no docker" } as StackSnapshot["docker"], services: [{ service: "avatar", status: "running" }] as StackSnapshot["services"] } });
  assert.deepEqual(((await (await noDocker.put({ etag: noDocker.etag(), expressions: MAP })).json()) as { restart: string[] }).restart, []);
});

// @spec DASH-SET-EXP-003
test("the write passes the one gate: without the token or with a wrong one it is 401 with www-authenticate and writes nothing", async () => {
  const t = await boot();
  const before = t.snapshot();
  for (const tok of [null, "wrong-token-wrong-token-wrong-token-00"]) {
    const r = await t.put({ etag: t.etag(), expressions: MAP }, tok);
    assert.equal(r.status, 401, String(tok));
    assert.equal(r.headers.get("www-authenticate"), "Bearer");
  }
  assert.equal(t.snapshot(), before);
  assert.equal((await t.get()).status, 200, "the read is ungated");
});

// @spec DASH-SET-EXP-003, DASH-HOST-004, DASH-HOST-005
test("refusals come in order: Host or Origin 403, then the gate 401, then a body over 64 KiB 413, then the body 400", async () => {
  const t = await boot();
  const before = t.snapshot();
  const auth = { authorization: `Bearer ${TOKEN}` };
  const big = JSON.stringify({ etag: t.etag(), expressions: { browser: { happy: "x".repeat(70 * 1024) } } });
  const len = (b: string) => ({ "content-length": String(Buffer.byteLength(b)) });
  assert.equal((await t.raw("PUT", { host: "127.0.0.1", origin: "http://evil.example", ...len(big) }, big)).status, 403, "Origin before the gate");
  assert.equal((await t.raw("PUT", { ...auth, host: "rebind.example", ...len(big) }, big)).status, 403, "Host before the gate");
  assert.equal((await t.raw("PUT", { host: "127.0.0.1", ...len(big) }, big)).status, 401, "the gate before the size");
  assert.equal((await t.raw("PUT", { ...auth, host: "127.0.0.1", ...len(big) }, big)).status, 413, "the size before the body");
  assert.equal((await t.raw("PUT", { ...auth, host: "127.0.0.1", ...len("nope") }, "nope")).status, 400);
  assert.equal(t.snapshot(), before);
});

// @spec DASH-SET-EXP-003, DASH-HOST-002
test("neither emotion map route is served on the LAN listener", async () => {
  const t = await boot();
  const before = t.snapshot();
  const body = JSON.stringify({ etag: t.etag(), expressions: MAP });
  const host = { host: "127.0.0.1" };
  assert.equal((await t.raw("GET", host, "", t.lanPort)).status, 404);
  assert.equal((await t.raw("PUT", { ...host, authorization: `Bearer ${TOKEN}`, "content-length": String(body.length) }, body, t.lanPort)).status, 404);
  assert.equal(t.snapshot(), before);
});

// @spec DASH-SET-EXP-004
test("a body that is not JSON or not {etag: string, expressions: object} is 400 with an issue at the empty path, and nothing is written", async () => {
  const t = await boot();
  rmSync(projectionsDir(t.root), { recursive: true, force: true });
  const before = t.snapshot();
  for (const body of ["not json", "null", "[]", { expressions: MAP }, { etag: 3, expressions: MAP }, { etag: t.etag() }, { etag: t.etag(), expressions: [] }, { etag: t.etag(), expressions: "browser" }, { etag: t.etag(), expressions: null }]) {
    const r = await t.put(body);
    assert.equal(r.status, 400, JSON.stringify(body));
    const out = (await r.json()) as { ok: boolean; issues: { path: string; message: string }[] };
    assert.equal(out.ok, false);
    assert.equal(out.issues.length, 1);
    assert.equal(out.issues[0]!.path, "");
    assert.equal(typeof out.issues[0]!.message, "string");
  }
  assert.equal(t.snapshot(), before);
  assert.equal(existsSync(projectionsDir(t.root)), false, "no projection is written");
});

// @spec DASH-SET-EXP-004
test("a document ExpressionMapSchema refuses is 400 with each issue's path under expressions., and nothing is written", async () => {
  const t = await boot();
  rmSync(projectionsDir(t.root), { recursive: true, force: true });
  const before = t.snapshot();
  const r = await t.put({ etag: t.etag(), expressions: { browser: { happy: "x".repeat(65), sad: 3 }, vmc: { gestures: { wave: 1 } }, "vtube-studio": "not a block" } });
  assert.equal(r.status, 400);
  const out = (await r.json()) as { ok: boolean; issues: { path: string; message: string }[] };
  assert.equal(out.ok, false);
  const paths = out.issues.map((i) => i.path).toSorted();
  for (const p of ["expressions.browser.sad", "expressions.vmc.gestures.wave", "expressions.vtube-studio"]) assert.ok(paths.includes(p), `${p} in ${paths.join(", ")}`);
  assert.ok(out.issues.every((i) => i.path.startsWith("expressions.")));
  assert.equal(t.snapshot(), before);
  assert.equal(existsSync(projectionsDir(t.root)), false);
  // The 64-character rule of the browser block (config CFG-SCH-101) is the same schema's.
  const long = (await (await t.put({ etag: t.etag(), expressions: { browser: { happy: "x".repeat(65) } } })).json()) as { issues: { path: string; message: string }[] };
  assert.deepEqual(long.issues.map((i) => i.path), ["expressions.browser.happy"]);
  assert.match(long.issues[0]!.message, /64 characters/);
});

// @spec DASH-SET-EXP-004
test("an issue the store's write finds in the stored settings comes with the answer at that setting's own path, and nothing is written", async () => {
  const t = await boot();
  rawSection(t.opts.dataDir!, "llm", { ...storedSection(t.store, "llm"), temperature: 99 }); // left by another build
  const before = t.snapshot();
  const r = await t.put({ etag: t.etag(), expressions: MAP });
  assert.equal(r.status, 400);
  const out = (await r.json()) as { ok: boolean; issues: { path: string; message: string }[] };
  assert.ok(out.issues.some((i) => i.path === "llm.temperature"), JSON.stringify(out.issues));
  assert.ok(out.issues.every((i) => !i.path.startsWith("expressions.")), "the document itself is valid");
  assert.equal(t.snapshot(), before);
});

// @spec DASH-SET-EXP-004
test("a stale etag is 409 with the current revision, and nothing is written", async () => {
  const t = await boot();
  const stale = t.etag();
  assert.equal(t.store.setKey("avatar.driver", "vmc").ok, true); // another write moves the revision on
  const before = t.snapshot();
  const r = await t.put({ etag: stale, expressions: MAP });
  assert.equal(r.status, 409);
  assert.deepEqual(await r.json(), { ok: false, etag: t.etag() });
  assert.equal(t.snapshot(), before);
  assert.equal((await t.put({ etag: "not-a-number", expressions: MAP })).status, 409);
});

// @spec DASH-SET-EXP-005
test("a failed store write is 500 with the error text and leaves the store unchanged", async () => {
  const t = await boot({ failWrite: "SQLITE_FULL: database or disk is full" });
  const before = t.snapshot();
  const r = await t.put({ etag: t.etag(), expressions: MAP });
  assert.equal(r.status, 500);
  assert.deepEqual(await r.json(), { ok: false, detail: "SQLITE_FULL: database or disk is full" });
  assert.equal(t.snapshot(), before);
});

// @spec DASH-SET-EXP-005
test("a save whose projections cannot be rewritten is still saved: 200 with a warning, logged", async () => {
  const t = await boot();
  rmSync(join(t.root, "data"), { recursive: true, force: true });
  mkdirSync(t.root, { recursive: true });
  symlinkSync(mkdtempSync(join(tmpdir(), "dash-expr-elsewhere-")), join(t.root, "data")); // the projections refuse a symbolic link
  const r = await t.put({ etag: t.etag(), expressions: MAP });
  assert.equal(r.status, 200);
  const body = (await r.json()) as { ok: boolean; etag: string; warnings: string[] };
  assert.equal(body.ok, true);
  assert.equal(body.etag, t.etag());
  assert.equal(body.warnings.length, 1);
  assert.match(body.warnings[0]!, /emotion map is saved, but its projections could not be rewritten/);
  assert.deepEqual(t.store.expressionsRaw(), MAP);
  assert.ok(t.rec.lines.some((l) => l.level === "warn" && /projections could not be rewritten/.test(String(l.msg))));
});
