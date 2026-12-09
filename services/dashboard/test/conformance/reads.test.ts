import { test } from "node:test";
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { TOKEN } from "./daemon.js";
import { request, type Reply } from "./http.js";
import { conformance } from "./suite.js";
import { readSection, writeSection } from "./store-raw.js";

/**
 * The headers a read route answers with, less the ones that name the connection and the time and the ones that frame the body (the
 * parsers' to choose, DSRV-HTTP-006: the Node server frames these answers chunked and the binary by length): what the two servers must agree on.
 */
const headersOf = (r: Reply): Record<string, string> => {
  const out: Record<string, string> = {};
  for (const [k, v] of r.headers) if (!["date", "connection", "keep-alive", "content-length", "transfer-encoding"].includes(k)) out[k] = v.join(", ");
  return out;
};

/** The body is what `JSON.stringify` writes for what it parses to: numbers, escapes and member order are JavaScript's. */
const canonical = (r: Reply): unknown => {
  const parsed: unknown = JSON.parse(r.text);
  assert.equal(JSON.stringify(parsed), r.text, "the body is not the canonical JSON text of its value");
  return parsed;
};

const JSON_NO_STORE = { "cache-control": "no-store", "content-type": "application/json" };
const READ_ROUTES = ["/personality", "/services", "/services/manifest", "/services/control", "/egress"];

/** `GET /services` of a server that has seen no heartbeat. */
const SERVICES = '{"services":[{"service":"chat","state":"unknown","restarts":0},{"service":"salience","state":"unknown","restarts":0,"needs":[{"service":"affect","state":"unknown"},{"service":"cortex","state":"unknown"}]},{"service":"affect","state":"unknown","restarts":0},{"service":"memory","state":"unknown","restarts":0},{"service":"cortex","state":"unknown","restarts":0,"needs":[{"service":"salience","state":"unknown"},{"service":"affect","state":"unknown"},{"service":"memory","state":"unknown"},{"service":"tools","state":"unknown"}]},{"service":"tools","state":"unknown","restarts":0,"needs":[{"service":"memory","state":"unknown"}]},{"service":"voice","state":"unknown","restarts":0},{"service":"avatar","state":"unknown","restarts":0,"needs":[{"service":"voice","state":"unknown"}]},{"service":"eyes","state":"unknown","restarts":0},{"service":"ears","state":"unknown","restarts":0},{"service":"mouth","state":"unknown","restarts":0,"needs":[{"service":"voice","state":"unknown"}]},{"service":"connector-discord","state":"unknown","restarts":0}]}';

const PERSONALITY = "You are Coco.\nCafé ☕ 😀   tab\t\n";

conformance("GET /personality with a personality stored", { seed: (s) => { const w = s.write({ personality: PERSONALITY }); assert.equal(w.ok, true); } }, (server) => {
  // @spec DASH-SRV-HTTP-005
  test("answers the stored text, text/plain with a charset and no cache-control", async () => {
    const r = await request(server().port, "/personality");
    assert.equal(r.status, 200);
    assert.equal(r.body.toString("utf8"), PERSONALITY);
    assert.deepEqual(headersOf(r), { "content-type": "text/plain; charset=utf-8" });
  });
});

conformance("GET /personality with none stored", { seed: (s) => { const w = s.write({ personality: null }); assert.equal(w.ok, true); } }, (server) => {
  // @spec DASH-SRV-HTTP-005
  test("answers an empty body, text/plain with a charset and no cache-control", async () => {
    const r = await request(server().port, "/personality");
    assert.equal(r.status, 200);
    assert.equal(r.text, "");
    assert.deepEqual(headersOf(r), { "content-type": "text/plain; charset=utf-8" });
  });
});

