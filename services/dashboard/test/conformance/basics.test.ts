import { test } from "node:test";
import assert from "node:assert/strict";
import { request } from "./http.js";
import { conformance } from "./suite.js";

conformance("health, the 404 and request paths", {}, (server) => {
  // @spec DASH-SRV-HTTP-002
  test("GET /health is 200 ok for any method, and a HEAD has no body", async () => {
    const s = server();
    for (const method of ["GET", "POST", "PUT", "DELETE", "PATCH", "OPTIONS"]) {
      const r = await request(s.port, "/health", { method });
      assert.deepEqual([r.status, r.text], [200, "ok"], method);
    }
    const q = await request(s.port, "/health?x=1");
    assert.deepEqual([q.status, q.text], [200, "ok"]);
    const head = await request(s.port, "/health", { method: "HEAD" });
    assert.equal(head.status, 200);
    assert.equal(head.body.length, 0);
  });

  // @spec DASH-SRV-HTTP-003
  test("a request that matches no route is a 404 `not found` with no content type", async () => {
    const s = server();
    for (const [method, path] of [["GET", "/nope"], ["POST", "/nope"], ["GET", "/healthz"], ["GET", "/index.html"], ["GET", "/cohostx"], ["GET", "/cohost.html"], ["DELETE", "/unlock"]] as const) {
      const r = await request(s.port, path, { method });
      assert.deepEqual([r.status, r.text], [404, "not found"], `${method} ${path}`);
      assert.equal(r.header("content-type"), undefined, `${method} ${path}`);
    }
  });

  // @spec DASH-SRV-HTTP-019
  test("a request is routed by the path the URL standard gives for its target: dot segments are removed and a target of two slashes names a host", async () => {
    const s = server();
    for (const target of ["/x/../health", "//evil.com/health", "/./health", "/health/../health", "//x//../health"]) {
      const r = await request(s.port, target);
      assert.deepEqual([r.status, r.text], [200, "ok"], target);
    }
    assert.equal((await request(s.port, "/x/health")).status, 404);
    assert.equal((await request(s.port, "/x/../nope")).status, 404);
  });

  // @spec DASH-SRV-HTTP-020
  test("a target that does not parse as a URL is a 500 with the error text on the full surface, after the Host check", async () => {
    const s = server();
    const r = await request(s.port, "//");
    assert.deepEqual([r.status, r.text], [500, "TypeError: Invalid URL"]);
    assert.equal((await request(s.port, "//", { hosts: ["evil.example"] })).status, 403, "the Host rule comes first");
  });

  // @spec DASH-SRV-HTTP-021
  test("a target that does not parse as a URL is a 404 `not found` on the LAN listener, after the Host check", async () => {
    const s = server();
    const r = await request(s.lanPort, "//", { hosts: ["127.0.0.1"] });
    assert.deepEqual([r.status, r.text], [404, "not found"]);
    assert.equal((await request(s.lanPort, "//", { hosts: ["evil.example"] })).status, 403, "the Host rule comes first");
    for (const target of ["/x/../health", "//evil.com/health", "/./health"]) {
      assert.deepEqual([(await request(s.lanPort, target, { hosts: ["127.0.0.1"] })).status], [200], `LAN ${target}`);
    }
  });
});
