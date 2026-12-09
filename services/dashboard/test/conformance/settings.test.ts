import { test } from "node:test";
import assert from "node:assert/strict";
import { TOKEN } from "./daemon.js";
import { request, type Json, type Reply } from "./http.js";
import { breakProjections, projections } from "./projections.js";
import { conformance, sameAsNode } from "./suite.js";

const bearer = { authorization: `Bearer ${TOKEN}` };
const EXPRESSIONS = "/avatar/expressions";

/** The headers an answer carries, less the connection's and the framing's (the parsers' to choose, DSRV-HTTP-006). */
const headersOf = (r: Reply): Record<string, string> => {
  const out: Record<string, string> = {};
  for (const [k, v] of r.headers) if (!["date", "connection", "keep-alive", "content-length", "transfer-encoding"].includes(k)) out[k] = v.join(", ");
  return out;
};
/** What a case compares between the two servers: the status, every header but the parsers' and the text. */
const seen = (r: Reply): [number, Record<string, string>, string] => [r.status, headersOf(r), r.text];

const get = (port: number) => request(port, EXPRESSIONS);
const put = (port: number, body: Json | string | Buffer, headers: Record<string, string> = bearer) =>
  request(port, EXPRESSIONS, { method: "PUT", headers, body: typeof body === "string" || Buffer.isBuffer(body) ? body : JSON.stringify(body) });
const putPersonality = (port: number, body: string | Buffer, headers: Record<string, string> = bearer) => request(port, "/personality", { method: "PUT", headers, body });
const etagOf = async (port: number): Promise<string> => (JSON.parse((await get(port)).text) as { etag: string }).etag;

const MAP = {
  "vtube-studio": { happy: "Expr Happy", sad: "Expr Sad", gestures: { b: "x", "10": "y", "2": "z", wave: "Anim Wave" } },
  browser: { happy: "joy", think: "", gestures: {} },
};

