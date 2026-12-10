import { test } from "node:test";
import assert from "node:assert/strict";
import type { IncomingMessage, ServerResponse } from "node:http";
import { request, type Reply } from "./http.js";
import { conformance } from "./suite.js";
import { readSection, writeSection } from "./store-raw.js";

/** The headers an answer carries less the ones that name the connection and the time and frame the body (the parsers' to choose, DSRV-HTTP-006). */
const headersOf = (r: Reply): Record<string, string> => {
  const out: Record<string, string> = {};
  for (const [k, v] of r.headers) if (!["date", "connection", "keep-alive", "content-length", "transfer-encoding"].includes(k)) out[k] = v.join(", ");
  return out;
};
const JSON_NO_STORE = { "cache-control": "no-store", "content-type": "application/json" };

type Handler = (req: IncomingMessage, res: ServerResponse) => void;
const json = (status: number, body: unknown, headers: Record<string, string> = {}): Handler => (_req, res) => {
  res.writeHead(status, { "content-type": "application/json", ...headers });
  res.end(typeof body === "string" ? body : JSON.stringify(body));
};
const detail = (r: Reply): string => {
  const b = JSON.parse(r.text) as { ok: boolean; detail: string };
  assert.equal(b.ok, false);
  return b.detail;
};
const VOICE = "the voice server";

