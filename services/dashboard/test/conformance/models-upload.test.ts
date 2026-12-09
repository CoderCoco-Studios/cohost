import { test } from "node:test";
import assert from "node:assert/strict";
import { existsSync, readdirSync, readFileSync } from "node:fs";
import { connect } from "node:net";
import { join } from "node:path";
import { TOKEN } from "./daemon.js";
import { exchange, request, type Reply } from "./http.js";
import { shape, vrm, vrmFile } from "./models-files.js";
import { conformance, sameAsNode } from "./suite.js";

// POST /avatar/models on both servers (DASH-AV-MDL-015 to -032, dashboard-server DSRV-RTE-099 to -105). Every case writes into the
// temporary data directory the daemon made for its server and nowhere else, and no body is larger than 1 MiB: the size limits that need
// a smaller `max_bytes` than the settings allow (1 MiB at least), the upload slot, the idle limit and the count at the commit are the
// crate's own tests' (crates/cohost-dashboard/tests/model_upload.rs).

const bearer = { authorization: `Bearer ${TOKEN}` };
const MiB = 1024 * 1024;

interface PostOptions { auth?: boolean; headers?: Record<string, string>; body?: Buffer; length?: number | string | null }

/**
 * One upload on its own connection, written as text. `length` is the `Content-Length` (the body's own by default), and `null` sends the
 * body chunked, as an upload with no length is; with no `body` only the request head goes out, which a refusal before the body answers.
 */
function post(port: number, query: string, o: PostOptions = {}): Promise<Reply> {
  const body = o.body;
  const headers: Record<string, string> = { ...(o.auth === false ? {} : bearer), ...o.headers };
  const framing = o.length === null ? "Transfer-Encoding: chunked\r\n" : `Content-Length: ${o.length === undefined ? (body?.length ?? 0) : o.length}\r\n`;
  const head = `POST /avatar/models${query} HTTP/1.1\r\nHost: 127.0.0.1:${port}\r\n${Object.entries(headers).map(([k, v]) => `${k}: ${v}\r\n`).join("")}${framing}Connection: close\r\n\r\n`;
  const wire = body === undefined
    ? Buffer.from(head, "latin1")
    : o.length === null
      ? Buffer.concat([Buffer.from(head, "latin1"), ...(body.length > 0 ? [Buffer.from(`${body.length.toString(16)}\r\n`), body, Buffer.from("\r\n")] : []), Buffer.from("0\r\n\r\n")])
      : Buffer.concat([Buffer.from(head, "latin1"), body]);
  return exchange(port, wire);
}