// The server's root is a temporary directory of the daemon's (DSRV-RTE-029, -030): every projection below is read from, and every symbolic
// link below is made in, that directory alone.
conformance("the emotion map and personality routes that answer without a bus", {}, (server, kind) => {
  // @spec DASH-SET-EXP-001, DSRV-RTE-031
  test("GET /avatar/expressions answers 200 with the stored document and the revision, JSON, never cached, ungated", async () => {
    const r = await get(server().port);
    assert.equal(r.status, 200);
    assert.deepEqual(headersOf(r), { "content-type": "application/json", "cache-control": "no-store" });
    const body = JSON.parse(r.text) as { etag: string; expressions: Record<string, unknown> };
    assert.match(body.etag, /^\d+$/);
    assert.ok(body.expressions.browser && body.expressions["vtube-studio"]);
    sameAsNode(kind, "get expressions", seen(r));
  });

  // @spec DASH-SET-EXP-003, DASH-SRV-HTTP-006, DSRV-RTE-032, DSRV-RTE-035
  test("both writes answer a plain 401 before the body is read, whatever the credential, and write nothing", async () => {
    const port = server().port;
    const before = await get(port);
    for (const auth of [undefined, "Bearer wrong", `Bearer ${TOKEN}x`, TOKEN, "Basic abc", "Bearer "]) {
      for (const body of ["{nope", "x".repeat(70 * 1024)]) {
        const headers: Record<string, string> = auth === undefined ? {} : { authorization: auth };
        for (const r of [await put(port, body, headers), await putPersonality(port, body, headers)]) {
          assert.deepEqual([r.status, r.text, headersOf(r)], [401, "unauthorized", { "www-authenticate": "Bearer" }], `${auth}`);
        }
      }
    }
    assert.equal((await get(port)).text, before.text);
    assert.deepEqual(projections(server()), {}, "nothing was projected");
  });

  // @spec DASH-SET-EXP-003, DSRV-RTE-032, DASH-HOST-004, DASH-HOST-005
  test("a foreign Origin or Host is refused before the gate on both writes, as on both servers", async () => {
    const port = server().port;
    const out: unknown[] = [];
    for (const path of [EXPRESSIONS, "/personality"]) {
      out.push(seen(await request(port, path, { method: "PUT", headers: { ...bearer, origin: "http://evil.example" }, body: "{}" })));
      out.push(seen(await request(port, path, { method: "PUT", headers: bearer, hosts: ["rebind.example"], body: "{}" })));
    }
    assert.ok((out as [number][]).every(([status]) => status === 403), JSON.stringify(out));
    sameAsNode(kind, "foreign origin and host", out);
  });

  // @spec DASH-SET-EXP-003, DSRV-RTE-032, DSRV-RTE-035, DASH-SRV-HTTP-011, DASH-SRV-HTTP-018
  test("a body over 64 KiB is 413 and one that is not UTF-8 is 400, in that order after the gate, on both writes", async () => {
    const port = server().port;
    const out: unknown[] = [];
    out.push(seen(await put(port, "x".repeat(64 * 1024 + 1))));
    out.push(seen(await putPersonality(port, "x".repeat(64 * 1024 + 1))));
    out.push(seen(await put(port, Buffer.from([0xff, 0xfe, 0x7b]))));
    out.push(seen(await putPersonality(port, Buffer.from([0xc3, 0x28]))));
    assert.deepEqual((out as [number][]).map((o) => o[0]), [413, 413, 400, 400]);
    sameAsNode(kind, "size and utf-8", out);
  });

  // @spec DASH-SET-EXP-004, DSRV-RTE-032
  test("a body that is not JSON or not {etag: string, expressions: object} is 400 with one issue at the empty path", async () => {
    const port = server().port;
    const etag = await etagOf(port);
    const bodies: (Json | string)[] = ["not json", "", "null", "[]", "12", { expressions: MAP }, { etag: 3, expressions: MAP }, { etag }, { etag, expressions: [] }, { etag, expressions: "browser" }, { etag, expressions: null }];
    const out = [];
    for (const b of bodies) {
      const r = await put(port, b);
      assert.equal(r.status, 400, JSON.stringify(b));
      assert.deepEqual(JSON.parse(r.text), { ok: false, issues: [{ path: "", message: r.text.includes("not JSON") ? "the body is not JSON" : "the body must be { etag: string, expressions: object }" }] });
      out.push(seen(r));
    }
    sameAsNode(kind, "not json or shape", out);
  });

  // @spec DASH-SET-EXP-004, DSRV-RTE-033
  test("a document the schema refuses is 400 with each issue under expressions., and a stale etag is 409 with the current revision, writing nothing", async () => {
    const port = server().port;
    const etag = await etagOf(port);
    const refused = await put(port, { etag, expressions: { browser: { happy: "x".repeat(65), sad: 3 }, vmc: { gestures: { wave: 1 } }, "vtube-studio": "not a block" } });
    assert.equal(refused.status, 400);
    const issues = (JSON.parse(refused.text) as { issues: { path: string }[] }).issues;
    assert.ok(issues.every((i) => i.path.startsWith("expressions.")), refused.text);
    const stale = [];
    for (const e of ["0", "not-a-number", "-1", "1e3", "", " 1", "٣", `${etag}x`]) stale.push(seen(await put(port, { etag: e, expressions: MAP })));
    assert.ok((stale as [number, unknown, string][]).every(([status, , text]) => status === 409 && text === JSON.stringify({ ok: false, etag })), JSON.stringify(stale));
    assert.equal(await etagOf(port), etag, "nothing was written");
    assert.deepEqual(projections(server()), {});
    sameAsNode(kind, "refused and stale", [seen(refused), stale]);
  });

  // @spec DASH-SET-EXP-002, DSRV-RTE-033, DSRV-RTE-034, DSRV-RTE-027, DSRV-RTE-028, STORE-PROJ-007
  test("an accepted save advances the etag, answers the same body and reads back with the same key order, and writes the same projection bytes", async () => {
    const s = server();
    const before = await etagOf(s.port);
    const r = await put(s.port, { etag: before, expressions: MAP });
    assert.equal(r.status, 200, r.text);
    assert.deepEqual(headersOf(r), { "content-type": "application/json", "cache-control": "no-store" });
    const after = String(Number(before) + 1);
    assert.equal(r.text, JSON.stringify({ ok: true, etag: after, restart: [], warnings: [] }));
    const read = await get(s.port);
    assert.ok(read.text.includes('"gestures":{"2":"z","10":"y","b":"x","wave":"Anim Wave"}'), "integer-like keys first, as a JavaScript round trip gives");
    assert.equal((JSON.parse(read.text) as { etag: string }).etag, after);
    const files = projections(s);
    assert.deepEqual(Object.keys(files), ["avatar"], "only the units that declare the document");
    assert.deepEqual((JSON.parse(files.avatar!) as { documents: { expressions: unknown } }).documents.expressions, MAP);
    sameAsNode(kind, "accepted save", [seen(r), seen(read), files]);
    // A zero-padded etag is the revision it spells.
    const padded = await put(s.port, { etag: `00${after}`, expressions: MAP });
    assert.equal(padded.status, 200, padded.text);
    sameAsNode(kind, "padded etag", seen(padded));
  });

  // @spec DASH-SET-EXP-005, DSRV-RTE-034
  test("a save whose projections cannot be rewritten is still saved and answers 200 with the warning", async () => {
    const s = server();
    const undo = breakProjections(s);
    try {
      const r = await put(s.port, { etag: await etagOf(s.port), expressions: MAP });
      assert.equal(r.status, 200, r.text);
      const body = JSON.parse(r.text) as { ok: boolean; etag: string; warnings: string[] };
      assert.equal(body.warnings.length, 1);
      assert.match(body.warnings[0]!, /^the emotion map is saved, but its projections could not be rewritten: .*; a unit started now reads the map its start projects$/);
      sameAsNode(kind, "projection failure", [r.status, headersOf(r), body.ok, body.warnings.map((w) => w.replaceAll(s.root, "<root>"))]);
    } finally { undo(); }
  });

  // @spec DASH-SET-EXP-003, DSRV-RTE-038, DASH-HOST-002
  test("none of the three routes is served on the LAN listener", async () => {
    const s = server();
    const out = [];
    for (const [method, path, body] of [["GET", EXPRESSIONS, undefined], ["PUT", EXPRESSIONS, JSON.stringify({ etag: "1", expressions: MAP })], ["PUT", "/personality", "# lan\n"]] as const) {
      const r = await request(s.lanPort, path, { method, headers: bearer, body });
      assert.equal(r.status, 404, `${method} ${path}`);
      out.push(seen(r));
    }
    sameAsNode(kind, "lan", out);
  });
});
