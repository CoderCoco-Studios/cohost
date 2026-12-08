import { test } from "node:test";
import assert from "node:assert/strict";
import { LOOPBACK_BROWSER, LOOPBACK_OTHER_ALLOWED, LOOPBACK_OTHER_SPELLINGS, LOOPBACK_REFUSED } from "../host-spellings.js";
import { request } from "./http.js";
import { conformance } from "./suite.js";

/** The `Host` values of the LAN rule (DASH-HOST-009) and whether each is served; `streampc` is in `dashboard.allowed_hosts`. */
const LAN_HOSTS: [string, boolean][] = [
  ["192.168.1.5:3001", true], ["10.0.0.2", true], ["[fe80::1]:3001", true], ["[::1]:3001", true], ["127.0.0.1:3001", true],
  ["localhost:3001", true], ["LOCALHOST:3001", true], ["localhost.:3001", true],
  ["streampc:3001", true], ["streampc", true], ["STREAMPC:3001", true], ["streampc.:3001", true], ["StreamPC.:9999", true],
  ["otherpc:3001", false], ["evil.example:3001", false],
  ["1.2.3.4.evil.example:3001", false], ["192.168.1.5.evil.example", false], ["streampc.evil.example:3001", false], ["evilstreampc:3001", false],
  ["999.1.1.1", false], ["256.0.0.1:3001", false], ["010.1.1.1", false], ["0x7f.1", false], ["2130706433", false], ["1.2.3", false], ["1.2.3.4.", false],
  ["[not-an-ip]", false], ["evil.example@192.168.1.5", false], ["192.168.1.5:3001:1", false], ["a b", false], ["", false],
];

const forbidden = (r: { status: number; text: string }): [number, string] => [r.status, r.text];

// The loopback-bound full surface: the default start.
conformance("the loopback full surface's Host rule", {}, (server) => {
  // @spec DASH-HOST-004
  test("every spelling a browser sends for a supported way of opening the dashboard is served", async () => {
    const s = server();
    for (const host of [...LOOPBACK_BROWSER, ...LOOPBACK_OTHER_ALLOWED]) {
      const r = await request(s.port, "/health", { hosts: [host] });
      assert.deepEqual(forbidden(r), [200, "ok"], host);
    }
    // The HTTP parser removes the white space around a header value before the rule sees it.
    assert.equal((await request(s.port, "/health", { hosts: ["  localhost:3000  "] })).status, 200);
  });

  // @spec DASH-HOST-004
  test("every other spelling of a loopback address, an empty Host and no Host are answered 403 forbidden like a foreign name", async () => {
    const s = server();
    for (const host of [...LOOPBACK_OTHER_SPELLINGS, ...LOOPBACK_REFUSED, "rebind.evil.example:3000", ""]) {
      for (const path of ["/health", "/unlock"]) {
        const r = await request(s.port, path, { hosts: [host] });
        assert.deepEqual(forbidden(r), [403, "forbidden"], `GET ${path} Host ${JSON.stringify(host)}`);
      }
    }
    assert.deepEqual(forbidden(await request(s.port, "/health", { hosts: [] })), [403, "forbidden"], "HTTP/1.0 with no Host");
  });

  // @spec DASH-HOST-004
  test("of several Host headers the first is judged", async () => {
    const s = server();
    assert.equal((await request(s.port, "/health", { hosts: ["evil.example", "localhost:3000"] })).status, 403);
    assert.equal((await request(s.port, "/health", { hosts: ["127.1", "127.0.0.1"] })).status, 403);
    assert.equal((await request(s.port, "/health", { hosts: ["localhost:3000", "evil.example"] })).status, 200);
  });

  // @spec DASH-HOST-004
  test("the loopback rule holds whatever dashboard.allowed_hosts holds: a listed name and a LAN address are refused", async () => {
    const s = server();
    for (const [host, ok] of [["localhost:3000", true], ["127.0.0.1:3000", true], ["[::1]:3000", true], ["192.168.1.5:3000", false], ["streampc:3000", false], ["evil.example", false]] as const) {
      assert.equal((await request(s.port, "/health", { hosts: [host] })).status, ok ? 200 : 403, host);
    }
  });

  // @spec DASH-HOST-005
  test("a state-changing request with an Origin that is not the Host's own is 403, and a GET or a request without an Origin is not affected", async () => {
    const s = server();
    const host = `127.0.0.1:${s.port}`;
    const own = `http://${host}`;
    for (const method of ["POST", "PUT", "DELETE", "PATCH"]) {
      for (const origin of ["http://evil.example", "null", "not a url", "", `http://127.0.0.1:${s.port + 1}`, "http://127.0.0.1", `https://${host}`, `${own}, http://evil.example`, `http://localhost:${s.port}`]) {
        const r = await request(s.port, "/unlock/forget", { method, hosts: [host], headers: { origin } });
        assert.equal(r.status, 403, `${method} Origin ${JSON.stringify(origin)}`);
      }
    }
    for (const origin of [own, `${own}/some/path?x=1`, `HTTP://${host}`, `http://0x7f.1:${s.port}`, `http://2130706433:${s.port}`]) {
      assert.equal((await request(s.port, "/unlock/forget", { method: "POST", hosts: [host], headers: { origin } })).status, 204, `Origin ${origin}`);
    }
    assert.equal((await request(s.port, "/unlock/forget", { method: "POST", hosts: [host] })).status, 204, "no Origin");
    assert.equal((await request(s.port, "/health", { hosts: [host], headers: { origin: "http://evil.example" } })).status, 200, "a GET is unaffected");
    assert.equal((await request(s.port, "/health", { method: "OPTIONS", hosts: [host], headers: { origin: "http://evil.example" } })).status, 200, "OPTIONS is unaffected");
  });

  // @spec DASH-HOST-004, DASH-HOST-005
  test("the Host and Origin refusals come before any route: a foreign Origin on a route that would answer 401 is 403", async () => {
    const s = server();
    assert.equal((await request(s.port, "/unlock/link", { method: "POST", hosts: ["rebind.example"], headers: { origin: "http://evil.example" } })).status, 403);
    assert.equal((await request(s.port, "/unlock/link", { method: "POST", hosts: [`127.0.0.1:${s.port}`], headers: { origin: "http://evil.example" } })).status, 403);
    assert.equal((await request(s.port, "/unlock/link", { method: "POST", hosts: [`127.0.0.1:${s.port}`] })).status, 401);
  });
});

