import { test } from "node:test";
import assert from "node:assert/strict";
import { TOKEN } from "./daemon.js";
import { request, type Reply } from "./http.js";
import { conformance } from "./suite.js";

const bearer = { authorization: `Bearer ${TOKEN}` };
const TEXT = "text/plain; charset=utf-8";
const ID = "1b4e28ba-2fa1-41d2-883f-0016d3cca427";

/** The headers an answer carries, less the connection's and the framing's (the parsers' to choose, DSRV-HTTP-006). */
const headersOf = (r: Reply): Record<string, string> => {
  const out: Record<string, string> = {};
  for (const [k, v] of r.headers) if (!["date", "connection", "keep-alive", "content-length", "transfer-encoding"].includes(k)) out[k] = v.join(", ");
  return out;
};
const post = (port: number, path: string, body: string | Buffer, headers: Record<string, string> = bearer) => request(port, path, { method: "POST", headers, body });
const json = (port: number, path: string, body: unknown, headers: Record<string, string> = bearer) => post(port, path, JSON.stringify(body), headers);

// None of these cases reaches a publish that succeeds: a server that is given no Redis has no bus, so every case stops at the gate, at a
// 400 or a 413, at a 404, or at a 500 that nothing but the engine's or the bus's text tells apart. The accepted requests are in
// feed-redis.test.ts, which reads each stream entry back.
conformance("the sink, control, mouth routing and tool answer routes that answer without a bus", {}, (server) => {
  // @spec DASH-SRV-CTRL-011, DASH-SRV-CTRL-004, DASH-SET-TOOL-002
  test("/control and /mouth/routing answer a plain-text 401 and /tools/answer a JSON 401 before the body is read, whatever the credential", async () => {
    const port = server().port;
    for (const [path, as] of [["/control", "text"], ["/mouth/routing", "text"], ["/tools/answer", "json"]] as const) {
      for (const auth of [undefined, "Bearer wrong", `Bearer ${TOKEN}x`, TOKEN, "Basic abc", "Bearer "]) {
        for (const body of ["{nope", "x".repeat(70 * 1024)]) {
          const r = await post(port, path, body, auth === undefined ? {} : { authorization: auth });
          assert.equal(r.status, 401, `${path} ${auth}`);
          if (as === "text") {
            assert.deepEqual([r.text, headersOf(r)], ["unauthorized", { "www-authenticate": "Bearer" }], path);
          } else {
            assert.deepEqual([r.text, headersOf(r)], [JSON.stringify({ ok: false, detail: "unauthorized" }), { "content-type": "application/json", "cache-control": "no-store", "www-authenticate": "Bearer" }], path);
          }
        }
      }
    }
  });

  // @spec DASH-SRV-SINK-003, DASH-SAY-SINK-005
  test("a sink report with an event other than playing or done, or a seq that is not a non-negative integer, is 400 with no content type; the event is judged first", async () => {
    const port = server().port;
    const expect = async (body: unknown, text: string) => {
      const r = await json(port, "/sink", body, {});
      assert.deepEqual([r.status, r.text, headersOf(r)], [400, text, {}], JSON.stringify(body));
    };
    const event = "event must be 'playing' or 'done'";
    const seq = "seq must be a non-negative integer";
    for (const b of [{ event: "pause", id: "a", seq: 0 }, { id: "a", seq: 0 }, { event: null }, { event: ["playing"] }, [], 7, "playing"]) await expect(b, event);
    for (const s of [undefined, -1, 1.5, "1", null, true, [0]]) await expect({ event: "playing", id: "a", ...(s === undefined ? {} : { seq: s }), preview: false }, seq);
    await expect({ event: "done", id: "a", seq: "x", final: "yes" }, seq);
    await expect({ event: "x" }, event);
  });

  // @spec DASH-SAY-002, DASH-SAY-003, DASH-SAY-004, DASH-SAY-005, DASH-SAY-006
  test("a /control body the say rules refuse is 400 with its text as text/plain and nothing is published", async () => {
    const port = server().port;
    const cases: [unknown, string][] = [
      [{ cmd: "say", text: "hi" }, "a say needs an id that is a UUID version 4"],
      [{ cmd: "say", text: "hi", id: "1b4e28ba-2fa1-11d2-883f-0016d3cca427" }, "a say needs an id that is a UUID version 4"],
      [{ cmd: "say", text: "", id: 7 }, "a say needs an id that is a UUID version 4"],
      [{ cmd: "say", id: ID }, "a say needs a non-blank text"],
      [{ cmd: "say", id: ID, text: " ﻿ 　 \n\t" }, "a say needs a non-blank text"],
      [{ cmd: "say", id: ID, text: 5 }, "a say needs a non-blank text"],
      [{ cmd: "say", id: ID, text: "hi", target: "voice" }, "a say's target can only be cortex"],
      [{ cmd: "say", id: ID, text: "hi", target: null }, "a say's target can only be cortex"],
      [{ cmd: "say", id: ID, text: "hi", preview: true, route: ["discord"] }, "a preview's route can only be [\"dashboard\"]"],
      [{ cmd: "say", id: ID, text: "hi", preview: true, route: null }, "a preview's route can only be [\"dashboard\"]"],
      [{ cmd: "say", id: ID, text: "hi", route: ["dashboard"] }, "the route [\"dashboard\"] is only for a preview"],
      [{ cmd: "mute", route: ["dashboard"] }, "the route [\"dashboard\"] is only for a preview"],
      [{ cmd: "mute", voice: "x" }, "voice is only for cmd \"say\""],
      [{ id: ID, speed: 2, cmd: "pause", voice: "x" }, "voice, speed, id are only for cmd \"say\""],
      [{ voice: null }, "voice is only for cmd \"say\""],
    ];
    for (const [body, text] of cases) {
      const r = await json(port, "/control", body);
      assert.deepEqual([r.status, r.text, headersOf(r)], [400, text, { "content-type": "text/plain" }], JSON.stringify(body));
    }
  });

  // @spec DASH-SRV-ROUTE-002
  test("a /mouth/routing body that is no JSON or names no output is 400 as text/plain; a refused entry is 400 `bad outputs: ` with the engine's text after it", async () => {
    const port = server().port;
    for (const [body, text] of [["not json", "body must be JSON"], ["", "body must be JSON"], [JSON.stringify({ outputs: {} }), "outputs must name at least one output"]] as const) {
      const r = await post(port, "/mouth/routing", body);
      assert.deepEqual([r.status, r.text, headersOf(r)], [400, text, { "content-type": TEXT }], body);
    }
    const bad: unknown[] = [[], {}, null, 7, { outputs: [] }, { outputs: null }, { outputs: { discord: { enabled: "yes" } } }, { outputs: { discord: { gain_db: "loud" } } },
      { outputs: { discord: { gain_db: 13 } } }, { outputs: { discord: { gain_db: -41 } } }, { outputs: { discord: { volume: 1 } } }, { outputs: { discord: 5 } }];
    for (const body of bad) {
      const r = await json(port, "/mouth/routing", body);
      assert.equal(r.status, 400, JSON.stringify(body));
      assert.ok(r.text.startsWith("bad outputs: ") && r.text.length > "bad outputs: ".length, `${JSON.stringify(body)}: ${r.text}`);
      assert.deepEqual(headersOf(r), { "content-type": TEXT });
    }
  });

  // @spec DASH-SET-TOOL-001
  test("a /tools/answer body that is no JSON, no object or no id and allow is 400 with its text and no content type; an id is 1 to 256 UTF-16 code units", async () => {
    const port = server().port;
    const shape = "body must be { id: string of 1 to 256 characters, allow: boolean }";
    const cases: [string, string][] = [
      ["not json", "body must be JSON"], ["", "body must be JSON"],
      ["[]", "body must be a JSON object"], ["null", "body must be a JSON object"], ["7", "body must be a JSON object"], ['"s"', "body must be a JSON object"],
      ["{}", shape], ['{"id":"a"}', shape], ['{"allow":true}', shape], ['{"id":7,"allow":true}', shape], ['{"id":"a","allow":"true"}', shape], ['{"id":"a","allow":null}', shape],
      ['{"id":"","allow":true}', shape], [JSON.stringify({ id: "a".repeat(257), allow: true }), shape], [JSON.stringify({ id: "\u{1f600}".repeat(129), allow: true }), shape],
    ];
    for (const [body, text] of cases) {
      const r = await post(port, "/tools/answer", body);
      assert.deepEqual([r.status, r.text, headersOf(r)], [400, text, {}], body.slice(0, 40));
    }
  });

  // @spec DASH-SRV-HTTP-011, DASH-SRV-HTTP-018
  test("a body over 64 KiB is 413 `body too large` with no content type, and one that is not UTF-8 is 400 with the issue, on all four routes", async () => {
    const port = server().port;
    for (const path of ["/sink", "/control", "/mouth/routing", "/tools/answer"]) {
      const big = await post(port, path, "x".repeat(64 * 1024 + 1));
      assert.deepEqual([big.status, big.text, headersOf(big)], [413, "body too large", {}], path);
      const bad = await post(port, path, Buffer.from([0x7b, 0xff, 0x7d]));
      assert.deepEqual([bad.status, headersOf(bad)], [400, { "content-type": "application/json", "cache-control": "no-store" }], path);
      assert.deepEqual(JSON.parse(bad.text), { ok: false, issues: [{ path: "", message: "the body is not valid UTF-8" }] });
    }
  });

  // @spec DASH-SRV-HTTP-004, DSRV-RTE-012
  test("a body that is no JSON, or that an event schema refuses, is a 500 with no content type whose text begins with the error's name (`SyntaxError: `, `TypeError: `) or, for a zod error, with `[`", async () => {
    const port = server().port;
    const cases: [string, string, string][] = [
      ["/sink", "{nope", "SyntaxError"], ["/sink", "", "SyntaxError"], ["/sink", "null", "TypeError"],
      ["/sink", JSON.stringify({ event: "playing", seq: 0 }), "["], ["/sink", JSON.stringify({ event: "playing", id: "a", seq: 0, preview: false }), "["],
      ["/sink", JSON.stringify({ event: "done", id: "a", seq: 0, spokenText: "x" }), "["],
      ["/control", "{nope", "SyntaxError"], ["/control", "null", "TypeError"], ["/control", "{}", "["], ["/control", "[]", "["], ["/control", "7", "["],
      ["/control", JSON.stringify({ cmd: "shout" }), "["], ["/control", JSON.stringify({ cmd: "mute", text: 3 }), "["],
      ["/control", JSON.stringify({ cmd: "say", id: ID, text: "hi", preview: false }), "["], ["/control", JSON.stringify({ cmd: "say", id: ID, text: "hi", speed: 5 }), "["],
      ["/control", JSON.stringify({ cmd: "say", id: ID, text: "hi", route: "discord" }), "["],
    ];
    for (const [path, body, name] of cases) {
      const r = await post(port, path, body);
      assert.equal(r.status, 500, `${path} ${body}`);
      assert.deepEqual(headersOf(r), {}, `${path} ${body}`);
      assert.ok(r.text.startsWith(name === "[" ? name : `${name}: `), `${path} ${body}: ${r.text}`);
    }
  });

  // @spec DSRV-RTE-013, DASH-SRV-HTTP-004
  test("an accepted request whose publish fails, the server having no bus, is a 500 with no content type whose text begins `Error: `", async () => {
    const port = server().port;
    const cases: [string, unknown, Record<string, string>][] = [
      ["/sink", { event: "playing", id: "a", seq: 0 }, {}],
      ["/control", { cmd: "mute" }, bearer],
      ["/control", { cmd: "say", id: ID, text: "hi" }, bearer],
      ["/mouth/routing", { outputs: { discord: { enabled: true } } }, bearer],
      ["/tools/answer", { id: "a", allow: true }, bearer],
    ];
    for (const [path, body, headers] of cases) {
      const r = await json(port, path, body, headers);
      assert.equal(r.status, 500, path);
      assert.deepEqual(headersOf(r), {}, path);
      assert.ok(r.text.startsWith("Error: "), `${path}: ${r.text}`);
    }
  });

  // @spec DSRV-RTE-001
  test("a wrong method, HEAD and a trailing slash are the 404 `not found`; the query is ignored and a dot segment resolves", async () => {
    const port = server().port;
    for (const path of ["/sink", "/control", "/mouth/routing", "/tools/answer"]) {
      for (const [method, p] of [["GET", path], ["HEAD", path], ["PUT", path], ["DELETE", path], ["PATCH", path], ["POST", `${path}/`], ["POST", `${path}x`]] as const) {
        const r = await request(port, p, { method, headers: bearer, body: method === "POST" ? "{}" : undefined });
        assert.equal(r.status, 404, `${method} ${p}`);
        assert.deepEqual(headersOf(r), {}, `${method} ${p}`);
        if (method !== "HEAD") assert.equal(r.text, "not found");
      }
      for (const p of [`${path}?x=1`, `/a/..${path}`]) {
        const r = await post(port, p, "not json", {});
        assert.notEqual(r.status, 404, p);
      }
    }
  });

  // @spec DASH-HOST-002, DSRV-RTE-001
  test("the LAN listener serves POST /sink and answers 404 for the other three routes, with or without the token", async () => {
    const lan = server().lanPort;
    const sink = await json(lan, "/sink?x=1", { event: "x" }, {});
    assert.deepEqual([sink.status, sink.text], [400, "event must be 'playing' or 'done'"]);
    for (const path of ["/control", "/mouth/routing", "/tools/answer"]) {
      for (const headers of [{}, bearer]) {
        const r = await json(lan, path, { cmd: "mute" }, headers);
        assert.deepEqual([r.status, r.text, headersOf(r)], [404, "not found", {}], path);
      }
    }
  });

  // @spec DASH-HOST-005, DASH-SET-TOOL-002
  test("a foreign Origin is 403 `forbidden` on all four routes, on the LAN listener too for the sink, before the gate and the body", async () => {
    const s = server();
    for (const path of ["/sink", "/control", "/mouth/routing", "/tools/answer"]) {
      for (const origin of ["http://evil.example", "null", "https://127.0.0.1"]) {
        for (const headers of [{ origin }, { ...bearer, origin }]) {
          const r = await post(s.port, path, "{nope", headers);
          assert.deepEqual([r.status, r.text], [403, "forbidden"], `${path} ${origin}`);
        }
      }
    }
    const lan = await post(s.lanPort, "/sink", "{nope", { origin: "http://evil.example" });
    assert.deepEqual([lan.status, lan.text], [403, "forbidden"]);
  });
});
