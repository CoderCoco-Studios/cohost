import { test } from "node:test";
import assert from "node:assert/strict";
import { TOKEN } from "./daemon.js";
import { Conn, request, type Json, type Reply } from "./http.js";
import { readSection, writeSection } from "./store-raw.js";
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

const OPENAI = "llm.openai.api_key";
const CLAUDE = "llm.claude.api_key";
const OBS = "vision.obs.password";
const BR_ID = "llm.bedrock.access_key_id";
const BR_SECRET = "llm.bedrock.secret_access_key";
const WEATHER = "tools.servers.weather.token";
const GHOST = "tools.servers.ghost.token";
const JSON_NO_STORE = { "content-type": "application/json", "cache-control": "no-store" };

// Every value sent starts with this, so the last case can search every answer of the file for any of them.
const FAKE = "test-conf-";

// Every case writes the settings store of the server it runs against, which the daemon made in a temporary directory of its own with its own
// key file (`Server.dataDir`): nothing here names the developer's data directory, key file or the repository's `data/`. The cases run in
// order and share one server per kind; each states which credentials it leaves set.
conformance("the secret write routes that answer without a bus", {}, (server, kind) => {
  const everything: Reply[] = [];
  const put = async (path: string, body: Json | string | Buffer, headers: Record<string, string> = bearer, port = server().port): Promise<Reply> => {
    const r = await request(port, path, { method: "PUT", headers, body: typeof body === "string" || Buffer.isBuffer(body) ? body : JSON.stringify(body) });
    everything.push(r);
    return r;
  };
  const get = async (path: string): Promise<Reply> => {
    const r = await request(server().port, path);
    everything.push(r);
    return r;
  };
  const set = async (path: string): Promise<boolean | undefined> => {
    const keys = (JSON.parse((await get(`/config/${path.split(".")[0]}`)).text) as { keys: Record<string, { set?: boolean }> }).keys;
    return keys[path.split(".").slice(1).join(".")]?.set;
  };

  // @spec DASH-SET-SECRET-003, DASH-SET-SECRET-011
  test("a missing or wrong token is the JSON 401 on both routes, before the path or the body is judged", async () => {
    const out: unknown[] = [];
    for (const auth of [undefined, "Bearer wrong", "Bearer ", "Basic abc", TOKEN]) {
      const headers: Record<string, string> = auth === undefined ? {} : { authorization: auth };
      for (const path of [`/secrets/${OPENAI}`, "/secrets/nope", "/secrets/%", "/secrets"]) {
        for (const body of [{ value: `${FAKE}1` }, "not json"]) out.push(seen(await put(path, body, headers)));
      }
    }
    assert.ok((out as [number][]).every((o) => o[0] === 401));
    assert.deepEqual((out[0] as [number, Record<string, string>])[1]["www-authenticate"], "Bearer");
    sameAsNode(kind, "secrets gate", out);
  });

  // @spec DSRV-RTE-065, DASH-SET-SECRET-003, DASH-SET-SECRET-006
  test("a body over 64 KiB is the JSON 413 with the same headers, the Rust server closing the connection and the Node server keeping it", async () => {
    const port = server().port;
    const out: unknown[] = [];
    for (const path of [`/secrets/${OPENAI}`, "/secrets/nope", "/secrets"]) {
      out.push(seen(await put(path, "x".repeat(64 * 1024 + 1))));
      out.push(seen(await put(path, JSON.stringify({ value: "x".repeat(70 * 1024) }))));
    }
    assert.ok((out as [number, Record<string, string>, string][]).every((o) => o[0] === 413 && o[2] === '{"ok":false,"detail":"body too large"}'));
    assert.deepEqual((out[0] as [number, Record<string, string>])[1], JSON_NO_STORE);
    sameAsNode(kind, "secrets 413", out);

    const body = "x".repeat(64 * 1024 + 1);
    const c = await Conn.open(port);
    c.write(`PUT /secrets HTTP/1.1\r\nHost: 127.0.0.1:${port}\r\nauthorization: Bearer ${TOKEN}\r\nContent-Length: ${body.length}\r\n\r\n${body}`);
    const r = await c.read();
    assert.deepEqual([r.status, r.text], [413, '{"ok":false,"detail":"body too large"}']);
    if (kind === "rust") {
      assert.equal(r.header("connection"), "close");
      await Promise.race([c.closed, new Promise((_, no) => setTimeout(() => no(new Error("the connection stayed open after the 413")), 5000))]);
    } else {
      c.write(`GET /health HTTP/1.1\r\nHost: 127.0.0.1:${port}\r\n\r\n`);
      const h = await c.read();
      assert.deepEqual([h.status, h.text], [200, "ok"], "the Node server kept the connection");
    }
    c.destroy();
  });

  // @spec DASH-SRV-HTTP-018, DASH-SET-SECRET-003
  test("a body that is not UTF-8 is the 400 of the shared rule, before the path is judged", async () => {
    const out: unknown[] = [];
    for (const path of [`/secrets/${OPENAI}`, "/secrets/nope", "/secrets"]) out.push(seen(await put(path, Buffer.from([0x7b, 0x22, 0xff, 0x22, 0x7d]))));
    assert.ok((out as [number][]).every((o) => o[0] === 400));
    sameAsNode(kind, "secrets not utf8", out);
  });

  // @spec DASH-SET-SECRET-005, DASH-SET-SECRET-003
  test("a path that is no secret path is the 404 unknown secret, a malformed escape included, after the token and before the body", async () => {
    const out: unknown[] = [];
    for (const p of ["llm", "llm.openai.base_url", "llm.openai.api_key.x", "LLM.OPENAI.API_KEY", "%20llm.openai.api_key", "llm.openai.api_key%0A", "", "__proto__", "constructor", "..%2F..%2Fetc%2Fpasswd", "llm%2Eopenai%2Eapi_key%00", "llm.openai.api_key%", "%E0%A4%A", "%", "ears.http.verifier", "tools.servers..token"]) {
      for (const body of [{ value: `${FAKE}2` }, "not json"]) out.push([p, ...seen(await put(`/secrets/${p}`, body))]);
    }
    assert.ok((out as [string, number][]).every((o) => o[1] === 404));
    sameAsNode(kind, "secrets unknown paths", out);
  });

  // @spec DASH-SET-SECRET-006, DASH-SET-SECRET-011
  test("a bad body, a missing value and an unusable value are the same 400 on both routes, writing nothing", async () => {
    const before = (await get("/config/llm")).text;
    const out: unknown[] = [];
    const bodies: (Json | string)[] = ["not json", "", "null", "[]", '"x"', "42", {}, { other: "x" }, { value: "" }, { value: "   \n\t " }, { value: 5 }, { value: true }, { value: ["a"] }, { value: { a: 1 } }, { value: "line1\nline2" }, { value: "a\tb" }, { value: "a\u0000b" }, { value: "a\u007fb" }, { value: "a\u0007b" }];
    for (const b of bodies) out.push(seen(await put(`/secrets/${OPENAI}`, b)));
    const multi: (Json | string)[] = ["not json", {}, { values: null }, { values: [] }, { values: {} }, { values: "x" }, { value: "x" }, { values: { [OPENAI]: "" } }, { values: { [OPENAI]: 5 } }, { values: { [OPENAI]: "a\nb" } }, { values: { [OPENAI]: `${FAKE}3`, [CLAUDE]: " " } }, { values: { [OPENAI]: null, [OBS]: [] } }];
    for (const b of multi) out.push(seen(await put("/secrets", b)));
    // The unknown paths are listed in JavaScript's key order: the integer-like keys first and ascending.
    out.push(seen(await put("/secrets", `{"values":{"a":"x","${OPENAI}":"${FAKE}4","5":"y","b":null,"__proto__":"z"}}`)));
    out.push(seen(await put("/secrets", { values: { [OPENAI]: `${FAKE}4`, "llm.openai.base_url": "x" } })));
    assert.ok((out as [number][]).every((o) => o[0] === 400 || o[0] === 404));
    assert.equal((await get("/config/llm")).text, before, "nothing was written");
    sameAsNode(kind, "secrets bad bodies", out);
  });

  // @spec DASH-SET-SECRET-012
  test("a request that would leave exactly one Bedrock credential set is the 400 naming both paths, on both routes", async () => {
    const before = (await get("/config/llm")).text;
    const out: unknown[] = [];
    out.push(seen(await put(`/secrets/${BR_ID}`, { value: `${FAKE}id` })));
    out.push(seen(await put(`/secrets/${BR_SECRET}`, { value: `${FAKE}secret` })));
    out.push(seen(await put("/secrets", { values: { [BR_ID]: `${FAKE}id`, [OPENAI]: `${FAKE}5` } })));
    out.push(seen(await put("/secrets", { values: { [BR_ID]: `${FAKE}id`, [BR_SECRET]: null } })));
    assert.ok((out as [number, Record<string, string>, string][]).every((o) => o[0] === 400 && (JSON.parse(o[2]) as { paths: string[] }).paths.join() === `${BR_ID},${BR_SECRET}`));
    assert.equal((await get("/config/llm")).text, before);
    sameAsNode(kind, "secrets pair refusals", out);
  });

  // @spec DASH-SET-SECRET-013, DASH-SET-SECRET-014, DASH-SET-SECRET-015
  test("a token for a server the stored tools section does not hold is the 404 unknown secret, one clear still goes through and a multi set names its paths", async () => {
    const out: unknown[] = [];
    out.push(seen(await put(`/secrets/${WEATHER}`, { value: `${FAKE}6` })));
    out.push(seen(await put(`/secrets/${GHOST}`, { value: `${FAKE}6` })));
    out.push(seen(await put(`/secrets/${GHOST}`, { value: 5 })));
    out.push(seen(await put("/secrets", { values: { [GHOST]: `${FAKE}6`, [OPENAI]: null, [WEATHER]: `${FAKE}7` } })));
    assert.ok((out as [number][]).every((o) => o[0] === 404));
    out.push(seen(await put(`/secrets/${GHOST}`, { value: null })));
    out.push(seen(await put("/secrets", { values: { [GHOST]: null, [WEATHER]: null } })));
    assert.deepEqual((out.slice(4) as [number][]).map((o) => o[0]), [200, 200]);
    sameAsNode(kind, "secrets ghosts", out);
  });

  // @spec DASH-SET-SECRET-001, DASH-SET-SECRET-008, DASH-SET-SECRET-007, DSRV-RTE-070
  test("an accepted single write answers the same bytes and the credential then reads as set, never its value", async () => {
    const r = await put(`/secrets/${OPENAI}`, { value: `  ${FAKE}8\n` });
    assert.equal(r.status, 200, r.text);
    assert.deepEqual(headersOf(r), JSON_NO_STORE);
    assert.equal(r.text, '{"ok":true,"set":true,"restart":[]}');
    assert.equal(await set(OPENAI), true);
    const read = await get("/config/llm");
    assert.ok(!read.text.includes(FAKE));
    sameAsNode(kind, "secrets single set", [seen(r), seen(read)]);
    const cleared = await put(`/secrets/${OPENAI}`, { value: null });
    assert.equal(cleared.text, '{"ok":true,"set":false,"restart":[]}');
    assert.equal(await set(OPENAI), false);
    sameAsNode(kind, "secrets single clear", [seen(cleared), seen(await get("/config/llm"))]);
  });

  // @spec DASH-SET-SECRET-011, DASH-SET-SECRET-012, DSRV-RTE-067, DSRV-RTE-070
  test("an accepted multi write sets and clears in one answer, the pair together, and every read agrees", async () => {
    const first = await put("/secrets", { values: { [OPENAI]: ` ${FAKE}9 `, [CLAUDE]: `${FAKE}10`, [OBS]: `${FAKE}11`, [BR_ID]: `${FAKE}12`, [BR_SECRET]: `${FAKE}13` } });
    assert.equal(first.status, 200, first.text);
    assert.deepEqual(JSON.parse(first.text), { ok: true, set: { [OPENAI]: true, [CLAUDE]: true, [OBS]: true, [BR_ID]: true, [BR_SECRET]: true }, restart: [] });
    const reads1 = [seen(await get("/config/llm")), seen(await get("/config/vision"))];
    const rotate = await put(`/secrets/${BR_ID}`, { value: `${FAKE}14` });
    assert.equal(rotate.status, 200, rotate.text);
    const second = await put("/secrets", { values: { [OPENAI]: null, [CLAUDE]: null, [BR_ID]: null, [BR_SECRET]: null } });
    assert.equal(second.status, 200, second.text);
    assert.deepEqual(JSON.parse(second.text).set, { [OPENAI]: false, [CLAUDE]: false, [BR_ID]: false, [BR_SECRET]: false });
    assert.equal(await set(OBS), true, "a credential the request did not name is kept");
    sameAsNode(kind, "secrets multi", [seen(first), reads1, seen(rotate), seen(second), seen(await get("/config/llm")), seen(await get("/config/vision"))]);
  });

  // @spec DASH-SET-SECRET-006, DSRV-RTE-027
  test("a value that is whitespace around text, whitespace alone or holds a lone surrogate is judged the same on both servers", async () => {
    const out: unknown[] = [];
    for (const v of ["\\ufeff\\u00a0 " + FAKE + "15 \\u2003", "\\ufeff\\u00a0\\u3000", "a\\u0085b" + FAKE, "\\ud83d" + FAKE, "\\ude00"]) {
      out.push(seen(await put(`/secrets/${CLAUDE}`, `{"value":"${v}"}`)));
      out.push(seen(await get("/config/llm")));
    }
    assert.equal((out[0] as [number])[0], 200);
    assert.equal((out[2] as [number])[0], 400);
    out.push(seen(await put(`/secrets/${CLAUDE}`, { value: null })));
    sameAsNode(kind, "secrets javascript trim", out);
  });

  // @spec DASH-SET-SECRET-013, DASH-SET-SECRET-014, DASH-SET-SECRET-015
  test("a token for a server the tools section holds is stored, answers the same and reads as set", async () => {
    const dataDir = server().dataDir;
    const tools = (readSection(dataDir, "tools") ?? {}) as Record<string, unknown>;
    writeSection(dataDir, "tools", { ...tools, servers: { weather: { url: "https://api.example.com/mcp" } } });
    const out: unknown[] = [];
    out.push(seen(await put(`/secrets/${WEATHER}`, { value: `  ${FAKE}16 ` })));
    out.push(seen(await get("/config/tools")));
    out.push(seen(await put("/secrets", { values: { [WEATHER]: `${FAKE}17`, [OPENAI]: `${FAKE}18` } })));
    out.push(seen(await put("/secrets", { values: { [GHOST]: `${FAKE}19`, [WEATHER]: `${FAKE}19` } })));
    out.push(seen(await put("/secrets", { values: { [GHOST]: null, [WEATHER]: null, [OPENAI]: null } })));
    out.push(seen(await get("/config/tools")));
    assert.deepEqual((out as [number][]).map((o) => o[0]), [200, 200, 200, 404, 200, 200]);
    assert.equal(await set("tools.servers.weather.token"), false);
    sameAsNode(kind, "secrets tools token", out);
  });

  // @spec DASH-SET-SECRET-010, DASH-HOST-002, DSRV-RTE-073
  test("the secret routes are not served on the LAN listener, and another method is the plain 404", async () => {
    const s = server();
    const out: unknown[] = [];
    for (const path of [`/secrets/${OPENAI}`, "/secrets"]) out.push(seen(await put(path, path === "/secrets" ? { values: { [OPENAI]: `${FAKE}20` } } : { value: `${FAKE}20` }, bearer, s.lanPort)));
    for (const method of ["GET", "POST", "DELETE", "PATCH"]) {
      for (const path of ["/secrets", "/secrets/", `/secrets/${OPENAI}`]) {
        out.push([method, path, ...seen(await request(s.port, path, { method, headers: bearer, body: method === "GET" || method === "DELETE" ? undefined : "{}" }))]);
      }
    }
    assert.ok((out as unknown[][]).every((o) => o[0] === 404 || o[2] === 404));
    sameAsNode(kind, "secrets lan and methods", out);
    assert.equal(await set(OPENAI), false, "nothing was written");
  });

  // @spec DASH-SET-SECRET-003, DASH-HOST-004, DASH-HOST-005
  test("a foreign Host or Origin is the 403 before the token, writing nothing", async () => {
    const out: unknown[] = [];
    out.push(seen(await put(`/secrets/${OPENAI}`, { value: `${FAKE}21` }, { ...bearer, origin: "http://evil.example" })));
    out.push(seen(await request(server().port, `/secrets/${OPENAI}`, { method: "PUT", headers: bearer, hosts: ["rebind.example"], body: JSON.stringify({ value: `${FAKE}21` }) })));
    assert.deepEqual((out as [number][]).map((o) => o[0]), [403, 403]);
    assert.equal(await set(OPENAI), false);
    sameAsNode(kind, "secrets host and origin", out);
  });

  // @spec DASH-SET-SECRET-007, DSRV-RTE-069
  test("no answer of this file carries a value that was sent", async () => {
    assert.ok(everything.length > 100, `${everything.length} answers`);
    for (const r of everything) {
      assert.ok(!r.head.includes(FAKE), `a header leaked: ${r.head}`);
      assert.ok(!r.text.includes(FAKE), `a body leaked: ${r.text}`);
    }
  });
});
