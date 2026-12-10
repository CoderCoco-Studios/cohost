import { test } from "node:test";
import assert from "node:assert/strict";
import { TOKEN } from "./daemon.js";
import { request, type Json, type Reply } from "./http.js";
import { conformance } from "./suite.js";

const bearer = { authorization: `Bearer ${TOKEN}` };
const TEXT = "text/plain; charset=utf-8";

/** The headers an answer carries, less the connection's and the framing's (the parsers' to choose, DSRV-HTTP-006). */
const headersOf = (r: Reply): Record<string, string> => {
  const out: Record<string, string> = {};
  for (const [k, v] of r.headers) if (!["date", "connection", "keep-alive", "content-length", "transfer-encoding"].includes(k)) out[k] = v.join(", ");
  return out;
};
const post = (port: number, path: string, body: string | Buffer, headers: Record<string, string> = bearer) => request(port, path, { method: "POST", headers, body });
const json = (port: number, path: string, body: Json, headers: Record<string, string> = bearer) => post(port, path, JSON.stringify(body), headers);

const LEVEL = "level must be 'service' or 'bus'";
const AS = "as must be chat, speech, vision or tool";
const BLANK = "text must be a non-blank string";
const SOURCE_ONLY = "source is only for level: bus, as: speech";
const SOURCE_TAG = "source must match [a-z][a-z0-9-]{0,31}";
const UNIT = "unit must be a unit of the stack";
const SALIENCE = "type must be one of salience's test inputs: chat.message, speech.heard, vision.summary";
const chat = { platform: "twitch", user: "bob", text: "hi" };

