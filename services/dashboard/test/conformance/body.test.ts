import { test } from "node:test";
import assert from "node:assert/strict";
import { TOKEN } from "./daemon.js";
import { request } from "./http.js";
import { conformance, todoFor } from "./suite.js";

const bearer = { authorization: `Bearer ${TOKEN}` };

conformance("the body reader", {}, (server, kind) => {
  // @spec DASH-SRV-HTTP-015
  test("a body that no route reads is drained and does not make the answer a 413", async () => {
    const r = await request(server().port, "/unlock/link", { method: "POST", headers: bearer, body: "x".repeat(200 * 1024) });
    assert.equal(r.status, 200, r.text);
  });

  // Neither server has a route that reads a body in common yet: `PUT /personality` is the Node server's, and the crate's first body route
  // lands with the routes of slice 2. These cases run on the Node server and are todo on the crate until then. The accepted body
  // (exactly 64 KiB, a byte order mark kept) is saved and published on the bus, which needs a Redis, so it waits for the slice that has one.
  const why = "the crate has no route that reads a body until slice 2 (PUT /personality is a 404 here)";

  // @spec DASH-SRV-HTTP-011, DASH-SRV-HTTP-015
  test("a body over 64 KiB on a route that reads one is 413 body too large", { ...todoFor(kind, "rust", why) }, async () => {
    const big = await request(server().port, "/personality", { method: "PUT", headers: { ...bearer, "content-type": "text/plain" }, body: "x".repeat(64 * 1024 + 1) });
    assert.deepEqual([big.status, big.text], [413, "body too large"]);
  });

  // @spec DASH-SRV-HTTP-018
  test("a body that is not valid UTF-8 is 400 with the issue and nothing is saved", { ...todoFor(kind, "rust", why) }, async () => {
    const s = server();
    for (const bad of [[0x80], [0xc3], [0xc0, 0xaf], [0xed, 0xa0, 0xbd]]) {
      const r = await request(s.port, "/personality", { method: "PUT", headers: { ...bearer, "content-type": "text/plain" }, body: Buffer.concat([Buffer.from("# Coco "), Buffer.from(bad)]) });
      assert.equal(r.status, 400, JSON.stringify(bad));
      assert.deepEqual(JSON.parse(r.text), { ok: false, issues: [{ path: "", message: "the body is not valid UTF-8" }] });
    }
  });
});
