import { test } from "node:test";
import assert from "node:assert/strict";
import { TOKEN } from "./daemon.js";
import { request, type Reply } from "./http.js";
import { conformance } from "./suite.js";

const bearer = { authorization: `Bearer ${TOKEN}` };
const TEXT = "text/plain; charset=utf-8";
const COOKIE_NAME = "cohost_session";

/** The headers an answer carries, less the connection's and the framing's (the parsers' to choose, DSRV-HTTP-006). */
const headersOf = (r: Reply): Record<string, string> => {
  const out: Record<string, string> = {};
  for (const [k, v] of r.headers) if (!["date", "connection", "keep-alive", "content-length", "transfer-encoding"].includes(k)) out[k] = v.join(", ");
  return out;
};

// None of these cases publishes a request: a server that is given no Redis has nothing to answer a published request, so every case
// stops at the gate, at a 400 or 413, or at a 404. The cases that reach memory are in feed-redis.test.ts.
conformance("the /viewers routes that answer without memory", {}, (server) => {
  const body = JSON.stringify({ name: "x", regular: true });

  // @spec DASH-VIEWERS-007
  test("every /viewers path, whatever the method, answers 401 `unauthorized` as text/plain with www-authenticate before anything else is looked at", async () => {
    const port = server().port;
    const routes: [string, string][] = [
      ["GET", "/viewers"], ["GET", "/viewers/"], ["GET", "/viewers/k"], ["POST", "/viewers/k/notes/1/delete"], ["POST", "/viewers/deletions/1/restore"],
      ["POST", "/viewers/k/clear"], ["POST", "/viewers/regular"], ["POST", "/viewers/links"], ["POST", "/viewers/links/1/delete"], ["GET", "/viewers/a/b/c/d/e"],
      ["DELETE", "/viewers/k"], ["PUT", "/viewers"], ["PATCH", "/viewers/x"], ["OPTIONS", "/viewers/x"], ["POST", "/viewers/deletions/%E0%A4%A/restore"],
    ];
    for (const [method, path] of routes) {
      for (const auth of [undefined, "Bearer wrong", `Bearer ${TOKEN}x`, TOKEN, "Basic abc"]) {
        const r = await request(port, path, { method, body: method === "POST" ? body : undefined, headers: auth === undefined ? {} : { authorization: auth } });
        assert.equal(r.status, 401, `${method} ${path} with ${auth}`);
        assert.deepEqual(headersOf(r), { "content-type": TEXT, "www-authenticate": "Bearer" }, `${method} ${path}`);
        assert.equal(r.text, "unauthorized");
      }
    }
    for (const method of ["HEAD"]) {
      const r = await request(port, "/viewers", { method });
      assert.deepEqual([r.status, r.header("content-type"), r.header("www-authenticate")], [401, TEXT, "Bearer"]);
    }
  });

  // @spec DSRV-RTE-013, DASH-VIEWERS-008
  test("a /viewers request whose publish fails, the server having no bus, is a 500 with no content type whose text begins `Error: `", async () => {
    const r = await request(server().port, "/viewers", { headers: bearer });
    assert.equal(r.status, 500);
    assert.deepEqual(headersOf(r), {});
    assert.ok(r.text.startsWith("Error: "), r.text);
  });

  // @spec DASH-VIEWERS-007, DASH-SRV-CTRL-011
  test("a session cookie opens a /viewers route as it does any gated route: a read with no Origin or its own, a write with its own Origin only", async () => {
    const s = server();
    const link = await request(s.port, "/unlock/link", { method: "POST", headers: bearer });
    const url = new URL((JSON.parse(link.text) as { url: string }).url);
    const unlocked = await request(s.port, url.pathname + url.search);
    assert.equal(unlocked.status, 303);
    const cookie = (unlocked.one("set-cookie") ?? "").split(";")[0]!;
    assert.ok(cookie.startsWith(`${COOKIE_NAME}=`), cookie);
    const own = `http://127.0.0.1:${s.port}`;
    // An unknown path passes the gate and ends in a 404, so nothing is published.
    const read = (headers: Record<string, string>) => request(s.port, "/viewers/a/b/c/d/e", { headers });
    const write = (headers: Record<string, string>) => request(s.port, "/viewers/a/b/c/d/e", { method: "POST", body: "{}", headers });
    assert.equal((await read({ cookie })).status, 404, "a read with no Origin");
    assert.equal((await read({ cookie, origin: own })).status, 404, "a read with its own Origin");
    assert.equal((await write({ cookie, origin: own })).status, 404, "a write with its own Origin");
    assert.equal((await write({ cookie })).status, 401, "a write with no Origin");
    assert.equal((await read({ cookie, origin: "http://evil.example" })).status, 401, "a read from another origin");
    assert.equal((await read({ cookie, authorization: "Bearer wrong" })).status, 401, "Authorization alone judges the request");
    assert.equal((await read({ cookie: `${COOKIE_NAME}=forged.value` })).status, 401);
    assert.equal((await read({})).status, 401);
  });

  // @spec DASH-VIEWERS-009
  test("a POST body is read and checked before the path: 413, 400 for a body that is no object or a reason that is no string, whatever the path", async () => {
    const port = server().port;
    for (const path of ["/viewers/k/clear", "/viewers/regular", "/viewers/a/b/c/d/e", "/viewers"]) {
      const big = await request(port, path, { method: "POST", headers: bearer, body: "x".repeat(65 * 1024) });
      assert.deepEqual([big.status, big.text, headersOf(big)], [413, "body too large", { "content-type": TEXT }], path);
      for (const bad of ["{nope", "[1]", "null", "7", '"s"', "{} x", "﻿{}"]) {
        const r = await request(port, path, { method: "POST", headers: bearer, body: bad });
        assert.deepEqual([r.status, r.text, headersOf(r)], [400, "body must be a JSON object", { "content-type": TEXT }], `${path} ${JSON.stringify(bad)}`);
      }
      for (const reason of ["1", "null", "true", "[]", "{}"]) {
        const r = await request(port, path, { method: "POST", headers: bearer, body: `{"reason":${reason}}` });
        assert.deepEqual([r.status, r.text, headersOf(r)], [400, "reason must be a string", { "content-type": TEXT }], `${path} ${reason}`);
      }
    }
  });

  // @spec DASH-VIEWERS-006, DASH-VIEWERS-018
  test("a regular or link body without its fields is 400 `body needs ...`, JavaScript's blank text counting as blank", async () => {
    const port = server().port;
    const regular = ["{}", '{"regular":true}', '{"name":"   ","regular":true}', '{"key":"k","regular":"yes"}', '{"key":"k"}', '{"key":5,"regular":true}', '{"name":"","key":" ","regular":true}', '{"key":"\\u00a0\\ufeff\\u2028","regular":true}'];
    for (const b of regular) {
      const r = await request(port, "/viewers/regular", { method: "POST", headers: bearer, body: b });
      assert.deepEqual([r.status, r.text, headersOf(r)], [400, "body needs a boolean regular and a key or a name", { "content-type": TEXT }], b);
    }
    const links = ["{}", '{"discordId":"123"}', '{"key":"k"}', '{"discordId":" ","key":"k"}', '{"discordId":5,"key":"k"}', '{"discordId":"1","name":"  ","key":" "}'];
    for (const b of links) {
      const r = await request(port, "/viewers/links", { method: "POST", headers: bearer, body: b });
      assert.deepEqual([r.status, r.text, headersOf(r)], [400, "body needs a discordId and a key or a name", { "content-type": TEXT }], b);
    }
  });

  // @spec DASH-VIEWERS-024, DASH-VIEWERS-002, DASH-VIEWERS-004
  test("an unknown path, a path with a malformed escape (the restore route's included) and a method the path does not take are 404 `not found` as text/plain", async () => {
    const port = server().port;
    const refused: [string, string][] = [
      ["GET", "/viewers/a/b"], ["GET", "/viewers/a/b/c/d/e"], ["GET", "/viewers/%E0%A4%A"], ["GET", "/viewers/%"], ["GET", "/viewers/%FF"],
      ["DELETE", "/viewers/k"], ["PUT", "/viewers/k"], ["PATCH", "/viewers"], ["OPTIONS", "/viewers"],
      ["POST", "/viewers"], ["POST", "/viewers/"], ["POST", "/viewers/k"], ["POST", "/viewers/k/notes/1"], ["POST", "/viewers/links/x"], ["POST", "/viewers/deletions/1"],
      ["POST", "/viewers/regular/x"], ["POST", "/viewers/k/notes//delete"], ["POST", "/viewers/links//delete"], ["POST", "/viewers/links/%zz/delete"], ["POST", "/viewers//clear"],
      ["POST", "/viewers/%zz/clear"], ["POST", "/viewers/k/notes/%zz/delete"],
      ["POST", "/viewers/deletions/%E0%A4%A/restore"], ["POST", "/viewers/deletions/%/restore"], ["POST", "/viewers/deletions/%FF/restore"],
    ];
    for (const [method, path] of refused) {
      const r = await request(port, path, { method, headers: bearer, body: method === "POST" ? "{}" : undefined });
      assert.equal(r.status, 404, `${method} ${path}`);
      assert.deepEqual([r.text, headersOf(r)], ["not found", { "content-type": TEXT }], `${method} ${path}`);
    }
    // A path that only starts like /viewers is not a viewers route: the server's plain 404, whatever the token.
    const other = await request(port, "/viewersx", { headers: bearer });
    assert.deepEqual([other.status, other.text, headersOf(other)], [404, "not found", {}]);
  });

  // @spec DASH-VIEWERS-025, DASH-HOST-002
  test("the LAN listener answers every /viewers request that passes its rules 404 `not found`, with or without the token, and refuses a bad Host or a foreign Origin 403 first", async () => {
    const s = server();
    for (const [method, path] of [["GET", "/viewers"], ["GET", "/viewers/k"], ["POST", "/viewers/regular"], ["POST", "/viewers/k/clear"], ["DELETE", "/viewers/k"]] as const) {
      for (const headers of [{}, bearer]) {
        const r = await request(s.lanPort, path, { method, hosts: ["127.0.0.1"], headers, body: method === "POST" ? body : undefined });
        assert.deepEqual([r.status, r.text], [404, "not found"], `${method} ${path}`);
      }
    }
    const badHost = await request(s.lanPort, "/viewers", { hosts: ["evil.example"], headers: bearer });
    assert.equal(badHost.status, 403, "a bad Host");
    const foreign = await request(s.lanPort, "/viewers/k/clear", { method: "POST", hosts: ["127.0.0.1"], headers: { ...bearer, origin: "http://evil.example" }, body });
    assert.equal(foreign.status, 403, "a foreign Origin on a POST");
  });
});
