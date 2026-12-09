import { test } from "node:test";
import assert from "node:assert/strict";
import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { TOKEN } from "./daemon.js";
import { request, type Json, type Reply } from "./http.js";
import { readSectionText } from "./store-raw.js";
import { conformance, sameAsNode } from "./suite.js";

const bearer = { authorization: `Bearer ${TOKEN}` };

/** The headers an answer carries, less the connection's and the framing's (the parsers' to choose, DSRV-HTTP-006). */
const headersOf = (r: Reply): Record<string, string> => {
  const out: Record<string, string> = {};
  for (const [k, v] of r.headers) if (!["date", "connection", "keep-alive", "content-length", "transfer-encoding"].includes(k)) out[k] = v.join(", ");
  return out;
};
/** What a case compares between the two servers: the status, every header but the parsers' and the text. */
const seen = (r: Reply): [number, Record<string, string>, string] => [r.status, headersOf(r), r.text];

const get = (port: number, path: string) => request(port, path);
const put = (port: number, path: string, body: Json | string | Buffer, headers: Record<string, string> = bearer) =>
  request(port, path, { method: "PUT", headers, body: typeof body === "string" || Buffer.isBuffer(body) ? body : JSON.stringify(body) });
const etagOf = async (port: number): Promise<string> => (JSON.parse((await get(port, "/config/voice")).text) as { etag: string }).etag;

/** A glTF binary holding the head of a VRM 1.0 model: the header and one JSON chunk, padded to a multiple of 4. */
function vrmFile(json: string): Buffer {
  let text = json;
  while (Buffer.byteLength(text) % 4) text += " ";
  const body = Buffer.from(text);
  const head = Buffer.alloc(20);
  head.write("glTF", 0, "latin1");
  head.writeUInt32LE(2, 4);
  head.writeUInt32LE(20 + body.length, 8);
  head.writeUInt32LE(body.length, 12);
  head.writeUInt32LE(0x4e4f534a, 16);
  return Buffer.concat([head, body]);
}

const JSON_NO_STORE = { "content-type": "application/json", "cache-control": "no-store" };

