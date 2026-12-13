import { test } from "node:test";
import assert from "node:assert/strict";
import { existsSync, readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { TOKEN } from "./daemon.js";
import { request, type Reply } from "./http.js";
import { conformance } from "./suite.js";

const bearer = { authorization: `Bearer ${TOKEN}` };
const COOKIE = /^cohost_session=[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+; HttpOnly; SameSite=Strict; Path=\/; Max-Age=7776000$/;
const OWNER = /^cohost_owner=[A-Za-z0-9_-]{22}\.[A-Za-z0-9_-]{43}; HttpOnly; SameSite=Strict; Path=\/$/;
/** The `name=value` of the cookie `name` a reply sets, as a `Cookie` header value. */
const cookieNamed = (r: Reply, name: string): string => (r.all("set-cookie").find((c) => c.startsWith(`${name}=`)) ?? "").split(";")[0]!;
const cookieOf = (r: Reply): string => cookieNamed(r, "cohost_session");
const nonceOf = (url: string): string => new URL(url).searchParams.get("n")!;

conformance("the gate and the unlock routes", {}, (server) => {
  /** A fresh ordinary link through the token, as an unlocked page asks for one. */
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

  // @spec DASH-SHELL-UNL-001, DASH-SHELL-UNL-003, DASH-SHELL-OWN-003, DESK-HEAD-008
  test("the start writes one `Unlock this browser: <url>` line to standard output alone, and the link, an app link, unlocks once from this machine with the owner cookie and an HttpOnly SameSite=Strict 90-day session cookie", async () => {
    const s = server();
    const lines = s.stdout.filter((l) => l.startsWith("Unlock this browser: "));
    assert.equal(lines.length, 1);
    assert.match(lines[0]!, new RegExp(`^Unlock this browser: http://127\\.0\\.0\\.1:${s.port}/unlock\\?n=[A-Za-z0-9_-]{43}$`));
    const url = lines[0]!.slice("Unlock this browser: ".length);
    assert.equal(s.stdout.filter((l) => l.includes(nonceOf(url))).length, 1, "the nonce is in no other line of the output (the log)");
    const ok = await request(s.port, new URL(url).pathname + new URL(url).search);
    assert.equal(ok.status, 303);
    assert.equal(ok.header("location"), "/", "no nonce in the final address");
    assert.equal(ok.one("cache-control"), "no-store");
    assert.equal(ok.header("referrer-policy"), "no-referrer");
    const [owner, session, ...more] = ok.all("set-cookie");
    assert.match(owner ?? "", OWNER, "the owner cookie: no Max-Age, so it ends with the browser session");
    assert.match(session ?? "", COOKIE);
    assert.deepEqual(more, []);
    assert.doesNotMatch(ok.all("set-cookie").join(), /Secure/);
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
      assert.equal(r.one("set-cookie"), undefined);
      assert.equal(r.header("content-type"), "text/html; charset=utf-8");
      assert.equal(r.one("cache-control"), "no-store");
      assert.equal(r.header("referrer-policy"), "no-referrer");
      pages.add(r.text);
    }
    assert.equal(pages.size, 1, "the same bytes for every request, nothing from the request");
    const [page] = [...pages];
    assert.match(page!, /in the cohost app's window, or in a browser that is already unlocked, open Access and choose "Unlock another browser"/);
    assert.match(page!, /start it again \(<code>mise run app<\/code>\): it prints a new link in its terminal/);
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
      assert.equal(r.one("cache-control"), "no-store");
      assert.equal(r.header("referrer-policy"), "no-referrer");
      assert.equal(r.one("set-cookie"), undefined, "the browser keeps the session it holds");
    }
    assert.equal((await request(s.port, path, { headers: { cookie: "cohost_session=forged.value" } })).status, 400);
  });

  // @spec DASH-SHELL-UNL-006, DASH-SRV-CTRL-011
  test("POST /unlock/link answers a link through the one gate: the bearer token, or an unlocked browser's cookie on a same-origin request; otherwise 401 with a Bearer challenge", async () => {
    const s = server();
    const r = await request(s.port, "/unlock/link", { method: "POST", headers: bearer });
    assert.equal(r.status, 200);
    assert.equal(r.one("cache-control"), "no-store");
    assert.equal(r.header("content-type"), "application/json");
    const before = Date.now();
    const body = JSON.parse(r.text) as { ok: boolean; url: string; expiresAt: number };
    assert.deepEqual(Object.keys(body), ["ok", "url", "expiresAt"]);
    assert.equal(body.ok, true);
    assert.ok(Number.isInteger(body.expiresAt) && Math.abs(body.expiresAt - (before + 600_000)) < 30_000, `expiresAt is ten minutes on, in milliseconds: ${body.expiresAt}`);
    assert.match(body.url, new RegExp(`^http://127\\.0\\.0\\.1:${s.port}/unlock\\?n=[A-Za-z0-9_-]{43}$`));
    const opened = await request(s.port, new URL(body.url).pathname + new URL(body.url).search);
    assert.equal(opened.status, 303, "the link unlocks");
    assert.match(opened.one("set-cookie") ?? "", COOKIE, "an ordinary link: the session cookie alone, no owner cookie, from this machine too");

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
      assert.equal(refused.header("content-type"), "application/json");
      assert.deepEqual(JSON.parse(refused.text), { ok: false, detail: "unauthorized" });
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
    assert.equal(r.one("cache-control"), "no-store");
    assert.deepEqual(r.all("set-cookie"), ["cohost_session=; HttpOnly; SameSite=Strict; Path=/; Max-Age=0", "cohost_owner=; HttpOnly; SameSite=Strict; Path=/; Max-Age=0"]);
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
      assert.equal(r.header("content-type"), "application/json");
      if (r.status === 429) {
        assert.equal(r.header("retry-after"), "1");
        assert.deepEqual(JSON.parse(r.text), { ok: false, detail: "too many token checks are waiting; try again in a second" });
      } else {
        assert.equal(r.header("www-authenticate"), "Bearer");
        assert.deepEqual(JSON.parse(r.text), { ok: false, detail: "unauthorized" });
      }
    }
    assert.ok(cookied.at < Math.max(...answered.map((a) => a.at)), "answered before the last check ended");
  });

  // @spec DASH-SRV-CTRL-011
  test("a good bearer passes again after the flood", async () => {
    const s = server();
    const r = await request(s.port, "/unlock/link", { method: "POST", headers: bearer });
    assert.equal(r.status, 200);
  });
});

