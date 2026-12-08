import { test } from "node:test";
import assert from "node:assert/strict";
import { TOKEN } from "./daemon.js";
import { request, type Reply } from "./http.js";
import { conformance } from "./suite.js";

const bearer = { authorization: `Bearer ${TOKEN}` };
const COOKIE = /^cohost_session=[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+; HttpOnly; SameSite=Strict; Path=\/; Max-Age=7776000$/;
const cookieOf = (r: Reply): string => (r.header("set-cookie") ?? "").split(";")[0]!;
const nonceOf = (url: string): string => new URL(url).searchParams.get("n")!;

conformance("the gate and the unlock routes", {}, (server) => {
  /** A fresh link through the token, as `mise run dashboard:unlock` asks for one. */
  const mint = async (port: number): Promise<{ path: string; url: string }> => {
    const r = await request(port, "/unlock/link", { method: "POST", headers: bearer });
    assert.equal(r.status, 200, r.text);
    const url = (JSON.parse(r.text) as { url: string }).url;
    return { url, path: new URL(url).pathname + new URL(url).search };
  };
  /** The cookie an unlock leaves, as a `Cookie` header value. */
  const unlock = async (port: number): Promise<string> => {
    const r = await request(port, (await mint(port)).path);
    assert.equal(r.status, 303);
    return cookieOf(r);
  };

  // @spec DASH-SHELL-UNL-001, DASH-SHELL-UNL-003
  test("the start writes one `Unlock this browser: <url>` line to standard output alone, and the link unlocks once with an HttpOnly SameSite=Strict 90-day cookie", async () => {
    const s = server();
    const lines = s.stdout.filter((l) => l.startsWith("Unlock this browser: "));
    assert.equal(lines.length, 1);
    assert.match(lines[0]!, new RegExp(`^Unlock this browser: http://127\\.0\\.0\\.1:${s.port}/unlock\\?n=[A-Za-z0-9_-]{43}$`));
    const url = lines[0]!.slice("Unlock this browser: ".length);
    assert.equal(s.stdout.filter((l) => l.includes(nonceOf(url))).length, 1, "the nonce is in no other line of the output (the log)");
    const ok = await request(s.port, new URL(url).pathname + new URL(url).search);
    assert.equal(ok.status, 303);
    assert.equal(ok.header("location"), "/", "no nonce in the final address");
    assert.equal(ok.header("cache-control"), "no-store");
    assert.equal(ok.header("referrer-policy"), "no-referrer");
    assert.match(ok.header("set-cookie") ?? "", COOKIE);
    assert.doesNotMatch(ok.header("set-cookie") ?? "", /Secure/);
    const again = await request(s.port, new URL(url).pathname + new URL(url).search);
    assert.equal(again.status, 400, "a used link");
  });

  // @spec DASH-SHELL-UNL-003, DASH-SHELL-UNL-004
  test("a used, made-up, missing or markup nonce is the same static HTML page with no cookie", async () => {
    const s = server();
    const { path } = await mint(s.port);
    assert.equal((await request(s.port, path)).status, 303);
    const pages = new Set<string>();
    for (const bad of [path, "/unlock?n=made-up", "/unlock", "/unlock?n=%3Cscript%3E", "/unlock?n="]) {
      const r = await request(s.port, bad);
      assert.equal(r.status, 400, bad);
      assert.equal(r.header("set-cookie"), undefined);
      assert.equal(r.header("content-type"), "text/html; charset=utf-8");
      assert.equal(r.header("cache-control"), "no-store");
      assert.equal(r.header("referrer-policy"), "no-referrer");
      pages.add(r.text);
    }
    assert.equal(pages.size, 1, "the same bytes for every request, nothing from the request");
    const [page] = [...pages];
    assert.match(page!, /mise run dashboard:unlock/);
    assert.match(page!, /restart the dashboard/);
    assert.match(page!, /<a href="\/">/);
    assert.match(page!, /not valid/);
    assert.doesNotMatch(page!, /script/);
  });

  // @spec DASH-SHELL-UNL-004
  test("the link opened again in the browser it unlocked goes on to / with no new cookie; a forged cookie does not count", async () => {
    const s = server();
    const { path } = await mint(s.port);
    const first = await request(s.port, path);
    const cookie = cookieOf(first);
    for (const again of [path, "/unlock?n=made-up", "/unlock"]) {
      const r = await request(s.port, again, { headers: { cookie } });
      assert.equal(r.status, 303, again);
      assert.equal(r.header("location"), "/");
      assert.equal(r.header("cache-control"), "no-store");
      assert.equal(r.header("referrer-policy"), "no-referrer");
      assert.equal(r.header("set-cookie"), undefined, "the browser keeps the session it holds");
    }
    assert.equal((await request(s.port, path, { headers: { cookie: "cohost_session=forged.value" } })).status, 400);
  });

  // @spec DASH-SHELL-UNL-006, DASH-SRV-CTRL-011
  test("POST /unlock/link answers a link through the one gate: the bearer token, or an unlocked browser's cookie on a same-origin request; otherwise 401 with a Bearer challenge", async () => {
    const s = server();
    const r = await request(s.port, "/unlock/link", { method: "POST", headers: bearer });
    assert.equal(r.status, 200);
    assert.equal(r.header("cache-control"), "no-store");
    assert.equal(r.header("content-type"), "application/json");
    const body = JSON.parse(r.text) as { ok: boolean; url: string };
    assert.equal(body.ok, true);
    assert.match(body.url, new RegExp(`^http://127\\.0\\.0\\.1:${s.port}/unlock\\?n=[A-Za-z0-9_-]{43}$`));
    assert.equal((await request(s.port, new URL(body.url).pathname + new URL(body.url).search)).status, 303, "the link unlocks");

    const cookie = await unlock(s.port);
    const same = { origin: `http://127.0.0.1:${s.port}` };
    const minted = await request(s.port, "/unlock/link", { method: "POST", headers: { cookie, ...same } });
    assert.equal(minted.status, 200, "an unlocked browser may mint a link for another browser");
    assert.equal((await request(s.port, "/unlock/link", { method: "POST", headers: { cookie } })).status, 401, "a cookie without an Origin does not count on a POST");
    const wrong: Record<string, string>[] = [{}, { authorization: "Bearer nope" }, { authorization: "Basic abc" }, { authorization: "Bearer" }, { cookie, ...same, authorization: "Bearer nope" }, { cookie: "cohost_session=forged.value", ...same }];
    for (const headers of wrong) {
      const refused = await request(s.port, "/unlock/link", { method: "POST", headers });
      assert.equal(refused.status, 401, JSON.stringify(headers));
      assert.equal(refused.header("www-authenticate"), "Bearer");
      assert.equal((JSON.parse(refused.text) as { ok: boolean }).ok, false);
    }
    assert.ok(!s.stdout.some((l) => l.includes(nonceOf(body.url))), "the link is in no line of the output");
  });

  // @spec DASH-SHELL-UNL-006, DASH-SHELL-UNL-001
  test("the link's url names the bound address and port, whatever Host the request names", async () => {
    const s = server();
    const r = await request(s.port, "/unlock/link", { method: "POST", headers: bearer, hosts: [`localhost:${s.port}`] });
    assert.match((JSON.parse(r.text) as { url: string }).url, new RegExp(`^http://127\\.0\\.0\\.1:${s.port}/unlock\\?n=`));
  });

  // @spec DASH-SHELL-UNL-008
  test("POST /unlock/forget expires the cookie with no token, behind the Origin guard", async () => {
    const s = server();
    const r = await request(s.port, "/unlock/forget", { method: "POST", headers: { origin: `http://127.0.0.1:${s.port}` } });
    assert.equal(r.status, 204);
    assert.equal(r.header("cache-control"), "no-store");
    assert.equal(r.header("set-cookie"), "cohost_session=; HttpOnly; SameSite=Strict; Path=/; Max-Age=0");
    assert.equal((await request(s.port, "/unlock/forget", { method: "POST", headers: { origin: "http://evil.example" } })).status, 403, "another site cannot send it");
    assert.equal((await request(s.port, "/unlock/forget", { method: "POST" })).status, 204, "a client without an Origin may drop its own cookie");
  });

  // @spec DASH-SRV-CTRL-011, STORE-TOK-003, DSRV-LAY-005
  test("ten wrong bearers sent at once: some are answered 401, the rest 429 with retry-after: 1, and a cookie request is answered before the checks end", async () => {
    const s = server();
    const cookie = await unlock(s.port);
    const t0 = performance.now();
    const flood = Array.from({ length: 10 }, async () => { const r = await request(s.port, "/unlock/link", { method: "POST", headers: { authorization: "Bearer wrong-token-0123456789abcdef-0123456789" } }); return { r, at: performance.now() - t0 }; });
    // A request that carries a cookie and no bearer needs no check: it is answered while the others wait or compute.
    const probe = request(s.port, "/unlock?n=made-up", { headers: { cookie } }).then((r) => ({ r, at: performance.now() - t0 }));
    const [answered, cookied] = [await Promise.all(flood), await probe];
    assert.equal(cookied.r.status, 303);
    const statuses = answered.map((a) => a.r.status).toSorted();
    assert.ok(statuses.every((c) => c === 401 || c === 429), statuses.join());
    assert.ok(statuses.includes(401), "at least one check ran");
    assert.ok(statuses.includes(429), `at least one was answered 429: ${statuses.join()}`);
    for (const { r } of answered) {
      if (r.status === 429) assert.equal(r.header("retry-after"), "1");
      else assert.equal(r.header("www-authenticate"), "Bearer");
    }
    assert.ok(cookied.at < Math.max(...answered.map((a) => a.at)), "answered before the last check ended");
  });

  // @spec DASH-SRV-CTRL-011, DASH-SHELL-UNL-005
  test("a good bearer passes again after the flood", async () => {
    const s = server();
    const r = await request(s.port, "/unlock/link", { method: "POST", headers: bearer });
    assert.equal(r.status, 200);
  });
});
