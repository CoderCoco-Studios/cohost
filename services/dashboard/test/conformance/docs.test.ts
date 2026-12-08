import { test } from "node:test";
import assert from "node:assert/strict";
import { mkdirSync, rmSync, statSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { DOCS } from "./daemon.js";
import { request, type Reply } from "./http.js";
import { conformance } from "./suite.js";

const dist = (root: string): string => join(root, "docs/.vitepress/dist");
const IGNORED = ["date", "connection", "keep-alive"];
/** The headers of a reply that a case compares: framing the HTTP parsers differ on (DSRV-HTTP-006) is left out. */
const comparable = (r: Reply): Record<string, string[]> => Object.fromEntries([...r.headers].filter(([k]) => ![...IGNORED, "content-length", "transfer-encoding"].includes(k)));

conformance("the docs site", {}, (server) => {
  const get = (path: string, headers: Record<string, string> = {}, method = "GET") => request(server().port, path, { method, headers });

  // @spec DASH-SRV-DOCS-002
  test("a path with an empty remainder or a trailing slash serves only <remainder>index.html", async () => {
    assert.equal((await get("/cohost/")).text, DOCS["index.html"]);
    assert.equal((await get("/cohost/guide/operate/")).text, DOCS["guide/operate/index.html"]);
    assert.equal((await get("/cohost/advanced/only-dir/")).status, 404);
    assert.equal((await get("/cohost/assets/")).status, 404);
    assert.equal((await get("/cohost/page.html/")).status, 404, "never page.html itself");
  });

  // @spec DASH-SRV-DOCS-002
  test("a remainder is served as the file it names, else with .html appended (clean URLs)", async () => {
    assert.equal((await get("/cohost/favicon.svg")).text, DOCS["favicon.svg"]);
    assert.equal((await get("/cohost/page.html")).text, DOCS["page.html"]);
    assert.equal((await get("/cohost/guide/operate/health")).text, DOCS["guide/operate/health.html"]);
    assert.equal((await get("/cohost/weird%20name")).text, DOCS["weird name.html"]);
    assert.equal((await get("/cohost/guide/operate/health?x=1")).status, 200);
  });

  // @spec DASH-SRV-DOCS-003
  test("a directory with an index.html asked for without the slash is a 301 to the slash form, query kept; a directory without one is a 404", async () => {
    const a = await get("/cohost");
    assert.deepEqual([a.status, a.header("location")], [301, "/cohost/"]);
    const b = await get("/cohost/guide/operate?tab=2&x=%20y");
    assert.deepEqual([b.status, b.header("location"), b.text], [301, "/cohost/guide/operate/?tab=2&x=%20y", ""]);
    assert.equal((await get("/cohost?a=1")).header("location"), "/cohost/?a=1");
    assert.equal((await get("/cohost/advanced/only-dir")).status, 404);
  });

  // @spec DASH-SRV-DOCS-004
  test("an unknown path is a 404 with the built 404.html and its headers", async () => {
    const r = await get("/cohost/no/such/page");
    assert.equal(r.status, 404);
    assert.equal(r.text, DOCS["404.html"]);
    assert.equal(r.header("content-type"), "text/html; charset=utf-8");
    assert.equal(r.header("content-length"), String(Buffer.byteLength(DOCS["404.html"]!)));
    assert.equal(r.header("x-content-type-options"), "nosniff");
    assert.equal(r.header("cache-control"), "no-cache");
  });

  // @spec DASH-SRV-DOCS-005
  test("content-type comes from the extension; content-length and nosniff are set", async () => {
    const want: Record<string, string> = {
      "page.html": "text/html; charset=utf-8", "assets/app.abc123.js": "text/javascript; charset=utf-8", "favicon.svg": "image/svg+xml", "advanced/only-dir/readme.txt": "text/plain; charset=utf-8",
    };
    for (const [f, type] of Object.entries(want)) {
      const r = await get(`/cohost/${f}`);
      assert.equal(r.status, 200, f);
      assert.equal(r.header("content-type"), type, f);
      assert.equal(r.header("x-content-type-options"), "nosniff", f);
      assert.equal(r.header("content-length"), String(r.body.length), f);
    }
  });

  // @spec DASH-SRV-DOCS-006
  test("etag is W/\"<size hex>-<mtime ms hex>\"; assets get an immutable year, everything else no-cache", async () => {
    const st = statSync(join(dist(server().root), "page.html"));
    const r = await get("/cohost/page.html");
    assert.equal(r.header("etag"), `W/"${st.size.toString(16)}-${Math.floor(st.mtimeMs).toString(16)}"`);
    assert.equal(r.header("cache-control"), "no-cache");
    assert.equal((await get("/cohost/assets/app.abc123.js")).header("cache-control"), "public, max-age=31536000, immutable");
    assert.equal((await get("/cohost/")).header("cache-control"), "no-cache");
  });

  // @spec DASH-SRV-DOCS-006
  test("If-None-Match listing the etag (with or without W/) or * is a 304 with only an etag and cache-control", async () => {
    const etag = (await get("/cohost/assets/app.abc123.js")).header("etag")!;
    const unweak = etag.replace(/^W\//, "");
    for (const inm of [etag, unweak, `"zzz", ${etag}`, `W/"other",${unweak}`, "*"]) {
      const r = await get("/cohost/assets/app.abc123.js", { "if-none-match": inm });
      assert.equal(r.status, 304, inm);
      assert.deepEqual(Object.keys(comparable(r)).toSorted(), ["cache-control", "etag"], inm);
      assert.equal(r.body.length, 0);
    }
    assert.equal((await get("/cohost/assets/app.abc123.js", { "if-none-match": 'W/"nope"' })).status, 200);
  });

  // @spec DASH-SRV-DOCS-007
  test("a malformed escape, invalid UTF-8 or a NUL in the remainder is a 400", async () => {
    for (const p of ["/cohost/%00", "/cohost/a%00b", "/cohost/%E0%A4%A", "/cohost/%ff", "/cohost/%", "/cohost/page.html%00.png"]) assert.equal((await get(p)).status, 400, p);
  });

  // @spec DASH-SRV-DOCS-008
  test("a remainder that decodes to a path outside the docs directory, and a symlink out of it, are the 404 answer", async () => {
    for (const p of ["/cohost/..%2f..%2fpackage.json", "/cohost/..%2fsecret.txt", "/cohost/%2e%2e%2fsecret.txt", "/cohost/guide%2f..%2f..%2fsecret.txt", "/cohost/%2fetc%2fpasswd", "/cohost/link-out.txt"]) {
      const r = await get(p);
      assert.equal(r.status, 404, p);
      assert.equal(r.text, DOCS["404.html"], p);
    }
  });

  // @spec DASH-SRV-DOCS-010
  test("HEAD answers the status and headers GET would, with no body", async () => {
    for (const [p, h] of [["/cohost/", {}], ["/cohost/guide/operate/health", {}], ["/cohost/nope", {}], ["/cohost/guide/operate", {}], ["/cohost/%00", {}], ["/cohost/assets/app.abc123.js", {}], ["/cohost/page.html", { "if-none-match": "*" }]] as const) {
      const g = await get(p, { ...h });
      const hd = await get(p, { ...h }, "HEAD");
      assert.equal(hd.status, g.status, p);
      assert.deepEqual(comparable(hd), comparable(g), p);
      assert.equal(hd.body.length, 0, p);
    }
  });

  // @spec DASH-SRV-DOCS-011
  test("a method other than GET or HEAD on a docs path is the unknown-route 404, with or without a token, and a foreign Origin is a 403 first", async () => {
    for (const m of ["POST", "PUT", "DELETE", "PATCH", "OPTIONS"]) {
      for (const p of ["/cohost/", "/cohost", "/cohost/page.html", "/cohost/%00", "/cohost/..%2fsecret.txt"]) {
        for (const h of [{}, { authorization: "Bearer tok" }] as Record<string, string>[]) {
          const r = await get(p, h, m);
          assert.deepEqual([r.status, r.text], [404, "not found"], `${m} ${p}`);
        }
      }
    }
    assert.equal((await get("/cohost/", { origin: "http://evil.example" }, "POST")).status, 403);
  });

  // @spec DASH-SRV-DOCS-001
  test("only /cohost and /cohost/... are docs paths", async () => {
    assert.deepEqual([(await get("/cohostx")).status, (await get("/cohostx")).text], [404, "not found"]);
    assert.equal((await get("/cohost.html")).text, "not found");
  });
});

conformance("the docs site, not built", { docs: false }, (server) => {
  // @spec DASH-SRV-DOCS-009
  test("while index.html is not a regular file every docs request is a 503 page naming mise run docs:build, loading nothing", async () => {
    const s = server();
    for (const [p, m] of [["/cohost/", "GET"], ["/cohost", "GET"], ["/cohost/anything", "GET"], ["/cohost/%00", "GET"], ["/cohost/..%2fx", "GET"], ["/cohost/", "HEAD"]] as const) {
      const r = await request(s.port, p, { method: m });
      assert.equal(r.status, 503, p);
      assert.equal(r.header("content-type"), "text/html; charset=utf-8");
      assert.equal(r.header("cache-control"), "no-store");
      if (m === "GET") {
        assert.match(r.text, /<title>Docs not built<\/title>/);
        assert.match(r.text, /not been built/);
        assert.match(r.text, /mise run docs:build/);
        assert.match(r.text, /mise run dashboard<\/code> builds them when it starts/);
        assert.doesNotMatch(r.text, /<script|<link|<img|src=|href=|@import|url\(/i);
      } else assert.equal(r.body.length, 0);
    }
  });

  // @spec DASH-SRV-DOCS-009
  test("a build that finishes while the dashboard runs is served without a restart, and a directory named index.html is not a built site", async () => {
    const s = server();
    const d = dist(s.root);
    mkdirSync(join(d, "index.html"), { recursive: true });
    assert.equal((await request(s.port, "/cohost/")).status, 503);
    rmSync(join(d, "index.html"), { recursive: true });
    writeFileSync(join(d, "index.html"), "<h1>late</h1>");
    const r = await request(s.port, "/cohost/");
    assert.deepEqual([r.status, r.text], [200, "<h1>late</h1>"]);
  });
});