// A server of its own: the app link its start printed is unused.
conformance("the owner session", {}, (server) => {
  // @spec DASH-SHELL-OWN-003, DASH-SHELL-OWN-004, DASH-SHELL-OWN-006, DASH-SRV-CTRL-011
  test("the owner cookie the printed app link leaves passes the gate from this machine with no token and no session, and GET /services/control names it; a forged one, one beside an Authorization header, or one with no Origin on a POST does not", async () => {
    const s = server();
    const line = s.stdout.find((l) => l.startsWith("Unlock this browser: "))!;
    const url = new URL(line.slice("Unlock this browser: ".length));
    const cookie = cookieNamed(await request(s.port, url.pathname + url.search), "cohost_owner");
    assert.match(cookie, /^cohost_owner=./);
    const same = { origin: `http://127.0.0.1:${s.port}` };
    const control = async (headers: Record<string, string>): Promise<string> => (await request(s.port, "/services/control", { headers })).text;
    assert.equal(await control({ cookie }), '{"runtime":"compose","advanced":false,"unlocked":false,"owner":true}');
    assert.equal(await control({ cookie: "cohost_owner=forged.value" }), '{"runtime":"compose","advanced":false,"unlocked":false,"owner":false}');
    assert.equal(await control({ cookie, ...bearer }), '{"runtime":"compose","advanced":false,"unlocked":false,"owner":false}', "a request with Authorization is judged by that header alone");
    assert.equal(await control({ cookie, origin: "http://evil.example" }), '{"runtime":"compose","advanced":false,"unlocked":false,"owner":false}');
    const made = await request(s.port, "/unlock/link", { method: "POST", headers: { cookie, ...same } });
    assert.equal(made.status, 200, made.text);
    const link = new URL((JSON.parse(made.text) as { url: string }).url);
    const opened = await request(s.port, link.pathname + link.search);
    assert.match(opened.one("set-cookie") ?? "", COOKIE, "the link the owner's page makes is an ordinary one");
    for (const headers of [{ cookie }, { cookie: "cohost_owner=forged.value", ...same }, { cookie, ...same, authorization: "Bearer nope" }] as Record<string, string>[]) {
      const refused = await request(s.port, "/unlock/link", { method: "POST", headers });
      assert.equal(refused.status, 401, JSON.stringify(headers));
      assert.equal(refused.header("www-authenticate"), "Bearer");
    }
    assert.ok(!s.stdout.some((l) => l.includes(cookie.split("=")[1]!)), "the owner session is in no line of the output");
  });
});

