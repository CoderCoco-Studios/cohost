import { test } from "node:test";
import assert from "node:assert/strict";
import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { DOCS, repo } from "./daemon.js";
import { request } from "./http.js";
import { conformance } from "./suite.js";

const H = ["127.0.0.1"];
const asset = readdirSync(join(repo, "services/dashboard/dist-ui/assets")).find((f) => f.endsWith(".js"))!;
const assetBytes = readFileSync(join(repo, "services/dashboard/dist-ui/assets", asset));

conformance("the LAN listener's allow-list", {}, (server) => {
  // @spec DASH-HOST-002
  test("GET / without a sink parameter is redirected to /?sink=1 and never reaches the page; with any sink parameter it is served", async () => {
    const s = server();
    for (const path of ["/", "/?", "/?x=1", "/#settings"]) {
      const r = await request(s.lanPort, path, { hosts: H });
      assert.deepEqual([r.status, r.header("location"), r.one("cache-control")], [302, "/?sink=1", "no-store"], path);
    }
    for (const path of ["/?sink=1", "/?sink", "/?sink=", "/?x=1&sink=0"]) {
      const r = await request(s.lanPort, path, { hosts: H });
      assert.equal(r.status, 200, path);
      assert.equal(r.header("content-type"), "text/html; charset=utf-8", path);
      assert.deepEqual(r.body, (await request(s.port, "/")).body, `${path} is the page the full surface serves`);
    }
    assert.equal((await request(s.lanPort, "/", { hosts: H, method: "POST" })).status, 404, "POST / is 404");
    assert.equal((await request(s.lanPort, "/", { hosts: H, method: "HEAD" })).status, 404, "HEAD / is 404");
  });

  // @spec DASH-HOST-002
  test("the sink page's files, and any /health request, are served", async () => {
    const s = server();
    for (const method of ["GET", "HEAD"]) {
      for (const [what, path] of [["asset", `/assets/${asset}`], ["favicon", "/favicon.svg"]]) {
        const r = await request(s.lanPort, path!, { hosts: H, method });
        assert.equal(r.status, 200, `${method} ${what}`);
        if (method === "HEAD") assert.equal(r.body.length, 0, `HEAD ${what} has no body`);
        else assert.deepEqual(r.body, what === "asset" ? assetBytes : readFileSync(join(repo, "services/dashboard/dist-ui/favicon.svg")), `${what} bytes`);
      }
    }
    for (const method of ["GET", "POST", "DELETE"]) {
      const r = await request(s.lanPort, "/health", { hosts: H, method });
      assert.deepEqual([r.status, r.text], [200, "ok"], method);
    }
  });

  // @spec DASH-HOST-002, DASH-SRV-DOCS-012
  test("every other HTTP request is 404 `not found`, the docs site and the unlock routes included, whatever the method", async () => {
    const s = server();
    const refused: [string, string][] = [
      ["POST", "/assets/x.js"], ["PUT", "/favicon.svg"], ["DELETE", "/assets/x.js"], ["GET", "/assets"], ["GET", "/assets/"], ["GET", "/favicon.ico"],
      ["GET", "/index.html"], ["GET", "/healthz"], ["GET", "/stack"], ["POST", "/stack/launch"], ["GET", "/services"], ["GET", "/personality"],
      ["PUT", "/personality"], ["POST", "/control"], ["POST", "/inject/text"], ["PUT", "/secrets/discord.token"], ["GET", "/options/voices"], ["PUT", "/config/dashboard"],
      ["GET", "/unlock?n=made-up"], ["POST", "/unlock/link"], ["POST", "/unlock/forget"],
      ...["GET", "HEAD", "POST", "PUT", "DELETE", "OPTIONS"].flatMap((m): [string, string][] => ["/cohost", "/cohost/", "/cohost/guide/operate/health", "/cohost/%00"].map((p): [string, string] => [m, p])),
    ];
    for (const [method, path] of refused) {
      const r = await request(s.lanPort, path, { hosts: H, method });
      assert.equal(r.status, 404, `${method} ${path}`);
      if (method === "HEAD") assert.equal(r.body.length, 0, `${method} ${path}`);
      else assert.equal(r.text, "not found", `${method} ${path}`);
    }
    // The same requests on the full surface are answered by their routes.
    const unlock = await request(s.port, "/unlock?n=made-up");
    assert.equal(unlock.status, 400);
    assert.match(unlock.text, /mise run dashboard:unlock/);
    const docs = await request(s.port, "/cohost/");
    assert.deepEqual([docs.status, docs.text], [200, DOCS["index.html"]]);
  });

  // @spec DASH-HOST-001
  test("the two listeners are separate: the LAN port serves the page's files and the full port the rest", async () => {
    const s = server();
    assert.notEqual(s.port, s.lanPort);
    assert.deepEqual([(await request(s.port, "/cohost/")).status, (await request(s.port, "/cohost/")).text], [200, DOCS["index.html"]]);
    const lan = await request(s.lanPort, "/cohost/", { hosts: H });
    assert.deepEqual([lan.status, lan.text], [404, "not found"]);
  });
});
