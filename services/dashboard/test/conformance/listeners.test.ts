import { test } from "node:test";
import assert from "node:assert/strict";
import { Conn, exchange, request } from "./http.js";
import { conformance } from "./suite.js";

const GET = (host: string, path = "/health", extra = ""): string => `GET ${path} HTTP/1.1\r\nHost: ${host}\r\n${extra}\r\n`;

conformance("keep-alive and framing of the listeners", {}, (server) => {
  const ports = (): [string, number][] => [["full surface", server().port], ["LAN listener", server().lanPort]];

  // @spec DSRV-HTTP-007
  test("a response to a request that keeps the connection alive carries keep-alive: timeout=5, on every kind of answer and on both listeners", async () => {
    for (const [name, port] of ports()) {
      const c = await Conn.open(port);
      try {
        const answers: [string, string][] = [
          ["200", GET("127.0.0.1")],
          ["302 or 200 of the page", GET("127.0.0.1", "/")],
          ["403 of a refused Host", GET("evil.example")],
          ["404", GET("127.0.0.1", "/nope")],
          // HTTP/1.0 cannot keep a connection alive over a chunked body, so whether a server does depends on how it frames the answer, which
          // the HTTP parsers decide (DSRV-HTTP-006): the case uses a file, which both servers frame by its length.
          ["HTTP/1.0 with keep-alive", "GET /favicon.svg HTTP/1.0\r\nHost: 127.0.0.1\r\nConnection: keep-alive\r\n\r\n"],
        ];
        for (const [what, text] of answers) {
          c.write(text);
          const r = await c.read();
          assert.equal(r.header("keep-alive"), "timeout=5", `${name}: ${what}: ${r.head}`);
        }
      } finally { c.destroy(); }
      // Not where the connection closes after the answer: `Connection: close` (as `request` sends it) and HTTP/1.0 without keep-alive.
      for (const version of ["1.1", "1.0"] as const) {
        const r = await request(port, "/health", { hosts: ["127.0.0.1"], version });
        assert.equal(r.status, 200);
        assert.equal(r.header("keep-alive"), undefined, `${name}: HTTP/${version} that closes`);
      }
    }
  });

  // @spec DASH-HOST-011
  test("an HTTP/1.1 request without a Host header is a 400 with connection: close and no body, before any other rule", async () => {
    const s = server();
    for (const port of [s.port, s.lanPort]) {
      for (const text of [
        "GET /health HTTP/1.1\r\nConnection: close\r\n\r\n",
        "POST /unlock/forget HTTP/1.1\r\nContent-Length: 0\r\nOrigin: http://evil.example\r\nConnection: close\r\n\r\n",
        "GET /x HTTP/1.1\r\nConnection: close\r\n\r\n",
      ]) {
        const r = await exchange(port, text);
        assert.equal(r.status, 400, `${text}: ${r.head}`);
        assert.equal(r.header("connection"), "close");
        assert.equal(r.body.length, 0);
      }
      // An HTTP/1.0 request without one is held to the Host rule.
      const old = await request(port, "/health", { hosts: [] });
      assert.deepEqual([old.status, old.text], [403, "forbidden"]);
    }
  });

  // @spec DSRV-HTTP-005
  test("a connection kept alive that carries no byte for about 6 s is closed without an answer, on both listeners, whether idle or in the middle of a request", async () => {
    const s = server();
    const idle = async (port: number, half: boolean): Promise<{ ms: number; extra: number }> => {
      const c = await Conn.open(port);
      c.write(GET("127.0.0.1"));
      assert.equal((await c.read()).status, 200);
      const answered = Date.now();
      if (half) c.write("GET /health HTTP/1.1\r\nHost: 127.0.0.1\r\n"); // a header block that is never finished
      await c.closed;
      return { ms: c.closedAt! - answered, extra: c.pending };
    };
    const runs = await Promise.all([[s.port, false], [s.lanPort, false], [s.port, true], [s.lanPort, true]].map(([p, h]) => idle(p as number, h as boolean)));
    for (const r of runs) {
      assert.equal(r.extra, 0, "closed without answering");
      assert.ok(r.ms >= 5_000, `not before the idle time: ${r.ms} ms`);
      assert.ok(r.ms <= 9_000, `soon after it: ${r.ms} ms`);
    }
  });
});