// A server that is given no Redis has no bus and no heartbeat, so every unit is `unknown`: every case here stops at the gate, at a 400 or
// a 413, at the 409 of a unit that is not running, or at a 404. The accepted requests are in feed-redis.test.ts, which reads each stream
// entry back.
conformance("the injection routes that answer without a bus", {}, (server) => {
  // @spec MOD-TEST-004, DSRV-RTE-019, DASH-SRV-INJ-011
  test("both routes answer a plain-text 401 before the body is read, whatever the credential", async () => {
    const port = server().port;
    for (const path of ["/inject/text", "/inject/event"]) {
      for (const auth of [undefined, "Bearer wrong", `Bearer ${TOKEN}x`, TOKEN, "Basic abc", "Bearer "]) {
        for (const body of ["{nope", "x".repeat(70 * 1024)]) {
          const r = await post(port, path, body, auth === undefined ? {} : { authorization: auth });
          assert.deepEqual([r.status, r.text, headersOf(r)], [401, "unauthorized", { "www-authenticate": "Bearer" }], `${path} ${auth}`);
        }
      }
    }
  });

  // @spec DASH-SRV-INJ-001, MOD-TEST-004, DSRV-RTE-019
  test("a body over 64 KiB is 413 `body too large` as text/plain", async () => {
    const port = server().port;
    for (const path of ["/inject/text", "/inject/event"]) {
      const r = await post(port, path, "x".repeat(64 * 1024 + 1));
      assert.deepEqual([r.status, r.text, headersOf(r)], [413, "body too large", { "content-type": TEXT }], path);
    }
  });

  // @spec DSRV-RTE-019, DASH-SRV-HTTP-018
  test("a body that is not UTF-8 is 400 with the issue, and one that is no JSON or no object is 400 with its text", async () => {
    const port = server().port;
    for (const path of ["/inject/text", "/inject/event"]) {
      const bad = await post(port, path, Buffer.from([0x7b, 0xff, 0x7d]));
      assert.deepEqual([bad.status, headersOf(bad)], [400, { "content-type": "application/json", "cache-control": "no-store" }], path);
      assert.deepEqual(JSON.parse(bad.text), { ok: false, issues: [{ path: "", message: "the body is not valid UTF-8" }] });
      for (const [body, text] of [["not json", "body must be JSON"], ["", "body must be JSON"], ["﻿{}", "body must be JSON"], ["{", "body must be JSON"],
        ["[1]", "body must be a JSON object"], ["null", "body must be a JSON object"], ["7", "body must be a JSON object"], ['"s"', "body must be a JSON object"], ["true", "body must be a JSON object"]] as const) {
        const r = await post(port, path, body);
        assert.deepEqual([r.status, r.text, headersOf(r)], [400, text, { "content-type": TEXT }], `${path} ${body}`);
      }
    }
  });

  // @spec DASH-SRV-INJ-001, DSRV-RTE-019
  test("the text checks run in inject.ts's order with its texts, JavaScript's whitespace is blank and a null `as` is chat but a null `remember` is refused", async () => {
    const port = server().port;
    const platform = "platform must be twitch, youtube or discord";
    const service = "service-level text injection supports only as: chat or tool; use level: bus for speech/vision";
    const cases: [Json, string][] = [
      [{}, LEVEL], [{ level: null, text: "x" }, LEVEL], [{ level: "nope", text: "x" }, LEVEL], [{ level: "Bus", text: "x" }, LEVEL], [{ level: "x", as: "y", text: " " }, LEVEL],
      [{ level: "bus", as: "weird", text: "x" }, AS], [{ level: "bus", as: 3, text: "x" }, AS], [{ level: "bus", as: "", text: "x" }, AS], [{ level: "bus", as: "weird", text: " " }, AS],
      [{ level: "bus", as: "tool", text: " " }, "as: tool is for level: service only"],
      [{ level: "bus" }, BLANK], [{ level: "bus", text: 5 }, BLANK], [{ level: "bus", text: null }, BLANK], [{ level: "bus", text: "   " }, BLANK],
      [{ level: "bus", text: "  ﻿ 　\t\n" }, BLANK], [{ level: "bus", text: " ", remember: "x" }, BLANK],
      [{ level: "bus", text: "x", remember: "yes" }, "remember must be a boolean"], [{ level: "bus", text: "x", remember: null }, "remember must be a boolean"],
      [{ level: "bus", text: "x", remember: 1 }, "remember must be a boolean"], [{ level: "bus", text: "x", remember: "x", user: 5 }, "remember must be a boolean"],
      [{ level: "bus", text: "x", user: 5 }, "user must be a string"], [{ level: "bus", text: "x", user: null }, "user must be a string"],
      [{ level: "bus", text: "x", user: 5, platform: "irc" }, "user must be a string"],
      [{ level: "bus", text: "x", platform: "irc" }, platform], [{ level: "bus", text: "x", platform: null }, platform], [{ level: "bus", text: "x", platform: 3 }, platform], [{ level: "bus", text: "x", platform: "Twitch" }, platform],
      [{ level: "bus", text: "x", isMod: "x", isSub: 1 }, "isMod must be a boolean"], [{ level: "bus", text: "x", isMod: null }, "isMod must be a boolean"], [{ level: "bus", text: "x", isSub: 1 }, "isSub must be a boolean"],
      [{ level: "service", as: "speech", text: "x" }, service], [{ level: "service", as: "vision", text: "x" }, service],
      [{ level: "service", as: "speech", text: "x", platform: "irc" }, platform], [{ level: "service", as: "speech", text: "x", source: "desk" }, service],
      [{ level: "bus", text: "hi", source: "desktop" }, SOURCE_ONLY], [{ level: "bus", as: "vision", text: "hi", source: "desktop" }, SOURCE_ONLY],
      [{ level: "service", text: "hi", source: "desktop" }, SOURCE_ONLY], [{ level: "service", as: "tool", text: "hi", source: "desktop" }, SOURCE_ONLY], [{ level: "bus", text: "hi", source: null }, SOURCE_ONLY],
      [{ level: "bus", as: "speech", text: "hi", source: 3 }, SOURCE_TAG], [{ level: "bus", as: "speech", text: "hi", source: null }, SOURCE_TAG], [{ level: "bus", as: "speech", text: "hi", source: ["desk"] }, SOURCE_TAG],
      ...["Desktop", "1abc", "has space", "", "x_y", "-x", "desk\n", "dés", "a".repeat(33)].map((source): [Json, string] => [{ level: "bus", as: "speech", text: "hi", source }, SOURCE_TAG]),
    ];
    for (const [body, text] of cases) {
      const r = await json(port, "/inject/text", body);
      assert.deepEqual([r.status, r.text, headersOf(r)], [400, text, { "content-type": TEXT }], JSON.stringify(body));
    }
  });

  // @spec MOD-TEST-002, DSRV-RTE-019
  test("a unit that is no unit and a type that is no input of it are 400 with inject.ts's texts", async () => {
    const port = server().port;
    const cases: [Json, string][] = [
      [{ type: "chat.message", data: chat }, UNIT], [{ unit: "nope", type: "chat.message", data: chat }, UNIT], [{ unit: 7, type: "chat.message", data: chat }, UNIT],
      [{ unit: null, type: "chat.message" }, UNIT], [{ unit: "redis", type: "chat.message", data: chat }, UNIT], [{ unit: "tts-pocket", type: "chat.message", data: chat }, UNIT], [{ unit: "nope" }, UNIT],
      [{ unit: "cortex", type: "chat.message", data: chat }, "type must be one of cortex's test inputs: attention.focus"],
      [{ unit: "chat", type: "text", data: {} }, "type must be one of chat's test inputs: none"], [{ unit: "eyes", type: "image", data: {} }, "type must be one of eyes's test inputs: none"],
      [{ unit: "salience", type: "no.such", data: {} }, SALIENCE], [{ unit: "salience", data: {} }, SALIENCE], [{ unit: "salience", type: 3 }, SALIENCE], [{ unit: "salience", type: null }, SALIENCE],
      [{ unit: "salience", type: "brain.say", data: {} }, SALIENCE], [{ unit: "voice", type: "chat.message", data: chat }, "type must be one of voice's test inputs: brain.say"],
      [{ unit: "avatar", type: "memory.recall.request" }, "type must be one of avatar's test inputs: brain.say, affect.state"],
    ];
    for (const [body, text] of cases) {
      const r = await json(port, "/inject/event", body);
      assert.deepEqual([r.status, r.text, headersOf(r)], [400, text, { "content-type": TEXT }], JSON.stringify(body));
    }
  });

  // @spec DSRV-EVT-003, MOD-TEST-002
  test("data the schema refuses is 400 `{ok: false, issues}` as JSON with the dotted paths zod reports, ahead of the not-running refusal", async () => {
    const port = server().port;
    const say = { id: "s", text: "hi", emotion: "neutral" };
    const cases: [Json, string[]][] = [
      [{ unit: "salience", type: "chat.message", data: { platform: "irc", user: 7 } }, ["platform", "user", "text"]],
      [{ unit: "salience", type: "chat.message" }, [""]],
      [{ unit: "salience", type: "chat.message", data: null }, [""]],
      [{ unit: "salience", type: "chat.message", data: [] }, [""]],
      [{ unit: "salience", type: "chat.message", data: "x" }, [""]],
      [{ unit: "voice", type: "brain.say", data: { ...say, route: "file" } }, ["route"]],
      [{ unit: "voice", type: "brain.say", data: { ...say, route: ["file", 5] } }, ["route.1"]],
      [{ unit: "cortex", type: "attention.focus", data: { reason: "r", score: "high", focus: { x: 1 } } }, ["score", "focus.kind", "focus.text"]],
    ];
    for (const [body, paths] of cases) {
      const r = await json(port, "/inject/event", body);
      assert.deepEqual([r.status, headersOf(r)], [400, { "content-type": "application/json" }], JSON.stringify(body));
      const j = JSON.parse(r.text) as { ok: boolean; issues: { path: string; message: string }[] };
      assert.deepEqual(Object.keys(j), ["ok", "issues"]);
      assert.equal(j.ok, false);
      assert.deepEqual(j.issues.map((i) => i.path), paths, JSON.stringify(body));
      assert.ok(j.issues.every((i) => Object.keys(i).join() === "path,message" && typeof i.message === "string" && i.message.length > 0));
    }
  });

  // @spec DSRV-RTE-020
  test("an injection for a unit that is unknown is 409 `{ok: false, detail}` as JSON after the checks, and a bus-level text is not refused for it", async () => {
    const port = server().port;
    const refused = async (path: string, body: Json, unit: string) => {
      const r = await json(port, path, body);
      assert.deepEqual([r.status, r.text, headersOf(r)], [409, JSON.stringify({ ok: false, detail: `service not running: ${unit}` }), { "content-type": "application/json" }], JSON.stringify(body));
    };
    await refused("/inject/text", { level: "service", text: "hi" }, "chat");
    await refused("/inject/text", { level: "service", as: "chat", text: "hi", user: "bob", remember: true }, "chat");
    await refused("/inject/text", { level: "service", as: "tool", text: "stream_info" }, "tools");
    await refused("/inject/event", { unit: "salience", type: "chat.message", data: chat }, "salience");
    await refused("/inject/event", { unit: "affect", type: "vision.summary", data: { text: "x" } }, "affect");
    // a check that fails comes first
    const r = await json(port, "/inject/text", { level: "service", text: " " });
    assert.deepEqual([r.status, r.text], [400, BLANK]);
    // bus level is never refused for a unit: with no bus the publish fails instead, as the engine's own text (see writes.test.ts)
    const bus = await json(port, "/inject/text", { level: "bus", text: "hi" });
    assert.equal(bus.status, 500);
    assert.ok(bus.text.startsWith("Error: "), bus.text);
    assert.deepEqual(headersOf(bus), {});
  });

  // @spec DSRV-RTE-001, DSRV-RTE-019
  test("a wrong method, HEAD and a trailing slash are the 404 `not found`; the query is ignored and a dot segment resolves", async () => {
    const port = server().port;
    for (const path of ["/inject/text", "/inject/event"]) {
      for (const [method, p] of [["GET", path], ["HEAD", path], ["PUT", path], ["DELETE", path], ["PATCH", path], ["POST", `${path}/`], ["POST", `${path}x`]] as const) {
        const r = await request(port, p, { method, headers: bearer, body: method === "POST" ? "{}" : undefined });
        assert.equal(r.status, 404, `${method} ${p}`);
        assert.deepEqual(headersOf(r), {}, `${method} ${p}`);
        if (method !== "HEAD") assert.equal(r.text, "not found");
      }
      for (const p of [`${path}?x=1`, `/a/..${path}`]) {
        const r = await post(port, p, "not json");
        assert.deepEqual([r.status, r.text], [400, "body must be JSON"], p);
      }
    }
  });

  // @spec DASH-HOST-002, DSRV-RTE-021
  test("the LAN listener answers 404 for both routes, with or without the token", async () => {
    const lan = server().lanPort;
    for (const path of ["/inject/text", "/inject/event"]) {
      for (const headers of [{}, bearer]) {
        const r = await json(lan, path, { level: "bus", text: "hi" }, headers);
        assert.deepEqual([r.status, r.text, headersOf(r)], [404, "not found", {}], path);
      }
    }
  });

  // @spec DASH-HOST-005
  test("a foreign Origin is 403 `forbidden` on both routes, before the gate and the body", async () => {
    const port = server().port;
    for (const path of ["/inject/text", "/inject/event"]) {
      for (const origin of ["http://evil.example", "null", "https://127.0.0.1"]) {
        for (const headers of [{ origin }, { ...bearer, origin }]) {
          const r = await post(port, path, "{nope", headers);
          assert.deepEqual([r.status, r.text], [403, "forbidden"], `${path} ${origin}`);
        }
      }
    }
  });
});
