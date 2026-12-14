import { test } from "node:test";
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { TOKEN } from "./daemon.js";
import { request, type Reply } from "./http.js";
import { conformance } from "./suite.js";
import { readSection, writeSection } from "./store-raw.js";

/**
 * The headers a read route answers with, less the ones that name the connection and the time and the ones that frame the body (the
 * parsers' to choose, DSRV-HTTP-006: the recorded answers were framed chunked and the binary frames by length): what the recorded answers and the binary's must agree on.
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
    assert.deepEqual(r.body, Buffer.from(PERSONALITY, "utf8"));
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
    // The recorded answer: the same list, in the same order, with the same text.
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
    // The recorded answer: the same bytes.
    assert.equal(r.body.length, 4176);
    assert.equal(createHash("sha256").update(r.body).digest("hex"), "6128797c4ab267d30aa61c4b98afce79fcbafdc293f870e785c5d606e53c5323");
  });

  // @spec DASH-SRV-CTRL-007
  test("GET /services/control reports compose, no --advanced and no session, with no-store", async () => {
    const r = await request(server().port, "/services/control");
    assert.equal(r.status, 200);
    assert.equal(r.text, '{"runtime":"compose","advanced":false,"unlocked":false,"owner":false}');
    assert.deepEqual(headersOf(r), JSON_NO_STORE);
    const bearer = await request(server().port, "/services/control", { headers: { authorization: `Bearer ${TOKEN}` } });
    assert.equal(bearer.text, '{"runtime":"compose","advanced":false,"unlocked":false,"owner":false}', "a bearer token is not a session");
    const garbage = await request(server().port, "/services/control", { headers: { cookie: "cohost_session=garbage" } });
    assert.equal(garbage.text, '{"runtime":"compose","advanced":false,"unlocked":false,"owner":false}');
  });

  // @spec DASH-SRV-CTRL-007
  test("GET /services/control reports unlocked for a request that holds the session an unlock leaves", async () => {
    const s = server();
    const minted = await request(s.port, "/unlock/link", { method: "POST", headers: { authorization: `Bearer ${TOKEN}` } });
    const url = new URL((JSON.parse(minted.text) as { url: string }).url);
    const unlocked = await request(s.port, url.pathname + url.search);
    const cookie = (unlocked.one("set-cookie") ?? "").split(";")[0]!;
    const r = await request(s.port, "/services/control", { headers: { cookie } });
    assert.equal(r.text, '{"runtime":"compose","advanced":false,"unlocked":true,"owner":false}');
  });

  // @spec DSRV-RTE-001, DASH-SRV-HTTP-003
  test("a wrong method, HEAD and a trailing slash are the 404, and the query string is ignored", async () => {
    const s = server();
    for (const path of READ_ROUTES) {
      // `PUT /personality` is a gated write: it answers 401 without the token.
      for (const method of ["POST", "PUT", "DELETE", "PATCH", "OPTIONS"].filter((m) => !(m === "PUT" && path === "/personality"))) {
        const r = await request(s.port, path, { method });
        assert.deepEqual([r.status, r.text, r.header("content-type")], [404, "not found", undefined], `${method} ${path}`);
      }
      const head = await request(s.port, path, { method: "HEAD" });
      assert.equal(head.status, 404, `HEAD ${path}`);
      assert.equal(head.body.length, 0);
      for (const p of [`${path}/`, `${path}x`, path.toUpperCase()]) assert.deepEqual([(await request(s.port, p)).status, (await request(s.port, p)).text], [404, "not found"], p);
      const plain = await request(s.port, path);
      for (const p of [`${path}?x=1`, `${path}?`, `/x/..${path}`, `//evil.com${path}`]) {
        const same = await request(s.port, p);
        assert.deepEqual([same.status, same.text, headersOf(same)], [200, plain.text, headersOf(plain)], p);
      }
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

/** `GET /egress` over the configuration the case below seeds, with `TTS_URL`, `STT_URL` and `OLLAMA_URL` unset: held to the recorded answer. */
const EGRESS = '{"destinations":[{"service":"voice","data":"text","engine":"openai","host":"api.example.com","offLan":true},{"service":"ears","data":"audio","engine":"speaches","host":"127.0.0.1","offLan":false},{"service":"eyes","data":"frames","engine":"ollama","host":"127.0.0.1","offLan":false},{"service":"cortex","data":"text","engine":"anthropic","hosted":"anthropic","offLan":true}]}';
/** `GET /egress` after the case below has written an engine and a temperature the store refuses: held to the recorded answer. */
const EGRESS_REFUSED = '{"ok":false,"detail":"the stored settings fail the schema:\\n  llm.temperature: Too big: expected number to be <=2\\n  voice.engine: Invalid option: expected one of \\"kokoro\\"|\\"openai\\"|\\"pocket\\"|\\"stub\\""}';