/** Both pick lists, with the voice engine kokoro. */
conformance("GET /options/voices and /options/models", { seed: (s) => { assert.equal(s.setKey("voice.engine", "kokoro").ok, true); } }, (server) => {
  // @spec DASH-SET-OPT-001
  test("voices: fetched from <tts>/v1/audio/voices, sorted, without duplicates, as JSON.stringify writes them, no-store", async () => {
    const s = server();
    s.tts.use(json(200, { voices: ["bf_emma", "af_bella", "af_bella", "am_adam"] }));
    const r = await request(s.port, "/options/voices");
    assert.equal(r.status, 200);
    assert.deepEqual(headersOf(r), JSON_NO_STORE);
    assert.equal(r.text, '{"voices":["af_bella","am_adam","bf_emma"]}');
    assert.deepEqual(s.tts.hits.map((h) => `${h.method} ${h.url}`), ["GET /v1/audio/voices"]);
    assert.equal(s.tts.hits[0]!.headers.accept, "application/json");
  });

  // @spec DASH-SET-OPT-001, DASH-SET-OPT-002
  test("the lists are sorted by UTF-16 code unit and a voice id that is half of a surrogate pair is kept as its escape", async () => {
    const s = server();
    s.tts.use(json(200, '{"voices":["\\uff5e","\ud83d\ude00","z","Z","é","\\ud800"]}'));
    s.ollama.use(json(200, { models: [{ name: "\uff5e" }, { name: "\ud83d\ude00" }, { name: "z" }, { name: "Z" }] }));
    assert.equal((await request(s.port, "/options/voices")).text, JSON.stringify({ voices: ["Z", "z", "é", "\ud800", "\ud83d\ude00", "\uff5e"].toSorted() }));
    assert.equal((await request(s.port, "/options/models")).text, JSON.stringify({ models: ["Z", "z", "\ud83d\ude00", "\uff5e"] }));
  });

  // @spec DASH-SET-OPT-002
  test("models: fetched from <ollama>/api/tags, sorted, every name as often as it is listed, no-store", async () => {
    const s = server();
    s.ollama.use(json(200, { models: [{ name: "qwen3:8b", size: 1 }, { name: "llama3.2:3b" }, { name: "qwen3:8b" }, { name: "nomic-embed-text:latest" }] }));
    const r = await request(s.port, "/options/models");
    assert.equal(r.status, 200);
    assert.deepEqual(headersOf(r), JSON_NO_STORE);
    assert.equal(r.text, '{"models":["llama3.2:3b","nomic-embed-text:latest","qwen3:8b","qwen3:8b"]}');
    assert.deepEqual(s.ollama.hits.map((h) => `${h.method} ${h.url}`), ["GET /api/tags"]);
  });

  // @spec DASH-SET-OPT-001, DASH-SET-OPT-002
  test("the address is fixed: the query and the request's headers choose and reach nothing", async () => {
    const s = server();
    s.tts.use(json(200, { voices: ["ok"] }));
    s.ollama.use(json(200, { models: [{ name: "ok" }] }));
    const q = encodeURIComponent(s.voice.url);
    const headers = { authorization: "Bearer secret-caller-token", cookie: "a=b", "x-forwarded-host": s.voice.url };
    assert.equal((await request(s.port, `/options/voices?url=${q}&host=${q}`, { headers })).text, '{"voices":["ok"]}');
    assert.equal((await request(s.port, `/options/models?url=${q}`, { headers })).status, 200);
    assert.deepEqual(s.voice.hits, []);
    for (const h of [...s.tts.hits, ...s.ollama.hits]) for (const name of ["authorization", "cookie", "x-forwarded-host"]) assert.equal(h.headers[name], undefined, name);
    assert.deepEqual(s.tts.hits.map((h) => h.url), ["/v1/audio/voices"]);
  });

  // @spec DASH-SET-OPT-003
  test("a non-2xx answer is 502 naming the status and never the upstream's text", async () => {
    const s = server();
    const leak = "UPSTREAM-STACKTRACE-/srv/kokoro/secret.py";
    s.tts.use(json(503, `{"error":"${leak}"}`));
    s.ollama.use(json(404, "{}"));
    const a = await request(s.port, "/options/voices");
    assert.deepEqual([a.status, headersOf(a), a.text], [502, JSON_NO_STORE, `{"ok":false,"detail":"${VOICE} answered 503"}`]);
    assert.equal(s.tts.hits.length, 1, "not retried");
    assert.equal(detail(await request(s.port, "/options/models")), "Ollama answered 404");
    s.ollama.use((_q, res) => { res.writeHead(300); res.end(); });
    assert.equal(detail(await request(s.port, "/options/models")), "Ollama answered 300", "a status that is not one of the five redirects is a status");
  });

  // @spec DASH-SET-OPT-003
  test("a redirect is not followed and is unreachable, with a location or without", async () => {
    const s = server();
    for (const status of [301, 302, 303, 307, 308]) {
      s.tts.use((_q, res) => { res.writeHead(status, { location: `${s.voice.url}/v1/audio/voices` }); res.end(); });
      s.ollama.use((_q, res) => { res.writeHead(status, { location: `${s.voice.url}/api/tags` }); res.end(); });
      const a = await request(s.port, "/options/voices");
      assert.deepEqual([a.status, detail(a)], [502, `${VOICE} is unreachable`], String(status));
      assert.deepEqual([(await request(s.port, "/options/models")).status], [502]);
    }
    assert.deepEqual(s.voice.hits, [], "the redirect target was never contacted");
    s.tts.use((_q, res) => { res.writeHead(302); res.end(); });
    assert.equal(detail(await request(s.port, "/options/voices")), `${VOICE} is unreachable`);
  });

  // @spec DASH-SET-OPT-003
  test("a body of another shape is 502 with the text that names it, and the body is never echoed", async () => {
    const s = server();
    const leak = "ECHO-ME-NOT";
    const voices: [string, string, string][] = [
      ["not json", `<html>${leak}</html>`, "answered something other than JSON"], ["empty", "", "answered something other than JSON"],
      ["array", `["${leak}"]`, "answered a body that is not a voice list"], ["null", "null", "answered a body that is not a voice list"],
      ["no voices", `{"other":"${leak}"}`, "answered a body that is not a voice list"], ["voices not an array", `{"voices":"${leak}"}`, "answered a body that is not a voice list"],
      ["voice not a string", '{"voices":["a",5]}', "answered a body that is not a voice list"], ["voice object", `{"voices":[{"id":"${leak}"}]}`, "answered a body that is not a voice list"],
    ];
    for (const [name, body, text] of voices) {
      s.tts.use(json(200, body));
      const r = await request(s.port, "/options/voices");
      assert.deepEqual([r.status, headersOf(r), detail(r)], [502, JSON_NO_STORE, `${VOICE} ${text}`], name);
      assert.ok(!r.text.includes(leak), name);
    }
    for (const [name, body] of [["no models", '{"x":1}'], ["not an array", '{"models":"m"}'], ["no name", '{"models":[{"model":"m"}]}'], ["name not a string", '{"models":[{"name":5}]}'], ["a string", '{"models":["m"]}'], ["array", '[{"name":"m"}]']] as const) {
      s.ollama.use(json(200, body));
      assert.equal(detail(await request(s.port, "/options/models")), "Ollama answered a body that is not a model list", name);
    }
  });

  // @spec DASH-SET-OPT-004
  test("an answer over 1 MiB is 502 whether it is declared or streamed, and one just under is served", async () => {
    const s = server();
    s.tts.use(json(200, { voices: ["v".repeat(1024 * 1024 + 10)] }));
    const v = await request(s.port, "/options/voices");
    assert.deepEqual([v.status, detail(v)], [502, `${VOICE} answered more than 1 MiB`]);
    s.ollama.use((_q, res) => {
      res.writeHead(200, { "content-type": "application/json" });
      res.write('{"models":[{"name":"');
      const chunk = "v".repeat(64 * 1024);
      let n = 0;
      const tick = (): void => { if (res.destroyed) return; if (n++ < 40) { res.write(chunk); setImmediate(tick); } else res.end('"}]}'); };
      tick();
    });
    const m = await request(s.port, "/options/models");
    assert.deepEqual([m.status, detail(m)], [502, "Ollama answered more than 1 MiB"]);
    s.tts.use(json(200, { voices: ["v".repeat(1024 * 1024 - 64)] }));
    assert.equal((await request(s.port, "/options/voices")).status, 200);
  });

  // @spec DASH-SET-OPT-004
  test("a body that ends before its declared length is 502 dropped", async () => {
    const s = server();
    s.tts.use((_q, res) => { res.writeHead(200, { "content-length": "100" }); res.write('{"voices"'); setTimeout(() => res.destroy(), 20); });
    assert.equal(detail(await request(s.port, "/options/voices")), `${VOICE} dropped the answer`);
  });

  // @spec DASH-SET-OPT-004
  test("the LAN listener and every method but GET do not reach the pick lists", async () => {
    const s = server();
    s.tts.use(json(200, { voices: ["a"] }));
    s.ollama.use(json(200, { models: [{ name: "m" }] }));
    for (const p of ["/options/voices", "/options/models"]) assert.deepEqual([(await request(s.lanPort, p, { hosts: ["127.0.0.1"] })).status], [404], p);
    for (const method of ["POST", "PUT", "DELETE", "HEAD"]) assert.equal((await request(s.port, "/options/voices", { method })).status, 404, method);
    for (const p of ["/options/other", "/options/", "/options"]) assert.equal((await request(s.port, p)).status, 404, p);
    assert.deepEqual([s.tts.hits.length, s.ollama.hits.length], [0, 0]);
  });

  // @spec DASH-SET-OPT-003
  test("an upstream that does not answer within 3 s is 502 naming the time, whether it never answers or never ends its body", async () => {
    const s = server();
    s.tts.use(() => { /* never answers */ });
    s.ollama.use((_q, res) => { res.writeHead(200, { "content-type": "application/json" }); res.write('{"models":['); });
    const started = Date.now();
    const [a, b] = await Promise.all([request(s.port, "/options/voices"), request(s.port, "/options/models")]);
    assert.deepEqual([a.status, detail(a)], [502, `${VOICE} did not answer within 3 s`]);
    assert.deepEqual([b.status, detail(b)], [502, "Ollama did not answer within 3 s"]);
    assert.ok(Date.now() - started < 6000);
  });

  // @spec DASH-SET-OPT-003, DASH-SET-OPT-001
  test("an upstream nothing listens on is 502 unreachable and uncached", async () => {
    const s = server();
    s.tts.down();
    s.ollama.down();
    const a = await request(s.port, "/options/voices");
    assert.deepEqual([a.status, headersOf(a), a.text], [502, JSON_NO_STORE, `{"ok":false,"detail":"${VOICE} is unreachable"}`]);
    assert.equal(detail(await request(s.port, "/options/models")), "Ollama is unreachable");
  });
});

