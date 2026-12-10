import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync, readdirSync, statSync } from "node:fs";
import { join } from "node:path";
import { COHOST_NAME, repo } from "./daemon.js";
import { request } from "./http.js";
import { conformance } from "./suite.js";

const ui = join(repo, "services/dashboard/dist-ui");
const js = readdirSync(join(ui, "assets")).find((f) => /^index-.*\.js$/.test(f))!;
const css = readdirSync(join(ui, "assets")).find((f) => /^index-.*\.css$/.test(f))!;
const escaped = (s: string): string => s.replaceAll("&", "&amp;").replaceAll("<", "&lt;").replaceAll(">", "&gt;").replaceAll('"', "&quot;").replaceAll("'", "&#39;");

// Not run here: the 503 page of a UI that is not built (DASH-SRV-BUILD-005). The server finds its UI under the working directory's workspace root, which a
// harness cannot empty of its bundle, so only the crate's own tests (crates/cohost-dashboard/tests/files.rs) show it.
conformance("the UI bundle", {}, (server) => {
  // @spec DASH-SRV-HTTP-001
  test("GET / serves the built index with every co-host name occurrence HTML-escaped, uncached", async () => {
    const s = server();
    const r = await request(s.port, "/");
    assert.equal(r.status, 200);
    assert.equal(r.header("content-type"), "text/html; charset=utf-8");
    assert.equal(r.one("cache-control"), "no-cache");
    assert.ok(!r.text.includes("__COHOST_NAME__"));
    assert.ok(r.text.includes(`<title>${escaped(COHOST_NAME)} dashboard</title>`), r.text.slice(0, 600));
    assert.ok(r.text.includes(`<meta name="cohost-name" content="${escaped(COHOST_NAME)}" />`));
    const built = readFileSync(join(ui, "index.html"), "utf8");
    assert.equal(r.text, built.replaceAll("__COHOST_NAME__", () => escaped(COHOST_NAME)), "the built page with only the name replaced");
  });

  // @spec DASH-SRV-BUILD-003
  test("GET and HEAD for an asset answer the file with its type, length, nosniff, an etag and the immutable cache; the favicon is no-cache", async () => {
    const s = server();
    const bytes = readFileSync(join(ui, "assets", js));
    for (const method of ["GET", "HEAD"]) {
      const r = await request(s.port, `/assets/${js}`, { method });
      assert.equal(r.status, 200, method);
      assert.equal(r.header("content-type"), "text/javascript; charset=utf-8");
      assert.equal(r.header("content-length"), String(bytes.length));
      assert.equal(r.header("x-content-type-options"), "nosniff");
      assert.equal(r.one("cache-control"), "public, max-age=31536000, immutable");
      assert.match(r.header("etag") ?? "", /^W\/"[0-9a-f]+-[0-9a-f]+"$/);
      assert.ok(method === "GET" ? r.body.equals(bytes) : r.body.length === 0, method);
    }
    assert.equal((await request(s.port, `/assets/${css}`)).header("content-type"), "text/css; charset=utf-8");
    const fav = await request(s.port, "/favicon.svg");
    assert.equal(fav.header("content-type"), "image/svg+xml");
    assert.equal(fav.one("cache-control"), "no-cache");
    assert.equal(fav.header("content-length"), String(statSync(join(ui, "favicon.svg")).size));
  });

  // @spec DASH-SRV-BUILD-003
  test("a matching If-None-Match answers 304 with only an etag and cache-control", async () => {
    const s = server();
    const etag = (await request(s.port, `/assets/${js}`)).header("etag")!;
    // `content-length` on a 304 is framing the HTTP parsers differ on (DSRV-HTTP-006), so it is not held to either value.
    const only = (h: Map<string, string[]>): string[] => [...h.keys()].filter((k) => !["date", "connection", "keep-alive", "content-length"].includes(k)).toSorted();
    for (const inm of [etag, "*", `"zzz", ${etag}`]) {
      const r = await request(s.port, `/assets/${js}`, { headers: { "if-none-match": inm } });
      assert.equal(r.status, 304, inm);
      assert.deepEqual(only(r.headers), ["cache-control", "etag"], inm);
      assert.equal(r.header("etag"), etag);
      assert.equal(r.one("cache-control"), "public, max-age=31536000, immutable");
      assert.equal(r.body.length, 0);
    }
    assert.equal((await request(s.port, `/assets/${js}`, { headers: { "if-none-match": 'W/"nope"' } })).status, 200);
  });

  // @spec DASH-SRV-BUILD-004
  test("a missing file, a directory and a path that climbs out of dist-ui are a plain-text 404 that reads nothing outside", async () => {
    const s = server();
    for (const p of ["/assets/nope.js", "/assets/", "/assets", "/favicon.svg/x", "/assets/%2e%2e/%2e%2e/package.json", "/assets/..%2f..%2fpackage.json", "/assets/..%2f..%2f..%2fpackage.json"]) {
      const r = await request(s.port, p);
      assert.deepEqual([r.status, r.text], [404, "not found"], p);
      // A path under /assets/ that names no file is the UI handler's own 404; the others fall to the router's, which sets no type (a
      // `%2e%2e` segment is a dot segment of the URL standard, so those paths leave /assets/ before the UI handler sees them).
      if (p === "/assets/nope.js" || p === "/assets/") assert.equal(r.header("content-type"), "text/plain; charset=utf-8", p);
    }
  });

  // @spec DASH-SRV-BUILD-004
  test("a malformed escape or a NUL in an asset path is a 400", async () => {
    const s = server();
    assert.equal((await request(s.port, "/assets/%E0%A4%A")).status, 400);
    assert.equal((await request(s.port, "/assets/a%00b.js")).status, 400);
  });

  // @spec DASH-SRV-BUILD-003
  test("only GET and HEAD are served here; any other method falls through to the router's 404", async () => {
    const s = server();
    for (const method of ["POST", "PUT", "DELETE"]) {
      for (const p of [`/assets/${js}`, "/favicon.svg", "/"]) {
        const r = await request(s.port, p, { method });
        assert.deepEqual([r.status, r.text], [404, "not found"], `${method} ${p}`);
      }
    }
  });
});
