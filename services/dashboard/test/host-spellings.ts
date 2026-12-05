import net from "node:net";

/**
 * `Host` values for the loopback-bound full surface (DASH-HOST-004). The first three rows of `LOOPBACK_BROWSER` are what a
 * browser sends for the supported ways of opening the dashboard: `http://localhost:<port>`, `http://127.0.0.1:<port>` (the
 * unlock link and `--open`) and `http://[::1]:<port>` (started with `--host ::1`); a browser writes the host in lower case
 * and canonical form whatever was typed, and leaves the port out only for port 80.
 */
export const LOOPBACK_BROWSER = ["localhost:3000", "127.0.0.1:3000", "[::1]:3000", "localhost", "127.0.0.1", "[::1]"];

/** Other values that name a loopback host as CTRL-CONFIG-002 writes it: any 127.0.0.0/8 address, any letter case, any port from 0 to 65535. */
export const LOOPBACK_OTHER_ALLOWED = ["127.9.9.9:1", "127.255.255.255:65535", "127.0.0.2", "LOCALHOST:3000", "LocalHost", "localhost:65535", "localhost:0"];

/** Refused although the URL parser would read each as a loopback host: the check judges the header's own text. */
export const LOOPBACK_OTHER_SPELLINGS = [
  "127.1", "127.1:3000", "127.0.0", "0x7f.1", "0x7f.0.0.1:3000", "2130706433", "2130706433:3000", "0177.0.0.1", "0177.0.0.1:3000",
  "127.0.0.1.", "127.0.0.1.:3000", "[0:0:0:0:0:0:0:1]", "[0:0:0:0:0:0:0:1]:3000", "[::0001]:3000",
  "user@localhost", "user:pw@127.0.0.1:3000", "localhost/x", "localhost:3000/x", "localhost?x", "localhost#x",
  "localhost:", "[::1]:", "lo\tcalhost", "%6cocalhost", "１２７.0.0.1", "127。0。0。1",
];

/** Refused, and never a loopback host under any reading. */
export const LOOPBACK_REFUSED = [
  "evil.example", "evil.example:3000", "rebind.evil.example:3000", "localhost.evil.example", "127.evil.example", "127.0.0.1.evil.example",
  "128.0.0.1", "10.0.0.5:3000", "192.168.1.5:3000", "0.0.0.0", "[::2]:3000", "[::]:3000", "[::ffff:127.0.0.1]", "streampc:3000",
  "localhost.", "localhost.:3000", "LOCALHOST.", "[127.0.0.1]", "[localhost]", "::1", "::1:3000", "[::1", "::1]", "[::1]x", "[::1%lo]",
  "localhost:abc", "localhost:3000x", "localhost:123456", "localhost:65536", "localhost:99999", "[::1]:99999", "localhost:-1", "localhost:3000:1",
  "127.0.0.256", "127.0.0.1.1", "local host", "localhost :3000", "a b",
];

/** The payload of a chunked body. */
function unchunk(body: string): string {
  let out = "";
  for (let rest = body; ;) { // each chunk: its size in hex, CRLF, the bytes, CRLF
    const eol = rest.indexOf("\r\n");
    const size = eol < 0 ? 0 : parseInt(rest.slice(0, eol), 16);
    if (!(size > 0)) return out;
    out += rest.slice(eol + 2, eol + 2 + size);
    rest = rest.slice(eol + 2 + size + 2);
  }
}

/** One request written as text on a socket, so the `Host` header lines can be anything; resolves the status code and the body. */
export function rawRequest(port: number, head: string): Promise<{ status: number; body: string }> {
  return new Promise((resolve, reject) => {
    const s = net.connect(port, "127.0.0.1", () => s.write(head));
    let buf = "";
    const done = (): void => {
      const m = /^HTTP\/1\.[01] (\d{3})/.exec(buf);
      const split = buf.indexOf("\r\n\r\n");
      const body = buf.slice(split + 4);
      resolve({ status: m ? Number(m[1]) : 0, body: /\r\ntransfer-encoding: chunked\r\n/i.test(buf.slice(0, split + 2)) ? unchunk(body) : body });
    };
    s.on("data", (d) => { buf += d.toString("latin1"); if (/^HTTP\/1\.[01] 101/.test(buf)) { s.destroy(); done(); } });
    s.on("error", reject);
    s.on("close", done);
  });
}

/** A `GET` of `path` with the given `Host` header lines (none: HTTP/1.0 without the header). */
export function getWithHosts(port: number, path: string, hosts: readonly string[]): Promise<{ status: number; body: string }> {
  const version = hosts.length === 0 ? "1.0" : "1.1";
  return rawRequest(port, `GET ${path} HTTP/${version}\r\n${hosts.map((h) => `Host: ${h}\r\n`).join("")}Connection: close\r\n\r\n`);
}

/** A `/ws` upgrade with the given `Host` header lines; status 101 when the upgrade completed. */
export function upgradeWithHosts(port: number, hosts: readonly string[]): Promise<{ status: number; body: string }> {
  const version = hosts.length === 0 ? "1.0" : "1.1";
  return rawRequest(port, `GET /ws HTTP/${version}\r\n${hosts.map((h) => `Host: ${h}\r\n`).join("")}Upgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n`);
}
