import { test } from "node:test";
import assert from "node:assert/strict";
import { request } from "./http.js";
import { KINDS, startServer } from "./daemon.js";

// `--open` is the binary-level case: the server is started with it and the fake opener on PATH receives the link.
for (const kind of KINDS) {
  // @spec DASH-SHELL-UNL-014
  test(`[${kind}] --open passes the start's unlock link once, as the last argument, to the platform's opener`, async () => {
    const s = await startServer(kind, { open: true });
    try {
      const url = s.unlockLine.slice("Unlock this browser: ".length);
      const calls = await s.waitForOpener((l) => l.length >= 1);
      assert.equal(calls.length, 1, JSON.stringify(calls));
      assert.ok(calls[0]!.endsWith(` ${url}`), `${calls[0]} does not end with the link ${url}`);
      // The link is the one the server printed: it unlocks, once.
      assert.equal((await request(s.port, new URL(url).pathname + new URL(url).search)).status, 303);
      assert.equal(s.openerCalls().length, 1, "no second call");
    } finally { await s.stop(); }
  });

  // @spec DASH-SHELL-UNL-014
  test(`[${kind}] without --open no opener is called`, async () => {
    const s = await startServer(kind);
    try {
      // The server answers, so the start has finished; the opener has had every chance to run.
      assert.equal((await request(s.port, "/health")).status, 200);
      assert.deepEqual(s.openerCalls(), []);
    } finally { await s.stop(); }
  });
}