// Every case writes the settings store of the server it runs against, which the daemon made in a temporary directory of its own with its own
// key file (`Server.dataDir`): nothing here names the developer's data directory or the repository's `data/`.
conformance("the settings editor routes that answer without a bus", {}, (server, kind) => {
  // @spec DSRV-RTE-058, MOD-CFG-001, MOD-CFG-019, MOD-CFG-020, MOD-CFG-021, MOD-CFG-022
  test("GET /config/schema answers the same bytes on both servers, JSON, never cached, ungated", async () => {
    const r = await get(server().port, "/config/schema");
    assert.equal(r.status, 200);
    assert.deepEqual(headersOf(r), JSON_NO_STORE);
    const body = JSON.parse(r.text) as { groups: string[]; sections: { path: string }[] };
    assert.deepEqual(Object.keys(body), ["groups", "sections"]);
    assert.ok(body.sections.length > 20 && r.text.length > 50_000, `${body.sections.length} sections, ${r.text.length} bytes`);
    sameAsNode(kind, "config schema", seen(r));
  });

  // @spec DSRV-RTE-059, MOD-CFG-003, MOD-CFG-004, MOD-CFG-006
  test("GET /config/:section answers the same bytes on both servers for every declared section", async () => {
    const port = server().port;
    const { sections } = JSON.parse((await get(port, "/config/schema")).text) as { sections: { path: string }[] };
    const out: Record<string, unknown> = {};
    for (const { path } of sections) {
      const r = await get(port, `/config/${path}`);
      assert.equal(r.status, 200, path);
      assert.deepEqual(headersOf(r), JSON_NO_STORE, path);
      if (path === "dashboard") {
        // The two servers listen on ports of their own, which the section holds: those two keys' value and raw text are masked, every other member is compared.
        const j = JSON.parse(r.text) as { keys: Record<string, unknown> };
        for (const k of ["port", "lan_port"]) Object.assign(j.keys[k] as object, { value: "masked", raw: "masked" });
        out[path] = [r.status, headersOf(r), j];
      } else out[path] = seen(r);
    }
    sameAsNode(kind, "config sections", out);
  });

  // @spec DSRV-RTE-044, DSRV-RTE-045, DSRV-RTE-046
  test("a malformed escape, an undeclared name and a method that is no GET or PUT are answered as on Node, whatever the credential", async () => {
    const port = server().port;
    const out: unknown[] = [];
    for (const method of ["GET", "PUT", "POST", "DELETE"]) {
      for (const path of ["/config/%", "/config/voice%zz", "/config/%FF", "/config/nope", "/config/", "/config/schema", "/config/brain", "/config/%76oice", "/config/voice%2Fx", "/config/schema/x"]) {
        for (const headers of [{}, bearer]) {
          const r = await request(port, path, { method, headers, body: method === "PUT" || method === "POST" ? "{}" : undefined });
          out.push([method, path, Object.keys(headers).length, ...seen(r)]);
        }
      }
    }
    out.push(seen(await request(port, "/config/schema", { method: "HEAD" })));
    out.push(seen(await request(port, "/config", {})));
    const refused = out.filter((o) => (o as [string, string, number, number, unknown, string])[1] === "/config/nope");
    assert.ok(refused.length > 0);
    assert.equal((out as [string, string, number, number, unknown, string][]).find((o) => o[0] === "PUT" && o[1] === "/config/schema" && o[2] === 0)![3], 404, "PUT /config/schema is the 404 before the gate");
    sameAsNode(kind, "config names", out);
  });

  // @spec DSRV-RTE-048, MOD-CFG-007
  test("a PUT is gated, capped, UTF-8 checked and shape checked in the order of Node, writing nothing", async () => {
    const port = server().port;
    const before = await get(port, "/config/voice");
    const etag = (JSON.parse(before.text) as { etag: string }).etag;
    const out: unknown[] = [];
    for (const auth of [undefined, "Bearer wrong", `Bearer ${TOKEN}x`, TOKEN, "Basic abc", "Bearer "]) {
      const headers: Record<string, string> = auth === undefined ? {} : { authorization: auth };
      for (const body of ["{nope", "x".repeat(70 * 1024)]) out.push(seen(await put(port, "/config/voice", body, headers)));
    }
    out.push(seen(await put(port, "/config/voice", "x".repeat(64 * 1024 + 1))));
    out.push(seen(await put(port, "/config/voice", Buffer.from([0xff, 0xfe, 0x7b]))));
    const shapes: (Json | string)[] = ["not json", "", "null", "[]", "12", '"text"', { values: {} }, { etag: 3, values: {} }, { etag }, { etag, values: [] }, { etag, values: null }, { etag, values: {}, remove: "speed" }, { etag, values: {}, remove: null }, { etag, values: {}, remove: [1] }];
    for (const b of shapes) out.push(seen(await put(port, "/config/voice", b)));
    assert.deepEqual((out.slice(0, 12) as [number][]).map((o) => o[0]), new Array(12).fill(401)); // the gate comes before the body, so a body over the cap is a 401 too
    assert.deepEqual((out.slice(12, 14) as [number][]).map((o) => o[0]), [413, 400]);
    assert.ok((out.slice(14) as [number][]).every((o) => o[0] === 400));
    assert.equal((await get(port, "/config/voice")).text, before.text, "nothing was written");
    sameAsNode(kind, "config put refusals", out);
  });

  // @spec DSRV-RTE-048, DSRV-RTE-052, MOD-CFG-013, DASH-SRV-CTRL-004
  test("a dry run is ungated only for a first dryRun of exactly 1, writes nothing and answers the same on both servers", async () => {
    const port = server().port;
    const etag = await etagOf(port);
    const before = (await get(port, "/config/voice")).text;
    const body = { etag, values: { speed: 1.25 } };
    const out: unknown[] = [];
    for (const q of ["?dryRun=1", "?dryRun=1&dryRun=0", "?dryRun=%31", "?dryRun=0&dryRun=1", "?dryRun=true", "?dryRun=", "?dryrun=1", "?dryRun=01"]) {
      out.push([q, ...seen(await put(port, `/config/voice${q}`, body, {}))]);
    }
    out.push(seen(await put(port, "/config/dashboard?dryRun=1", { etag, values: { port: 3010 } }, {})));
    out.push(seen(await put(port, "/config/voice?dryRun=1", { etag, values: { speed: -1 } }, {})));
    out.push(seen(await put(port, "/config/voice?dryRun=1", { etag: "stale", values: { speed: 1 } }, {})));
    assert.deepEqual((out.slice(0, 8) as [string, number][]).map((o) => o[1]), [200, 200, 200, 401, 401, 401, 401, 401]);
    assert.equal(await etagOf(port), etag, "a dry run writes nothing");
    assert.equal((await get(port, "/config/voice")).text, before);
    sameAsNode(kind, "config dry runs", out);
  });

  // @spec DSRV-RTE-049, DSRV-RTE-050, DSRV-RTE-063, MOD-CFG-008, MOD-CFG-009, MOD-CFG-012
  test("a stale etag is 409, an unknown key, a secret key, an invalid value and a wrong type are 400 with the same issues, writing nothing", async () => {
    const port = server().port;
    const etag = await etagOf(port);
    const out: unknown[] = [];
    for (const e of ["0", "not-a-number", "-1", "1e3", "", " 1", "٣", `${etag}x`]) out.push(seen(await put(port, "/config/voice", { etag: e, values: { speed: 1.2 } })));
    out.push(seen(await put(port, "/config/voice", { etag: "0", values: { nope: 1 } })));
    out.push(seen(await put(port, "/config/llm", { etag, values: { nope: 1, "openai.api_key": "x" } })));
    out.push(seen(await put(port, "/config/voice", { etag, values: { speed: -1 } })));
    out.push(seen(await put(port, "/config/voice", { etag, values: { speed: "fast" } })));
    out.push(seen(await put(port, "/config/voice", { etag, values: { voice: "${VOICE_NAME}" } })));
    out.push(seen(await put(port, "/config/voice", { etag, values: { speed: null } })));
    out.push(seen(await put(port, "/config/voice", { etag, values: {}, remove: ["llm.model"] })));
    assert.ok((out.slice(0, 9) as [number][]).every((o) => o[0] === 409), JSON.stringify(out.slice(0, 9)));
    assert.ok((out.slice(9) as [number][]).every((o) => o[0] === 400), JSON.stringify(out.slice(9)));
    assert.equal(await etagOf(port), etag, "nothing was written");
    sameAsNode(kind, "config refused edits", out);
  });

  // @spec DSRV-RTE-050, DSRV-RTE-052, DSRV-RTE-053, DSRV-RTE-060, MOD-CFG-010, MOD-CFG-014, MOD-CFG-015
  test("a real save advances the etag, answers the same body, reads back the same and stores the same bytes", async () => {
    const s = server();
    const before = await etagOf(s.port);
    const r = await put(s.port, "/config/voice", { etag: before, values: { speed: 1.25, voice: "bf_emma" } });
    assert.equal(r.status, 200, r.text);
    assert.deepEqual(headersOf(r), JSON_NO_STORE);
    const after = String(Number(before) + 1);
    assert.equal(r.text, JSON.stringify({ ok: true, etag: after, restart: [], warnings: [] }));
    const read = await get(s.port, "/config/voice");
    assert.equal((JSON.parse(read.text) as { etag: string }).etag, after);
    assert.equal(await etagOf(s.port), after, "one write, one revision");
    const stored = readSectionText(s.dataDir, "voice");
    assert.ok(stored?.includes('"speed":1.25'), String(stored));
    sameAsNode(kind, "config save", [seen(r), seen(read), stored]);
    // The old etag is stale for every section now.
    const stale = await put(s.port, "/config/logging", { etag: before, values: { level: "debug" } });
    assert.equal(stale.status, 409);
    // A remove, a section save with a warning and a stored document of another section.
    const next = await put(s.port, "/config/dashboard", { etag: after, values: { port: 3010 } });
    const logging = await put(s.port, "/config/logging", { etag: await etagOf(s.port), values: { level: "debug" } });
    const removed = await put(s.port, "/config/voice", { etag: await etagOf(s.port), values: {}, remove: ["voice.voice"] });
    assert.equal(logging.status, 200, logging.text);
    assert.equal(removed.status, 200, removed.text);
    assert.equal(next.status, 200, next.text);
    sameAsNode(kind, "config more saves", [seen(stale), seen(next), seen(logging), seen(removed), readSectionText(s.dataDir, "logging"), readSectionText(s.dataDir, "voice"), seen(await get(s.port, "/config/voice"))]);
  });

  // @spec DSRV-RTE-027, DSRV-RTE-028, DSRV-RTE-052, DSRV-RTE-059, DSRV-RTE-060
  test("a save of a map whose keys JavaScript reorders and of a float stores, answers and reads back the same on both servers", async () => {
    const s = server();
    // The keys are written in the order b, 10, 2; the body is text because `JSON.stringify` of an object would reorder them.
    const allow = '{"enabled":true,"acts":false,"chat":false,"confirm":true}';
    const map = await put(s.port, "/config/tools", `{"etag":"${await etagOf(s.port)}","values":{"allow":{"b":${allow},"10":${allow},"2":${allow}}}}`);
    assert.equal(map.status, 200, map.text);
    const mapRead = await get(s.port, "/config/tools");
    const float = await put(s.port, "/config/voice", `{"etag":"${await etagOf(s.port)}","values":{"speed":1.2345678901234567}}`);
    assert.equal(float.status, 200, float.text);
    const floatRead = await get(s.port, "/config/voice");
    const stored = [readSectionText(s.dataDir, "tools"), readSectionText(s.dataDir, "voice")];
    assert.ok(stored[0]?.includes('"allow"') && stored[1]?.includes("1.2345678901234567"), String(stored));
    sameAsNode(kind, "config map and float", [seen(map), seen(mapRead), seen(float), seen(floatRead), stored]);
  });

  // @spec DSRV-RTE-054, DSRV-RTE-055, DASH-AV-AVR-029
  test("a renderer save naming a model is refused with no model installed, a dry run included, and one with no model is written", async () => {
    const port = server().port;
    const out: unknown[] = [];
    const refused = await put(port, "/config/renderer", { etag: await etagOf(port), values: { model: "Hana.vrm" } });
    assert.equal(refused.status, 400);
    assert.deepEqual(JSON.parse(refused.text), { ok: false, issues: [{ path: "renderer.model", message: "renderer.model must be empty or the name of a stored model that loads; Hana.vrm is not one" }] });
    out.push(seen(refused));
    out.push(seen(await put(port, "/config/renderer?dryRun=1", { etag: await etagOf(port), values: { model: "Hana.vrm" } })));
    out.push(seen(await put(port, "/config/renderer", { etag: "stale", values: { model: "Hana.vrm" } })));
    out.push(seen(await put(port, "/config/renderer", { etag: await etagOf(port), values: { model: "Hana.vrm", nope: 1 } })));
    const ok = await put(port, "/config/renderer", { etag: await etagOf(port), values: { model: "", zoom: 1.5 } });
    assert.equal(ok.status, 200, ok.text);
    out.push(seen(ok));
    out.push(seen(await get(port, "/config/renderer")));
    sameAsNode(kind, "config renderer", out);
  });

  // @spec DSRV-RTE-056, DSRV-RTE-055, DASH-AV-MDL-037, DASH-AV-AVR-024
  test("a renderer save naming a stored model that loads is written, and one naming a model that fails its head check or is missing is refused, as on Node", async () => {
    const s = server();
    const port = s.port;
    // Each server's own temporary data directory holds the model folder (the daemon sets COHOST_DATA_DIR to it): the files are seeded there.
    const dir = join(s.dataDir, "dashboard", "avatar-models");
    mkdirSync(dir, { recursive: true });
    writeFileSync(join(dir, "Good.vrm"), vrmFile('{"extensionsUsed":["VRMC_vrm"],"extensions":{"VRMC_vrm":{"meta":{"name":"Good"}}}}'));
    writeFileSync(join(dir, "Bad.vrm"), "this is not a glTF binary, only some bytes");
    const out: unknown[] = [];
    for (const model of ["Bad.vrm", "Ghost.vrm"]) {
      const refused = await put(port, "/config/renderer", { etag: await etagOf(port), values: { model } });
      assert.equal(refused.status, 400, refused.text);
      assert.deepEqual(JSON.parse(refused.text), { ok: false, issues: [{ path: "renderer.model", message: `renderer.model must be empty or the name of a stored model that loads; ${model} is not one` }] });
      out.push(seen(refused));
    }
    out.push(seen(await put(port, "/config/renderer", { etag: "stale", values: { model: "Bad.vrm" } })));
    const dry = await put(port, "/config/renderer?dryRun=1", { etag: await etagOf(port), values: { model: "good.vrm" } });
    assert.equal(dry.status, 200, dry.text);
    out.push(seen(dry));
    const saved = await put(port, "/config/renderer", { etag: await etagOf(port), values: { model: "good.vrm", zoom: 1.25 } });
    assert.equal(saved.status, 200, saved.text);
    assert.deepEqual((JSON.parse(saved.text) as { restart: string[] }).restart, []);
    out.push(seen(saved));
    out.push(seen(await get(port, "/config/renderer")));
    out.push(seen(await put(port, "/config/renderer", { etag: await etagOf(port), values: { model: "" } })));
    sameAsNode(kind, "config renderer with stored models", out);
  });

  // @spec DSRV-RTE-057, DASH-HOST-002
  test("no config route is served on the LAN listener", async () => {
    const s = server();
    const out = [];
    for (const [method, path, body] of [["GET", "/config/schema", undefined], ["GET", "/config/voice", undefined], ["PUT", "/config/voice", JSON.stringify({ etag: "1", values: {} })], ["PUT", "/config/voice?dryRun=1", JSON.stringify({ etag: "1", values: {} })], ["GET", "/config/%", undefined]] as const) {
      const r = await request(s.lanPort, path, { method, headers: bearer, body });
      assert.equal(r.status, 404, `${method} ${path}`);
      out.push(seen(r));
    }
    sameAsNode(kind, "config lan", out);
  });
});