conformance("GET /options/voices with another voice engine", { seed: (s) => { assert.equal(s.setKey("voice.engine", "pocket").ok, true); } }, (server) => {
  // @spec DASH-SET-OPT-005
  test("is 502 'no voice list for engine <name>', no-store, and no voice server is asked", async () => {
    const s = server();
    s.tts.use(json(200, { voices: ["never"] }));
    const r = await request(s.port, "/options/voices");
    assert.deepEqual([r.status, headersOf(r), r.text], [502, JSON_NO_STORE, '{"ok":false,"detail":"no voice list for engine pocket"}']);
    assert.deepEqual(s.tts.hits, []);
  });
});

conformance("GET /options/voices with a configuration the store refuses", { seed: (s) => { assert.equal(s.setKey("voice.engine", "kokoro").ok, true); } }, (server) => {
  // @spec DASH-SET-OPT-001
  test("is a 500 {ok:false, detail} that is never cached, and no voice server is asked", async () => {
    const s = server();
    s.tts.use(json(200, { voices: ["a"] }));
    const voice = readSection(s.dataDir, "voice") as Record<string, unknown>;
    writeSection(s.dataDir, "voice", { ...voice, engine: "nonsense" });
    const r = await request(s.port, "/options/voices");
    assert.deepEqual([r.status, headersOf(r)], [500, JSON_NO_STORE]);
    assert.match(detail(r), /^the stored settings fail the schema:\n/);
    assert.deepEqual(s.tts.hits, []);
    writeSection(s.dataDir, "voice", voice);
    assert.equal((await request(s.port, "/options/voices")).status, 200);
  });
});

