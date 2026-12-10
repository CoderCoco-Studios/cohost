import { test } from "node:test";
import assert from "node:assert/strict";
import { existsSync, mkdirSync, readFileSync, rmSync, utimesSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { TOKEN, repo } from "./daemon.js";
import { request, type Reply } from "./http.js";
import { conformance, sameAsNode } from "./suite.js";

const bearer = { authorization: `Bearer ${TOKEN}` };
const SKIP = ["date", "connection", "keep-alive", "transfer-encoding", "content-length"];

/**
 * What a case compares between the two servers: the status, the header names in the order they came, every value but the
 * connection's and the framing's (the parsers' to choose, DSRV-HTTP-006; a body is held to its `content-length` where it has one), and
 * the body, byte for byte.
 */
const shape = (r: Reply): [number, string[], Record<string, string>, string] => {
  const length = r.header("content-length");
  if (length !== undefined && r.status !== 304 && r.body.length > 0) assert.equal(length, String(r.body.length), "content-length is the body's length");
  const names = [...r.headers.keys()].filter((k) => !SKIP.includes(k));
  const values: Record<string, string> = {};
  for (const k of names) values[k] = (r.headers.get(k) ?? []).join(", ");
  return [r.status, names, values, r.body.toString("base64")];
};

/** A glTF binary holding the head of a VRM 1.0 model and `bin` bytes of geometry after it. */
function vrmFile(json: string, bin = 0): Buffer {
  let text = json;
  while (Buffer.byteLength(text) % 4) text += " ";
  const body = Buffer.from(text);
  const chunks = [Buffer.alloc(8), body];
  chunks[0]!.writeUInt32LE(body.length, 0);
  chunks[0]!.writeUInt32LE(0x4e4f534a, 4);
  if (bin) {
    const h = Buffer.alloc(8);
    h.writeUInt32LE(bin, 0);
    h.writeUInt32LE(0x004e4942, 4);
    chunks.push(h, Buffer.alloc(bin));
  }
  const rest = Buffer.concat(chunks);
  const head = Buffer.alloc(12);
  head.write("glTF", 0, "latin1");
  head.writeUInt32LE(2, 4);
  head.writeUInt32LE(12 + rest.length, 8);
  return Buffer.concat([head, rest]);
}
const vrm = (name: string, bin: number): Buffer =>
  vrmFile(`{"asset":{"version":"2.0"},"extensionsUsed":["VRMC_vrm"],"extensions":{"VRMC_vrm":{"specVersion":"1.0","meta":{"name":"${name}"}}}}`, bin);

const FILES: Record<string, Buffer> = {
  "Good.vrm": vrm("Good", 4096),
  "Other.vrm": vrm("Other", 64),
  "Bad.vrm": vrmFile('{"asset":{"version":"2.0"}}', 8),
  "Third.vrm": vrm("Third", 16),
};

const ui = join(repo, "services/dashboard/dist-ui");
const del = (port: number, name: string, headers: Record<string, string> = bearer) => request(port, `/avatar/models/${name}`, { method: "DELETE", headers });

/** Seeds each server's own temporary data directory once with the same files, each dated the same, and says where they are. */
const seeded = new Set<string>();
function folderOf(dataDir: string): string {
  const dir = join(dataDir, "dashboard", "avatar-models");
  if (!seeded.has(dataDir)) {
    seeded.add(dataDir);
    mkdirSync(dir, { recursive: true });
    for (const [name, bytes] of Object.entries(FILES)) {
      writeFileSync(join(dir, name), bytes);
      utimesSync(join(dir, name), 1_700_000_000, 1_700_000_000.1239); // the same modification time, so every etag compares exactly
    }
  }
  return dir;
}

/** Saves `renderer.model` through the config route, which sets the applied view before it answers. */
async function apply(port: number, model: string): Promise<void> {
  const etag = (JSON.parse((await request(port, "/config/voice")).text) as { etag: string }).etag;
  const r = await request(port, "/config/renderer", { method: "PUT", headers: bearer, body: JSON.stringify({ etag, values: { model } }) });
  assert.equal(r.status, 200, r.text);
}

// Not run here: the 503 'not built' page of `/avatar` (DASH-AV-AVP-001). The Node server finds its UI beside its own `dist/`, which a
// harness cannot move, so only the crate's own tests (crates/cohost-dashboard/tests/model_routes.rs) show it.
// Every case writes into the temporary data directory the daemon made for its server (`Server.dataDir`) and nowhere else.
conformance("the avatar model read and delete routes and the avatar page", {}, (server, kind) => {
  // @spec DASH-AV-AVP-001, DASH-AV-AVP-002, DSRV-RTE-096
  test("GET and HEAD /avatar answer the built avatar.html with the fixed policy on both listeners, headers in the same order on both servers", async () => {
    const s = server();
    const built = readFileSync(join(ui, "avatar.html"));
    const out: unknown[] = [];
    for (const port of [s.port, s.lanPort]) {
      for (const method of ["GET", "HEAD"]) {
        const r = await request(port, "/avatar", { method });
        assert.equal(r.status, 200, `${method} ${port}`);
        assert.equal(r.header("cache-control"), "no-cache");
        assert.match(r.header("content-security-policy") ?? "", /^default-src 'self'; script-src 'self';/);
        assert.ok(method === "GET" ? r.body.equals(built) : r.body.length === 0, method);
        out.push(shape(r));
      }
    }
    for (const [method, path] of [["POST", "/avatar"], ["GET", "/avatar/"], ["GET", "/Avatar"]] as const) out.push(shape(await request(s.port, path, { method })));
    sameAsNode(kind, "avatar page", out);
  });

  // @spec DASH-AV-MDL-010, DASH-AV-MDL-011, DASH-AV-MDL-006, DASH-AV-MDL-008, DASH-AV-MDL-009, DSRV-RTE-094
  test("the listing with no model applied, the 404 of an unapplied model and the LAN listener's answers are the same on both servers", async () => {
    const s = server();
    folderOf(s.dataDir);
    const out: unknown[] = [];
    const list = await request(s.port, "/avatar/models");
    assert.equal(list.status, 200);
    const j = JSON.parse(list.text) as { models: { name: string; modified: number }[]; active: null };
    assert.deepEqual(j.models.map((m) => m.name), ["Bad.vrm", "Good.vrm", "Other.vrm", "Third.vrm"]);
    assert.equal(j.models[1]!.modified, 1_700_000_000_123);
    out.push(shape(list));
    out.push(shape(await request(s.port, "/avatar/model")), shape(await request(s.port, "/avatar/model", { method: "HEAD" })));
    for (const [method, path] of [["GET", "/avatar/models"], ["GET", "/avatar/models/Good.vrm"], ["HEAD", "/avatar/models/Good.vrm"], ["DELETE", "/avatar/models/Good.vrm"], ["GET", "/avatar/model"], ["HEAD", "/avatar/model"]] as const) {
      out.push(shape(await request(s.lanPort, path, { method, headers: bearer })));
    }
    sameAsNode(kind, "model listing before apply", out);
  });

  // @spec DASH-AV-MDL-004, DASH-AV-MDL-005, DASH-AV-MDL-008, DASH-AV-AVR-026, DSRV-RTE-088, DSRV-RTE-089, DSRV-RTE-090
  test("the applied model is served with the same headers, bytes and 304 forms on both servers, on both listeners", async () => {
    const s = server();
    folderOf(s.dataDir);
    await apply(s.port, "Good.vrm");
    const out: unknown[] = [];
    for (const port of [s.port, s.lanPort]) {
      const g = await request(port, "/avatar/model");
      assert.equal(g.status, 200);
      assert.ok(g.body.equals(FILES["Good.vrm"]!));
      out.push(shape(g), shape(await request(port, "/avatar/model", { method: "HEAD" })));
    }
    const etag = (await request(s.port, "/avatar/model")).header("etag")!;
    assert.match(etag, /^W\/"1[0-9a-f]+-18bcfe5687b"$/);
    const bare = etag.replace(/^W\//, "");
    for (const inm of [etag, bare, `W/"nope", ${etag}`, "*", "W/\"nope\", *", ` ${etag} `, "", "**", "W/\"0-0\"", `w/${bare}`]) {
      for (const method of ["GET", "HEAD"]) out.push(shape(await request(s.port, "/avatar/model", { method, headers: { "if-none-match": inm } })));
    }
    out.push(shape(await request(s.port, "/avatar/model", { headers: { range: "bytes=0-9" } })));
    sameAsNode(kind, "applied model reads", out);
  });

  // @spec DASH-AV-MDL-009, DASH-AV-MDL-007, DSRV-RTE-095
  test("a stored model is served by name as the applied one is, and every 404 of a name has the same body on both servers", async () => {
    const s = server();
    folderOf(s.dataDir);
    const out: unknown[] = [];
    for (const name of ["Other.vrm", "other.vrm", "Third.vrm"]) {
      for (const method of ["GET", "HEAD"]) out.push(shape(await request(s.port, `/avatar/models/${name}`, { method })));
    }
    const etag = (await request(s.port, "/avatar/models/Other.vrm")).header("etag")!;
    out.push(shape(await request(s.port, "/avatar/models/Other.vrm", { headers: { "if-none-match": etag } })));
    for (const name of ["Bad.vrm", "Unknown.vrm", "not%20a%20name", "%E0%A4%A", "..%2FGood.vrm", "%2e%2e%2fGood.vrm", "Good.vrm%00", "a%2Fb.vrm", "Good.VRM", "Good.vrm/", "", "x/y"]) {
      const r = await request(s.port, `/avatar/models/${name}`);
      assert.equal(r.status, 404, name);
      out.push(shape(r));
    }
    for (const [method, path] of [["POST", "/avatar/model"], ["PUT", "/avatar/model"], ["DELETE", "/avatar/model"], ["HEAD", "/avatar/models"], ["DELETE", "/avatar/models"], ["PUT", "/avatar/models/Good.vrm"], ["PATCH", "/avatar/models/Good.vrm"], ["POST", "/avatar/models/Good.vrm"], ["GET", "/avatar/modelsx"]] as const) {
      out.push(shape(await request(s.port, path, { method, headers: bearer })));
    }
    sameAsNode(kind, "stored model reads", out);
  });

  // @spec DASH-AV-MDL-033, DASH-AV-MDL-034, DASH-AV-MDL-035, DSRV-RTE-091, DASH-AV-MDL-016
  test("a delete the gate refuses, one that names no model and one that names the applied model are answered alike by both servers, nothing is removed", async () => {
    const s = server();
    const dir = folderOf(s.dataDir);
    const out: unknown[] = [];
    const refused: Record<string, string>[] = [{}, { authorization: "Bearer wrong-wrong-wrong-wrong-wrong-wrong-0" }, { authorization: "Basic eA==" }];
    for (const headers of refused) {
      const r = await del(s.port, "Other.vrm", headers);
      assert.equal(r.status, 401);
      assert.equal(r.header("connection"), "close", "the refusal closes the connection on both servers");
      assert.equal(r.header("www-authenticate"), "Bearer");
      assert.equal(r.text, '{"ok":false,"detail":"the control token is missing or wrong"}');
      out.push(shape(r));
    }
    for (const name of ["Nope.vrm", "..%2FGood.vrm", "%E0%A4%A", "notes.txt", "Other.VRM", ""]) {
      const r = await del(s.port, name);
      assert.equal(r.status, 404, name);
      out.push(shape(r));
    }
    for (const name of ["Good.vrm", "GOOD.vrm"]) {
      const r = await del(s.port, name);
      assert.equal(r.status, 409, name);
      out.push(shape(r));
    }
    assert.ok(["Good.vrm", "Other.vrm", "Bad.vrm", "Third.vrm"].every((n) => existsSync(join(dir, n))));
    sameAsNode(kind, "model delete refusals", out);
  });

  // @spec DASH-AV-MDL-036, DASH-AV-MDL-011, DSRV-RTE-093
  test("a delete of a stored model that is not applied answers 200 {ok:true} and the listing and the downloads follow, as on the Node server", async () => {
    const s = server();
    const dir = folderOf(s.dataDir);
    const out: unknown[] = [];
    for (const name of ["OTHER.vrm", "Bad.vrm"]) {
      const r = await del(s.port, name);
      assert.equal(r.status, 200, name);
      out.push(shape(r));
    }
    assert.ok(!existsSync(join(dir, "Other.vrm")) && !existsSync(join(dir, "Bad.vrm")));
    out.push(shape(await request(s.port, "/avatar/models")));
    out.push(shape(await request(s.port, "/avatar/models/Other.vrm")));
    out.push(shape(await del(s.port, "Other.vrm")));
    // The applied model's file is gone from the folder: the route answers 404 and never names it.
    rmSync(join(dir, "Good.vrm"));
    out.push(shape(await request(s.port, "/avatar/model")));
    sameAsNode(kind, "model delete and after", out);
  });
});