conformance("GET /egress over a seeded configuration", {
  seed: (s) => {
    for (const [k, v] of [["network.lan", ["corp.example.com"]], ["voice.engine", "openai"], ["voice.openai.base_url", "https://user:pw-URL-SECRET@api.example.com/v1"], ["llm.provider", "anthropic"]] as const) {
      const r = s.setKey(k, v);
      assert.equal(r.ok, true, JSON.stringify(r));
    }
  },
}, (server) => {
  // @spec DASH-HOST-EGR-001, DASH-HOST-EGR-003, DSRV-RTE-002, DSRV-RTE-003
  test("answers the destinations of the stored settings with no cache-control, and no secret in them", async () => {
    const r = await request(server().port, "/egress");
    assert.equal(r.status, 200);
    assert.deepEqual(headersOf(r), { "content-type": "application/json" });
    // The exact text: the list's order, every member and its order, and the default service addresses (127.0.0.1:8880, :8000 and :11434).
    assert.equal(r.text, EGRESS);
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
    assert.equal(r.text, EGRESS_REFUSED);
    writeSection(s.dataDir, "voice", voice);
    writeSection(s.dataDir, "llm", llm);
    const again = await request(s.port, "/egress");
    assert.equal(again.status, 200, "a failure is never cached");
    assert.equal(again.text, EGRESS);
  });
});

const DAEMON_STOPPED = "Cannot connect to the Docker daemon at unix:///var/run/docker.sock. Is the docker daemon running?";

// The server probes the `docker` the daemon puts first on `PATH` (a script that answers as a stopped daemon does) and no other.
conformance("GET /stack against the daemon's fake docker", {}, (server) => {
  // @spec DASH-HOST-STACK-001, DASH-HOST-STACK-029, DASH-SRV-CTRL-005
  test("answers the probe of the stopped daemon: docker unavailable with its message, no container, the app's version alone, ungated, JSON.stringify's text, no-store", async () => {
    const deadline = Date.now() + 30_000;
    let r = await request(server().port, "/stack");
    while (!r.text.includes(DAEMON_STOPPED)) {
      if (Date.now() > deadline) assert.fail(`the server never reported the probe: ${r.text}`);
      await new Promise((done) => setTimeout(done, 50));
      r = await request(server().port, "/stack");
    }
    assert.equal(r.status, 200);
    assert.deepEqual(headersOf(r), JSON_NO_STORE);
    const body = canonical(r) as Record<string, unknown>;
    assert.deepEqual(Object.keys(body).filter((k) => k !== "derived"), ["state", "docker", "bus", "action", "last", "services", "version"]);
    assert.deepEqual([body.state, body.docker, body.action, body.last, body.services], ["docker-unavailable", { ok: false, detail: DAEMON_STOPPED }, null, null, []]);
    assert.deepEqual(Object.keys(body.version as object), ["app"], "no stack version without a container");
  });
});

conformance("GET /latency over a Redis that cannot be reached", {}, (server) => {
  // @spec DASH-SRV-HTTP-022, DASH-SRV-HTTP-024
  test("answers 503 with the bus error after `cannot reach Redis: `, no-store, without a token and with no URL in it", async () => {
    const r = await request(server().port, "/latency");
    assert.equal(r.status, 503);
    assert.deepEqual(headersOf(r), JSON_NO_STORE);
    const body = canonical(r) as { ok: boolean; detail: string };
    assert.equal(body.ok, false);
    assert.match(body.detail, /^cannot reach Redis: .+/);
    assert.doesNotMatch(body.detail, /redis:\/\//);
  });

  // @spec DASH-SRV-HTTP-023
  test("refuses a count that is not a whole number from 1 to 100000 before it reads anything", async () => {
    for (const q of ["count=abc", "count=0", "count=100001", "count=", "count=1.5"]) {
      const r = await request(server().port, `/latency?${q}`);
      assert.equal(r.status, 400, q);
      assert.equal(r.text, '{"ok":false,"detail":"count must be a whole number from 1 to 100000"}', q);
      assert.deepEqual(headersOf(r), JSON_NO_STORE);
    }
  });

  // @spec DASH-SRV-HTTP-022
  test("is not served on the LAN listener", async () => {
    const r = await request(server().lanPort, "/latency", { hosts: ["127.0.0.1"] });
    assert.equal(r.status, 404);
  });
});
