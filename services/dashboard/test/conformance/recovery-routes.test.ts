import { test } from "node:test";
import assert from "node:assert/strict";
import { request } from "./http.js";
import { sameAsNode, conformance } from "./suite.js";
import { TOKEN } from "./daemon.js";

const bearer = { authorization: `Bearer ${TOKEN}`, "content-type": "application/json" };

// The daemon seeds the store with no terminal, so its recovery key starts unconfirmed (STORE-KEY-002): the cases below read it, refuse its
// confirmation without the token, confirm it and read it again. The recovery-mode run of these routes is in `recovery.test.ts`.
conformance("the /recovery routes of normal mode", {}, (server, kind) => {
  // @spec DASH-HOST-RCV-004, DASH-HOST-RCV-029, DSRV-RTE-113, DSRV-RTE-114
  test("GET /recovery reports the unconfirmed key; the confirm passes the gate, clears it and answers 204", async () => {
    const s = server();
    const state = async (): Promise<unknown[]> => { const r = await request(s.port, "/recovery"); return [r.status, r.text, r.header("content-type"), r.header("cache-control")]; };
    const before = await state();
    assert.deepEqual(before, [200, '{"active":false,"recoveryKeyUnconfirmed":true}', "application/json", "no-store"]);
    const refused = await request(s.port, "/recovery/key-confirmed", { method: "POST" });
    assert.equal(refused.status, 401);
    sameAsNode(kind, "key-confirmed refused", [refused.status, refused.text, refused.header("content-type"), refused.header("www-authenticate")]);
    assert.deepEqual(await state(), before, "a refused confirm changes nothing");
    const ok = await request(s.port, "/recovery/key-confirmed", { method: "POST", headers: bearer, body: "{}" });
    assert.equal(ok.status, 204);
    sameAsNode(kind, "key-confirmed", [ok.status, ok.text, ok.header("content-type"), ok.header("cache-control")]);
    assert.deepEqual(await state(), [200, '{"active":false}', "application/json", "no-store"]);
  });

  // @spec DASH-HOST-RCV-010, DSRV-RTE-115
  test("every other POST under /recovery is a 409 with or without the token", async () => {
    const s = server();
    const seen: unknown[] = [];
    for (const op of ["set", "reset", "reset-all", "restore", "import", "key", "discard-credentials", "raw", "", "key-confirmed/", "x/y"]) {
      for (const headers of [{}, bearer]) {
        const r = await request(s.port, `/recovery/${op}`, { method: "POST", headers, body: "{}" });
        assert.equal(r.status, 409, op);
        seen.push([op, r.status, r.text, r.header("content-type"), r.header("cache-control")]);
      }
    }
    sameAsNode(kind, "recovery 409", seen);
    for (const [method, path] of [["POST", "/recovery"], ["PUT", "/recovery"], ["GET", "/recovery/"], ["GET", "/recovery/key-confirmed"], ["DELETE", "/recovery/set"]] as const) {
      const r = await request(s.port, path, { method, headers: bearer });
      assert.deepEqual([r.status, r.text], [404, "not found"], `${method} ${path}`);
    }
  });
});