/** The modification time in an entry, and in an etag, is the server's own clock: it is masked, and the etag's form is held. */
function masked(r: Reply): ReturnType<typeof shape> {
  const [status, names, values, body] = shape(r);
  const etag = values["etag"];
  if (etag !== undefined) {
    assert.match(etag, /^W\/"[0-9a-f]+-[0-9a-f]+"$/, "the etag's form");
    values["etag"] = etag.replace(/-[0-9a-f]+"$/, '-MS"');
  }
  const text = Buffer.from(body, "base64").toString("utf8");
  if (r.header("content-type") === "application/json") {
    const json = JSON.parse(text, (k, v: unknown) => (k === "modified" ? 0 : v)) as unknown;
    return [status, names, values, JSON.stringify(json)];
  }
  return [status, names, values, body];
}

const apply = async (port: number, model: string): Promise<void> => {
  const etag = (JSON.parse((await request(port, "/config/voice")).text) as { etag: string }).etag;
  const r = await request(port, "/config/renderer", { method: "PUT", headers: bearer, body: JSON.stringify({ etag, values: { model } }) });
  assert.equal(r.status, 200, r.text);
};

/** A glTF head whose JSON chunk is declared far larger than the bytes that follow, so that no head is judged before the cap cuts the body. */
function endless(): Buffer {
  const head = Buffer.alloc(20);
  head.write("glTF", 0, "latin1");
  head.writeUInt32LE(2, 4);
  head.writeUInt32LE(0, 8);
  head.writeUInt32LE(2 * MiB, 12);
  head.writeUInt32LE(0x4e4f534a, 16);
  return Buffer.concat([head, Buffer.alloc(MiB)]);
}

const VRM = '"extensionsUsed":["VRMC_vrm"],"extensions":{"VRMC_vrm":{}}';
const withTotal = (b: Buffer, total: number): Buffer => { const c = Buffer.from(b); c.writeUInt32LE(total, 8); return c; };

conformance("the avatar model upload", {
  seed: (s) => { assert.equal(s.setKey("dashboard.models.max_bytes", MiB).ok, true); },
}, (server, kind) => {
  const folder = (): string => join(server().dataDir, "dashboard", "avatar-models");
  const ls = (): string[] => (existsSync(folder()) ? readdirSync(folder()).toSorted() : []);

  // @spec DASH-AV-MDL-016, DASH-AV-MDL-017, DSRV-RTE-099, DSRV-HTTP-001
  test("every refusal before the body is the same on both servers, with the connection closed and nothing stored", async () => {
    const s = server();
    const out: unknown[] = [];
    const refused: [string, string, PostOptions, number][] = [
      ["no token", "?name=A.vrm", { auth: false, length: 500 }, 401],
      ["wrong token", "?name=A.vrm", { auth: false, headers: { authorization: "Bearer wrong-wrong-wrong-wrong-wrong-wrong-0" }, length: 500 }, 401],
      ["a length that is not a byte count", "?name=A.vrm", { length: "9007199254740993" }, 400],
      ["a length over max_bytes", "?name=A.vrm", { length: MiB + 1 }, 413],
      ["no name", "", { length: 500 }, 400],
      ["an empty name", "?name=", { length: 500 }, 400],
      ["an empty first name", "?name=&name=B.vrm", { length: 500 }, 400],
    ];
    for (const [what, query, o, status] of refused) {
      const r = await post(s.port, query, o);
      assert.equal(r.status, status, what);
      assert.equal(r.header("connection"), "close", `${what}: the connection is closed`);
      out.push([what, ...shape(r)]);
    }
    assert.deepEqual(ls(), []);
    sameAsNode(kind, "upload refusals before the body", out);
  });

  // @spec DASH-AV-MDL-029, DASH-AV-MDL-011, DASH-AV-MDL-004, DASH-AV-MDL-018, DASH-AV-MDL-022, DSRV-RTE-104
  test("an upload is answered 201 with the listing's entry, then listed and served byte for byte, as on the Node server", async () => {
    const s = server();
    const bytes = vrm("Aiko", 64);
    const out: unknown[] = [];
    const created = await post(s.port, "?name=Aiko.vrm", { body: bytes });
    assert.equal(created.status, 201, created.text);
    out.push(masked(created));
    const listing = await request(s.port, "/avatar/models");
    assert.deepEqual((JSON.parse(listing.text) as { models: { name: string }[] }).models.map((m) => m.name), ["Aiko.vrm"]);
    assert.deepEqual((JSON.parse(created.text) as { model: unknown }).model, (JSON.parse(listing.text) as { models: unknown[] }).models[0]);
    out.push(masked(listing));
    const served = await request(s.port, "/avatar/models/Aiko.vrm");
    assert.ok(served.body.equals(bytes), "the bytes served are the bytes sent");
    out.push(masked(served));
    assert.ok(readFileSync(join(folder(), "Aiko.vrm")).equals(bytes));
    assert.deepEqual(ls(), ["Aiko.vrm"], "no temporary file is left");
    // The derived name: the last path segment, outside-grammar characters as `_`, a chunked body stored the same.
    const chunked = await post(s.port, "?name=..%2Fsub%2FMy%20h%C3%A9ro.VRM", { body: vrm("Hero", 8), length: null });
    assert.equal(chunked.status, 201, chunked.text);
    out.push(masked(chunked));
    sameAsNode(kind, "upload stored and served", out);
  });

  // @spec DASH-AV-MDL-017, DASH-AV-MDL-019, DASH-AV-MDL-028, DSRV-RTE-099, DSRV-RTE-104
  test("a name that is stored is 409 naming it, before its body is read, and replace=1 replaces the file keeping its name", async () => {
    const s = server();
    const out: unknown[] = [];
    const early = await post(s.port, "?name=AIKO.vrm", { length: 500 });
    assert.equal(early.status, 409);
    assert.equal(early.header("connection"), "close");
    assert.equal((JSON.parse(early.text) as { name: string }).name, "Aiko.vrm");
    out.push(shape(early));
    const whole = await post(s.port, "?name=AIKO.vrm", { body: vrm("New", 64) });
    assert.equal(whole.status, 409);
    out.push(shape(whole));
    assert.ok(readFileSync(join(folder(), "Aiko.vrm")).equals(vrm("Aiko", 64)));
    for (const replace of ["true", "0", "0&replace=1"]) assert.equal((await post(s.port, `?name=Aiko.vrm&replace=${replace}`, { body: vrm("New", 64) })).status, 409, replace);
    const bytes = vrm("Replaced", 80);
    const r = await post(s.port, "?name=AIKO.vrm&replace=1", { body: bytes });
    assert.equal(r.status, 201, r.text);
    assert.equal((JSON.parse(r.text) as { model: { name: string } }).model.name, "Aiko.vrm");
    out.push(masked(r));
    assert.ok(readFileSync(join(folder(), "Aiko.vrm")).equals(bytes));
    assert.ok(!ls().some((n) => n.startsWith(".incoming-")));
    sameAsNode(kind, "upload collision and replace", out);
  });

  // @spec DASH-AV-MDL-032, DASH-AV-AVR-027
  test("replacing the applied model's file is served at once and the applied name stays, as on the Node server", async () => {
    const s = server();
    await apply(s.port, "Aiko.vrm");
    const before = await request(s.port, "/avatar/model");
    const bytes = vrm("Applied", 96);
    const r = await post(s.port, "?name=Aiko.vrm&replace=1", { body: bytes });
    assert.equal(r.status, 201, r.text);
    assert.equal((JSON.parse(r.text) as { model: { active: boolean } }).model.active, true);
    const after = await request(s.port, "/avatar/model");
    assert.ok(after.body.equals(bytes));
    assert.notEqual(after.header("etag"), before.header("etag"), "the etag follows the new file");
    const listing = JSON.parse((await request(s.port, "/avatar/models")).text) as { active: string };
    assert.equal(listing.active, "Aiko.vrm");
    sameAsNode(kind, "upload replacing the applied model", [masked(r), masked(after), listing.active]);
  });

  // @spec DASH-AV-MDL-024, DASH-AV-MDL-025, DSRV-RTE-101
  test("a body whose head fails is 400 with the same text on both servers, and nothing is stored", async () => {
    const s = server();
    const before = ls();
    const bad = (extra: string): Buffer => vrmFile(`{"asset":{"version":"2.0"},${VRM}${extra}}`, 8);
    const magic = vrm("m", 8); magic.write("gltf", 0, "latin1");
    const version = vrm("v", 8); version.writeUInt32LE(1, 4);
    const chunkType = vrm("c", 8); chunkType.writeUInt32LE(0x004e4942, 16);
    const cases: [string, Buffer][] = [
      ["magic", magic],
      ["version", version],
      ["first chunk", chunkType],
      ["invalid JSON", vrmFile("{nope", 8)],
      ["no VRM extension", vrmFile('{"asset":{"version":"2.0"}}', 8)],
      ["required", bad(',"extensionsRequired":["KHR_materials_clearcoat"]')],
      ["required object", bad(',"extensionsRequired":[{"a":1}]')],
      ["draco", vrmFile('{"extensionsUsed":["VRMC_vrm","KHR_draco_mesh_compression"],"extensions":{"VRMC_vrm":{}}}', 8)],
      ["external buffer", bad(',"buffers":[{"byteLength":8,"uri":"file:///etc/passwd"}]')],
      ["external image", bad(',"images":[{"uri":"../t.png"}]')],
    ];
    const out: unknown[] = [];
    for (const [what, body] of cases) {
      const r = await post(s.port, "?name=Bad.vrm", { body });
      assert.equal(r.status, 400, `${what}: ${r.text}`);
      assert.equal(r.header("connection"), "close", what);
      out.push([what, ...shape(r)]);
    }
    assert.deepEqual(ls(), before);
    sameAsNode(kind, "upload bad heads", out);
  });

  // @spec DASH-AV-MDL-024, DASH-AV-MDL-038, DSRV-RTE-102
  test("an answer written in the middle of the body closes the connection after a bounded discard, on both servers", async () => {
    const s = server();
    const before = ls();
    const bad = vrm("Cut", 8);
    bad.write("gltf", 0, "latin1");
    const head = `POST /avatar/models?name=Cut.vrm HTTP/1.1\r\nHost: 127.0.0.1:${s.port}\r\nAuthorization: Bearer ${TOKEN}\r\nContent-Length: ${MiB}\r\n\r\n`;
    const chunk = Buffer.alloc(16 * 1024);
    // The client keeps sending at 800 KiB/s, never more than 3 MiB; each server closes by its own bound (2 s here, 1 MiB or 5 s there).
    const seen = await new Promise<{ text: string; ms: number }>((resolve, reject) => {
      const sock = connect(s.port, "127.0.0.1");
      const started = Date.now();
      let text = "";
      let sent = 0;
      const pump = setInterval(() => { if (sent < 3 * MiB && !sock.destroyed) { sock.write(chunk); sent += chunk.length; } }, 20);
      const guard = setTimeout(() => { sock.destroy(); reject(new Error("the server kept the connection open")); }, 6000);
      sock.on("data", (d) => { text += d.toString("latin1"); });
      sock.on("error", () => undefined);
      sock.on("close", () => { clearInterval(pump); clearTimeout(guard); resolve({ text, ms: Date.now() - started }); });
      sock.write(Buffer.concat([Buffer.from(head, "latin1"), bad]));
    });
    assert.match(seen.text, /^HTTP\/1\.1 400 /);
    assert.match(seen.text, /\r\nconnection: close\r\n/i);
    assert.match(seen.text, /"detail":"not a glTF binary: the magic is not glTF"/);
    assert.ok(seen.ms < 5000, `closed after ${seen.ms} ms`);
    assert.deepEqual(ls(), before);
  });

  // @spec DASH-AV-MDL-027, DSRV-RTE-101
  test("a body shorter or longer than its header's total, or ending inside its head, is 400 with the same text on both servers", async () => {
    const s = server();
    const before = ls();
    const whole = vrm("Len", 64);
    const out: unknown[] = [];
    const cases: [string, PostOptions][] = [
      ["short", { body: whole.subarray(0, whole.length - 4) }],
      ["long", { body: Buffer.concat([whole, Buffer.alloc(8)]) }],
      ["short chunked", { body: whole.subarray(0, whole.length - 4), length: null }],
      ["long chunked", { body: Buffer.concat([whole, Buffer.alloc(8)]), length: null }],
      ["empty", { body: Buffer.alloc(0) }],
      ["ends inside the head", { body: whole.subarray(0, 16) }],
      ["empty chunked", { body: Buffer.alloc(0), length: null }],
    ];
    for (const [what, o] of cases) {
      const r = await post(s.port, "?name=Len.vrm", o);
      assert.equal(r.status, 400, `${what}: ${r.text}`);
      assert.equal(r.header("connection"), "close", what);
      out.push([what, ...shape(r)]);
    }
    assert.deepEqual(ls(), before);
    { const r = await post(s.port, "?name=Len.vrm", { body: whole }); assert.equal(r.status, 201, r.text); }
    sameAsNode(kind, "upload length mismatches", out);
  });

  // @spec DASH-AV-MDL-021, DSRV-RTE-101, DSRV-RTE-102
  test("a body over max_bytes is 413 at the first byte over, or as soon as the head says so, the same on both servers", async () => {
    const s = server();
    const before = ls();
    const out: unknown[] = [];
    const cap = await post(s.port, "?name=Cap.vrm", { body: endless(), length: null });
    assert.equal(cap.status, 413, cap.text);
    assert.equal(cap.header("connection"), "close");
    out.push(shape(cap));
    const total = await post(s.port, "?name=Total.vrm", { body: withTotal(vrm("Huge", 8), 5_000_000), length: null });
    assert.equal(total.status, 413, total.text);
    out.push(shape(total));
    assert.deepEqual(ls(), before);
    sameAsNode(kind, "upload over the cap", out);
  });

  // @spec DASH-AV-MDL-020, DSRV-RTE-099
  test("twenty stored models refuse a new name with 409 and no name, and a replace still goes through, the same on both servers", async () => {
    const s = server();
    const stored = ls().filter((n) => n.endsWith(".vrm")).length;
    for (let i = stored; i < 20; i++) {
      const r = await post(s.port, `?name=Fill${String(i).padStart(2, "0")}.vrm`, { body: vrm(`F${i}`, 8) });
      assert.equal(r.status, 201, r.text);
    }
    const out: unknown[] = [];
    const over = await post(s.port, "?name=Extra.vrm", { body: vrm("Extra", 8) });
    assert.equal(over.status, 409, over.text);
    assert.equal("name" in (JSON.parse(over.text) as object), false);
    out.push(shape(over));
    const early = await post(s.port, "?name=Extra.vrm", { length: 500 });
    assert.equal(early.status, 409);
    assert.equal(early.header("connection"), "close");
    out.push(shape(early));
    const replaced = await post(s.port, "?name=Aiko.vrm&replace=1", { body: vrm("Again", 8) });
    assert.equal(replaced.status, 201, replaced.text);
    assert.equal(ls().length, 20);
    sameAsNode(kind, "upload at the model count", out);
  });
});