// The full surface bound beyond loopback and the LAN listener follow the LAN rule: an address literal, localhost or a listed name.
conformance("the Host rule of every listener other machines can reach", { host: "0.0.0.0" }, (server) => {
  for (const surface of ["full surface bound beyond loopback", "LAN listener"] as const) {
    const port = (s: { port: number; lanPort: number }): number => (surface === "LAN listener" ? s.lanPort : s.port);

    // @spec DASH-HOST-009
    test(`${surface}: a Host that is not an IP literal, localhost or a listed name is 403 forbidden and nothing runs; the rest are served`, async () => {
      const s = server();
      for (const [host, ok] of LAN_HOSTS) {
        const r = await request(port(s), "/health", { hosts: [host] });
        assert.deepEqual(forbidden(r), ok ? [200, "ok"] : [403, "forbidden"], `Host ${JSON.stringify(host)}`);
      }
      assert.deepEqual(forbidden(await request(port(s), "/health", { hosts: [] })), [403, "forbidden"], "HTTP/1.0 with no Host");
    });

    // @spec DASH-HOST-005, DASH-HOST-010
    test(`${surface}: a state-changing request with an Origin that is not the Host's own is 403 before any route, and one with its own Origin or none is not`, async () => {
      const s = server();
      const host = "192.168.1.5:3001";
      for (const method of ["POST", "PUT", "DELETE"]) {
        for (const origin of ["http://evil.example", "null", "not a url", "http://192.168.1.5:3002", `https://${host}`]) {
          const r = await request(port(s), "/health", { method, hosts: [host], headers: { origin } });
          assert.equal(r.status, 403, `${method} Origin ${origin}`);
        }
      }
      // Past the guard the request reaches its handler: the LAN listener answers /health to any method, the full surface answers the forget route.
      const [path, want] = surface === "LAN listener" ? ["/health", [200, "ok"]] as const : ["/unlock/forget", [204, ""]] as const;
      for (const origin of [undefined, `http://${host}`]) {
        const r = await request(port(s), path, { method: "POST", hosts: [host], ...(origin ? { headers: { origin } } : {}) });
        assert.deepEqual(forbidden(r), want, `POST ${path} Origin ${String(origin)}`);
      }
      assert.equal((await request(port(s), "/health", { hosts: [host], headers: { origin: "http://evil.example" } })).status, 200, "a GET is unaffected");
    });
  }
});