conformance("the services reads and the 404 rules of the read routes", {}, (server) => {
  // @spec DASH-SRV-FEED-006, DSRV-RTE-002
  test("GET /services lists every known service unknown, as JSON.stringify writes it, with no-store", async () => {
    const r = await request(server().port, "/services");
    assert.equal(r.status, 200);
    assert.deepEqual(headersOf(r), JSON_NO_STORE);
    canonical(r);
    // Recorded from the Node server: the same list, in the same order, with the same text.
    assert.equal(r.text, SERVICES);
  });

  // @spec DASH-SRV-HTTP-014, DSRV-RTE-002
  test("GET /services/manifest lists the twenty units in manifest order with no-store", async () => {
    const r = await request(server().port, "/services/manifest");
    assert.equal(r.status, 200);
    assert.deepEqual(headersOf(r), JSON_NO_STORE);
    const { units } = canonical(r) as { units: Record<string, unknown>[] };
    assert.equal(units.length, 20);
    for (const u of units) assert.deepEqual(Object.keys(u), ["id", "config", "uses", "requires", "pause", "test", "infra", "defaultMode"]);
    assert.ok(units.some((u) => u.id === "connector-discord"));
    // Recorded from the Node server: the same bytes.
    assert.equal(r.body.length, 4176);
    assert.equal(createHash("sha256").update(r.body).digest("hex"), "6128797c4ab267d30aa61c4b98afce79fcbafdc293f870e785c5d606e53c5323");
  });

  // @spec DASH-SRV-CTRL-007
  test("GET /services/control reports compose, no --advanced and no session, with no-store", async () => {
    const r = await request(server().port, "/services/control");
    assert.equal(r.status, 200);
    assert.equal(r.text, '{"runtime":"compose","advanced":false,"unlocked":false}');
    assert.deepEqual(headersOf(r), JSON_NO_STORE);
    const bearer = await request(server().port, "/services/control", { headers: { authorization: `Bearer ${TOKEN}` } });
    assert.equal(bearer.text, '{"runtime":"compose","advanced":false,"unlocked":false}', "a bearer token is not a session");
    const garbage = await request(server().port, "/services/control", { headers: { cookie: "cohost_session=garbage" } });
    assert.equal(garbage.text, '{"runtime":"compose","advanced":false,"unlocked":false}');
  });

  // @spec DASH-SRV-CTRL-007
  test("GET /services/control reports unlocked for a request that holds the session an unlock leaves", async () => {
    const s = server();
    const minted = await request(s.port, "/unlock/link", { method: "POST", headers: { authorization: `Bearer ${TOKEN}` } });
    const url = new URL((JSON.parse(minted.text) as { url: string }).url);
    const unlocked = await request(s.port, url.pathname + url.search);
    const cookie = (unlocked.one("set-cookie") ?? "").split(";")[0]!;
    const r = await request(s.port, "/services/control", { headers: { cookie } });
    assert.equal(r.text, '{"runtime":"compose","advanced":false,"unlocked":true}');
  });

  // @spec DSRV-RTE-001, DASH-SRV-HTTP-003
  test("a wrong method, HEAD and a trailing slash are the 404, and the query string is ignored", async () => {
    const s = server();
    for (const path of READ_ROUTES) {
      // `PUT /personality` is a gated write of a later slice; the Node server answers it 401 where the binary has no such route yet.
      for (const method of ["POST", "PUT", "DELETE", "PATCH", "OPTIONS"].filter((m) => !(m === "PUT" && path === "/personality"))) {
        const r = await request(s.port, path, { method });
        assert.deepEqual([r.status, r.text, r.header("content-type")], [404, "not found", undefined], `${method} ${path}`);
      }
      const head = await request(s.port, path, { method: "HEAD" });
      assert.equal(head.status, 404, `HEAD ${path}`);
      assert.equal(head.body.length, 0);
      for (const p of [`${path}/`, `${path}x`, path.toUpperCase()]) assert.deepEqual([(await request(s.port, p)).status, (await request(s.port, p)).text], [404, "not found"], p);
      for (const p of [`${path}?x=1`, `${path}?`, `/x/..${path}`, `//evil.com${path}`]) assert.equal((await request(s.port, p)).status, 200, p);
    }
  });

  // @spec DSRV-RTE-001, DASH-HOST-EGR-002, DASH-HOST-002
  test("the LAN listener answers 404 for every read route", async () => {
    const s = server();
    for (const path of READ_ROUTES) {
      const r = await request(s.lanPort, path, { hosts: ["127.0.0.1"] });
      assert.deepEqual([r.status, r.text], [404, "not found"], path);
    }
  });
});

conformance("GET /egress over a seeded configuration", {
  seed: (s) => {
    for (const [k, v] of [["network.lan", ["corp.example.com"]], ["voice.engine", "openai"], ["voice.openai.base_url", "https://user:pw-URL-SECRET@api.example.com/v1"], ["llm.provider", "anthropic"]] as const) {
      const r = s.setKey(k, v);
      assert.equal(r.ok, true, JSON.stringify(r));
    }
  },
}, (server) => {
  // @spec DASH-HOST-EGR-001, DASH-HOST-EGR-003, DSRV-RTE-002
  test("answers the destinations of the stored settings with no cache-control, and no secret in them", async () => {
    const r = await request(server().port, "/egress");
    assert.equal(r.status, 200);
    assert.deepEqual(headersOf(r), { "content-type": "application/json" });
    const { destinations } = canonical(r) as { destinations: Record<string, unknown>[] };
    assert.deepEqual(destinations.find((d) => d.service === "voice"), { service: "voice", data: "text", engine: "openai", host: "api.example.com", offLan: true });
    assert.deepEqual(destinations.find((d) => d.service === "cortex"), { service: "cortex", data: "text", engine: "anthropic", hosted: "anthropic", offLan: true });
    assert.ok(destinations.some((d) => d.service === "ears" && d.data === "audio"));
    assert.ok(!r.text.includes("pw-URL-SECRET"));
  });

  // @spec DASH-HOST-EGR-004
  test("answers 500 {ok, detail} with no-store for settings the store refuses, lists every issue, and never caches it", async () => {
    const s = server();
    const voice = readSection(s.dataDir, "voice") as Record<string, unknown>;
    const llm = readSection(s.dataDir, "llm") as Record<string, unknown>;
    writeSection(s.dataDir, "voice", { ...voice, engine: "nonsense" });
    writeSection(s.dataDir, "llm", { ...llm, temperature: 99 });
    const r = await request(s.port, "/egress");
    assert.equal(r.status, 500);
    assert.deepEqual(headersOf(r), JSON_NO_STORE);
    const body = canonical(r) as { ok: boolean; detail: string };
    assert.deepEqual(Object.keys(body), ["ok", "detail"]);
    assert.equal(body.ok, false);
    assert.ok(body.detail.startsWith("the stored settings fail the schema:\n"), body.detail);
    assert.match(body.detail, /voice\.engine/);
    assert.match(body.detail, /llm\.temperature/);
    writeSection(s.dataDir, "voice", voice);
    writeSection(s.dataDir, "llm", llm);
    assert.equal((await request(s.port, "/egress")).status, 200, "a failure is never cached");
  });
});