conformance("the unlock nonce cap", {}, (server) => {
  // @spec DASH-SHELL-UNL-002
  test("of the unused nonces the server keeps 16: the 17th link made drops the first, and the last works", async () => {
    const s = server();
    const links: string[] = [];
    for (let i = 0; i < 17; i++) {
      const r = await request(s.port, "/unlock/link", { method: "POST", headers: bearer });
      assert.equal(r.status, 200, r.text);
      const u = new URL((JSON.parse(r.text) as { url: string }).url);
      links.push(u.pathname + u.search);
    }
    assert.equal((await request(s.port, links[0]!)).status, 400, "the first link, dropped as the oldest");
    assert.equal((await request(s.port, links[1]!)).status, 303, "the second, the oldest of the 16 kept");
    assert.equal((await request(s.port, links[16]!)).status, 303, "the last");
  });
});

conformance("the control token's one place", {}, (server) => {
  const filesUnder = (dir: string): string[] => {
    if (!existsSync(dir)) return [];
    return readdirSync(dir, { withFileTypes: true }).flatMap((e) => (e.isDirectory() ? filesUnder(join(dir, e.name)) : [join(dir, e.name)]));
  };

  // @spec DASH-HOST-006
  test("the token is accepted only from the Authorization header, never from a query parameter or a body, and it is written to no output and no log file", async () => {
    const s = server();
    const attempts: Parameters<typeof request>[2][] = [
      { method: "POST" },
      { method: "POST", body: JSON.stringify({ token: TOKEN }), headers: { "content-type": "application/json" } },
      { method: "POST", body: `token=${TOKEN}`, headers: { "content-type": "application/x-www-form-urlencoded" } },
      { method: "POST", headers: { cookie: `token=${TOKEN}` } },
    ];
    for (const [i, o] of attempts.entries()) {
      for (const path of ["/unlock/link", `/unlock/link?token=${TOKEN}`, `/unlock/link?CONTROL_TOKEN=${TOKEN}&access_token=${TOKEN}`]) {
        const r = await request(s.port, path, o);
        assert.equal(r.status, 401, `attempt ${i} ${path}`);
        assert.equal(r.header("www-authenticate"), "Bearer");
      }
    }
    assert.equal((await request(s.port, "/unlock/link", { method: "POST", headers: bearer })).status, 200, "the header works");
    const seen = [...s.stdout, ...s.stderr, ...filesUnder(join(s.dataDir, "logs")).map((f) => readFileSync(f, "utf8"))].join("\n");
    assert.ok(!seen.includes(TOKEN), "the token is in no line of standard output, standard error or a log file");
  });
});
