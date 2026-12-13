import { test } from "node:test";
import assert from "node:assert/strict";
import { connect } from "node:net";
import { setTimeout as sleep } from "node:timers/promises";
import { request, type Reply } from "./http.js";
import { conformance } from "./suite.js";
import { TOKEN } from "./daemon.js";

const accepts = (port: number): Promise<boolean> => new Promise((resolve) => {
  const c = connect(port, "127.0.0.1");
  c.once("connect", () => { c.destroy(); resolve(true); });
  c.once("error", () => resolve(false));
});
const json = (r: Reply): unknown => JSON.parse(r.text);
const cookieNamed = (r: Reply, name: string): string => (r.all("set-cookie").find((c) => c.startsWith(`${name}=`)) ?? "").split(";")[0]!;
const APP_WINDOW = "this is done in the cohost app's window, on the machine cohost runs on";

// The server starts over a store that holds no control token, in a temporary directory of its own (the daemon's `setup` option): setup
// mode listens on the stored port and nothing else does. The cases run in order; the last finishes setup and finds normal mode.
conformance("setup mode", { setup: true }, (server) => {
  let owner = "";
  let generated = "";
  const asOwner = (s: { port: number }): Record<string, string> => ({ cookie: owner, origin: `http://127.0.0.1:${s.port}`, "content-type": "application/json" });

  // @spec DASH-HOST-SETUP-001, DASH-HOST-SETUP-003, DSRV-START-003, DESK-HEAD-008, DESK-HEAD-010
  test("a store with no token starts setup mode: one listener, the warning with its url, and the app's line with the note under it", async () => {
    const s = server();
    assert.equal(await accepts(s.lanPort), false, "no LAN listener");
    assert.match(s.unlockLine, new RegExp(`^Unlock this browser: http://127\\.0\\.0\\.1:${s.port}/unlock\\?n=`));
    const at = s.stdout.indexOf(s.unlockLine);
    assert.equal(s.stdout[at + 1], "This link works only in a browser on this machine: it opens the setup screen.");
    assert.ok(s.stdout.some((l) => l.includes("setup mode: no control token is set; finish setup in the app's window") && l.includes(`http://127.0.0.1:${s.port}`)), s.stdout.join("\n"));
    const r = await request(s.port, "/setup");
    assert.deepEqual([r.status, r.text, r.header("content-type"), r.header("cache-control")], [200, '{"active":true,"owner":false,"tokenSet":false}', "application/json", "no-store"]);
    assert.deepEqual(json(await request(s.port, "/recovery")), { active: false, recoveryKeyUnconfirmed: true });
  });

  // @spec DASH-HOST-SETUP-002, DASH-HOST-SETUP-009, DASH-SHELL-OWN-005
  test("a request that is not the owner's is told nothing and changes nothing: 403 on the setup writes and the key, 503 elsewhere", async () => {
    const s = server();
    const bearer = { authorization: `Bearer ${TOKEN}`, "content-type": "application/json" };
    for (const headers of [{}, bearer]) {
      for (const [method, path, body] of [["POST", "/setup/token", '{"generate":true}'], ["POST", "/setup/finish", "{}"], ["GET", "/store/recovery-key", undefined]] as const) {
        const r = await request(s.port, path, { method, headers, ...(body !== undefined ? { body } : {}) });
        assert.deepEqual([r.status, json(r)], [403, { ok: false, detail: APP_WINDOW }], `${method} ${path}`);
        assert.doesNotMatch(r.text, /cohost-key-1:/);
      }
    }
    for (const [method, path] of [["GET", "/services"], ["GET", "/config/voice"], ["POST", "/control"], ["GET", "/ws"], ["GET", "/nope"]] as const) {
      const r = await request(s.port, path, { method });
      assert.deepEqual([r.status, json(r)], [503, { ok: false, detail: "cohost is not set up yet: setup is finished in the cohost app's window" }], `${method} ${path}`);
    }
    assert.equal((await request(s.port, "/unlock/link", { method: "POST", headers: bearer })).status, 409);
    assert.equal((await request(s.port, "/health")).status, 200);
    assert.deepEqual(json(await request(s.port, "/setup")), { active: true, owner: false, tokenSet: false });
  });

  // @spec DASH-HOST-SETUP-004, DASH-HOST-SETUP-005, DASH-SHELL-OWN-003, DASH-SET-STORE-008
  test("the link the app printed gives the owner session alone, which sets a generated token, reads the recovery key and cannot finish before a token is set", async () => {
    const s = server();
    const opened = await request(s.port, s.unlockLine.slice(s.unlockLine.indexOf("/unlock")));
    assert.equal(opened.status, 303);
    assert.equal(opened.all("set-cookie").length, 1, "no session cookie: setup mode has no session key");
    owner = cookieNamed(opened, "cohost_owner");
    assert.notEqual(owner, "");
    assert.deepEqual(json(await request(s.port, "/setup", { headers: { cookie: owner } })), { active: true, owner: true, tokenSet: false });

    const early = await request(s.port, "/setup/finish", { method: "POST", headers: asOwner(s), body: "{}" });
    assert.equal(early.status, 409);
    for (const body of ['{"token":"too short"}', '{"token":12345678901234567890123456789012}', '{"generate":false}', "{}", "[]", "not json"]) {
      const r = await request(s.port, "/setup/token", { method: "POST", headers: asOwner(s), body });
      assert.equal(r.status, 400, body);
    }
    assert.deepEqual(json(await request(s.port, "/setup", { headers: { cookie: owner } })), { active: true, owner: true, tokenSet: false });

    const set = await request(s.port, "/setup/token", { method: "POST", headers: asOwner(s), body: '{"generate":true}' });
    assert.deepEqual([set.status, set.header("cache-control")], [200, "no-store"]);
    const answer = json(set) as { ok: boolean; token: string };
    assert.equal(answer.ok, true);
    assert.ok(answer.token.length >= 32);
    generated = answer.token;

    const key = await request(s.port, "/store/recovery-key", { headers: { cookie: owner } });
    assert.deepEqual([key.status, key.header("cache-control")], [200, "no-store"]);
    assert.match((json(key) as { recoveryKey: string }).recoveryKey, /^cohost-key-1:/);
    const confirmed = await request(s.port, "/recovery/key-confirmed", { method: "POST", headers: asOwner(s) });
    assert.equal(confirmed.status, 204);
    assert.deepEqual(json(await request(s.port, "/recovery")), { active: false });
    // Neither secret is in what the app wrote.
    const written = `${s.stdout.join("\n")}\n${s.stderr.join("")}`;
    assert.ok(!written.includes(generated));
    assert.doesNotMatch(written, /cohost-key-1:/);
  });

  // @spec DASH-HOST-SETUP-005, DSRV-START-003, DSRV-EMB-026, DESK-HEAD-009, DSRV-OWN-001
  test("finish is answered, then normal mode starts on both listeners with a fresh line, the generated token and the same owner session", async () => {
    const s = server();
    const done = await request(s.port, "/setup/finish", { method: "POST", headers: asOwner(s), body: "{}" });
    assert.deepEqual([done.status, json(done)], [200, { ok: true }]);
    const deadline = Date.now() + 30_000;
    for (;;) {
      if (await accepts(s.lanPort)) {
        const r = await request(s.port, "/setup").catch(() => undefined);
        if (r?.status === 200 && r.text === '{"active":false}') break;
      }
      assert.ok(Date.now() < deadline, `normal mode did not start: ${s.stdout.join("\n")}`);
      await sleep(20);
    }
    assert.equal(s.stdout.filter((l) => l.startsWith("Unlock this browser: ")).length, 2, "a fresh line for normal mode");
    assert.equal(s.stdout.filter((l) => l.includes("only in a browser on this machine")).length, 1, "no note under normal mode's line");
    assert.ok(s.stdout.some((l) => l.includes("setup is finished")));
    const control = json(await request(s.port, "/services/control", { headers: { cookie: owner } })) as { owner: boolean };
    assert.equal(control.owner, true, "one owner key serves the run");
    const withToken = await request(s.port, "/unlock/link", { method: "POST", headers: { authorization: `Bearer ${generated}` } });
    assert.equal(withToken.status, 200, "the token setup made passes the gate");
    assert.equal((await request(s.port, "/unlock/link", { method: "POST", headers: { authorization: `Bearer ${TOKEN}` } })).status, 401);
    // Outside setup mode the setup writes are refused: 403 for anyone but the owner, 409 for the owner.
    const late = await request(s.port, "/setup/token", { method: "POST", headers: { authorization: `Bearer ${generated}`, "content-type": "application/json" }, body: '{"generate":true}' });
    assert.equal(late.status, 403);
    const lateOwner = await request(s.port, "/setup/token", { method: "POST", headers: asOwner(s), body: '{"generate":true}' });
    assert.deepEqual([lateOwner.status, json(lateOwner)], [409, { ok: false, detail: "the dashboard is not in setup mode: a control token is already set" }]);
    assert.equal((await request(s.port, "/unlock/link", { method: "POST", headers: { authorization: `Bearer ${generated}` } })).status, 200, "the refused write replaced nothing");
  });
});