// ------------------------------------------------------------------------------------------------------------- /audio

const wav = (type: string | undefined, body: string | Buffer, status = 200): Handler => (_q, res) => {
  res.writeHead(status, type === undefined ? {} : { "content-type": type });
  res.end(body);
};

conformance("GET /audio/*", {}, (server) => {
  // @spec DASH-SRV-SINK-001
  test("answers the voice service's status and content-type and its bytes, uncached, and no other header of it", async () => {
    const s = server();
    s.voice.use((req, res) => {
      const h = { "x-secret": "1", etag: '"a"', "set-cookie": "a=b", "cache-control": "max-age=99", "content-disposition": "attachment" };
      if (req.url === "/audio/a1.wav") { res.writeHead(200, { "content-type": "audio/wav", ...h }); res.end("RIFFDATA"); } else if (req.url === "/audio/mp3") { res.writeHead(200, { "content-type": "audio/mpeg" }); res.end("ID3"); } else if (req.url === "/audio/none") { res.writeHead(200); res.end("raw"); } else if (req.url === "/audio/err") { res.writeHead(500, { "content-type": "text/plain" }); res.end("boom"); } else { res.writeHead(404); res.end("gone"); }
    });
    for (const [path, status, type, body] of [["/audio/a1.wav", 200, "audio/wav", "RIFFDATA"], ["/audio/mp3", 200, "audio/mpeg", "ID3"], ["/audio/none", 200, "audio/wav", "raw"], ["/audio/err", 500, "text/plain", "boom"], ["/audio/missing.wav", 404, "audio/wav", "gone"]] as const) {
      const r = await request(s.port, path);
      assert.deepEqual([r.status, headersOf(r), r.text], [status, { "cache-control": "no-store", "content-type": type }, body], path);
    }
  });

  // @spec DASH-SRV-SINK-001
  test("drops the query and passes none of the request's headers on", async () => {
    const s = server();
    s.voice.use(wav("audio/wav", "x"));
    const r = await request(s.port, "/audio/a.wav?token=SECRET&x=1", { headers: { authorization: "Bearer secret", cookie: "a=b", range: "bytes=0-1", "x-forwarded-for": "9.9.9.9", accept: "text/html" } });
    assert.equal(r.status, 200);
    assert.deepEqual(s.voice.hits.map((h) => h.url), ["/audio/a.wav"]);
    const h = s.voice.hits[0]!.headers;
    for (const name of ["authorization", "cookie", "range", "x-forwarded-for"]) assert.equal(h[name], undefined, name);
    assert.notEqual(h.accept, "text/html");
  });

  // @spec DASH-SRV-SINK-001, DSRV-RTE-001
  test("HEAD and every other method are the 404 and nothing reaches the voice service", async () => {
    const s = server();
    s.voice.use(wav("audio/wav", "x"));
    for (const method of ["HEAD", "POST", "PUT", "DELETE", "PATCH"]) assert.equal((await request(s.port, "/audio/a.wav", { method })).status, 404, method);
    assert.deepEqual(s.voice.hits, []);
  });

  // @spec DASH-SRV-SINK-001, DASH-HOST-002
  test("is served on the LAN listener as on the full surface", async () => {
    const s = server();
    s.voice.use(wav("audio/wav", "RIFFDATA"));
    for (const port of [s.port, s.lanPort]) {
      const r = await request(port, "/audio/a.wav", { hosts: ["127.0.0.1"] });
      assert.deepEqual([r.status, r.text, r.header("content-type")], [200, "RIFFDATA", "audio/wav"], String(port));
    }
  });

  // @spec DASH-SRV-SINK-001
  test("which paths are audio and what the voice service is sent follow the pathname of new URL(target)", async () => {
    const s = server();
    s.voice.use(wav("audio/wav", "RIFFDATA"));
    const table: [string, string | null][] = [
      ["/audio/a.wav", "/audio/a.wav"], ["/audio/", "/audio/"], ["/audio/?q", "/audio/"], ["/audio", null], ["/audio?x=1", null], ["/AUDIO/x", null],
      ["/audio//x", "/audio//x"], ["/audio/./x/../y", "/audio/y"], ["/audio/../health", null], ["/audio/%2e%2e/health", null], ["/audio/%2E%2E/%2e/y", null],
      ["/audio/..%2fx", "/audio/..%2fx"], ["/audio%2fx", null], ["//audio/x", null], ["/audio/%41%zz", "/audio/%41%zz"], ["/audio/x%00", "/audio/x%00"],
      ["/audio/@evil.example/x", "/audio/@evil.example/x"],
    ];
    for (const [target, want] of table) {
      const before = s.voice.hits.length;
      const r = await request(s.port, target);
      if (want === null) {
        assert.equal(s.voice.hits.length, before, `${target}: the voice service was asked`);
        assert.ok(r.text !== "RIFFDATA", target);
      } else {
        assert.deepEqual([r.status, r.text, s.voice.hits.at(-1)?.url, s.voice.hits.length], [200, "RIFFDATA", want, before + 1], target);
      }
    }
  });

  // @spec DASH-SRV-HTTP-004
  test("a body that ends before its declared length is a 500, and the server keeps serving", async () => {
    const s = server();
    s.voice.use((_q, res) => { res.writeHead(200, { "content-type": "audio/wav", "content-length": "100" }); res.write("abc"); setTimeout(() => res.destroy(), 20); });
    const r = await request(s.port, "/audio/cut.wav");
    assert.deepEqual([r.status, r.header("content-type"), r.header("cache-control"), r.text], [500, undefined, undefined, "TypeError: terminated"]);
    assert.equal((await request(s.port, "/health")).text, "ok");
  });

  // @spec DASH-SRV-HTTP-004
  test("a voice service nothing listens on is a 500", async () => {
    const s = server();
    s.voice.down();
    const r = await request(s.port, "/audio/a.wav");
    assert.deepEqual([r.status, r.header("content-type"), r.header("cache-control"), r.text], [500, undefined, undefined, "TypeError: fetch failed"]);
    assert.equal((await request(s.port, "/health")).text, "ok");
  });
});

