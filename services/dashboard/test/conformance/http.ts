/**
 * The suite's HTTP client: requests written as text on a raw socket, so every header (a `Host` of any spelling, none, two) and
 * every request target goes out as given, and responses read as the bytes that came.
 *
 * Where the HTTP parser alone decides (dashboard-server DSRV-HTTP-006: request-target characters, header block size and count,
 * known methods, `content-length` against chunked framing of a short body) the suite asserts nothing, and this client hides the
 * difference: it decodes a chunked body, so a body is the same bytes whichever framing a server chose, and no case asserts
 * `content-length` on a 304 or `connection: keep-alive` on a response. Cases use only GET, HEAD, POST, PUT, DELETE, PATCH and
 * OPTIONS, and only request targets both parsers deliver.
 */
import { connect, type Socket } from "node:net";

/** A value `JSON.stringify` keeps whole: a function member would be dropped from a body, so the type refuses it (an `undefined` member is dropped on purpose and allowed). */
export type Json = null | boolean | number | string | Json[] | { [key: string]: Json | undefined };

export interface Reply {
  status: number;
  /** Header names lower-cased, each with every value it came with, in order. */
  headers: Map<string, string[]>;
  body: Buffer;
  /** The whole response head, status line included. */
  head: string;
  text: string;
  /** The first value of `name`. */
  header(name: string): string | undefined;
  /** Every value of `name`, in order. */
  all(name: string): string[];
  /** The value of `name`, which the response carries at most once: throws when it carries it twice or more. */
  one(name: string): string | undefined;
}

/** `headRequest`: the response is to a HEAD, so every byte after the header block is returned in `body` as it came, to be asserted empty. */
function parse(raw: Buffer, headRequest: boolean): Reply | undefined {
  const end = raw.indexOf("\r\n\r\n");
  if (end < 0) return undefined;
  const head = raw.subarray(0, end).toString("latin1");
  const [line, ...lines] = head.split("\r\n");
  const m = /^HTTP\/1\.[01] (\d{3})/.exec(line ?? "");
  const headers = new Map<string, string[]>();
  for (const l of lines) {
    const i = l.indexOf(":");
    if (i < 0) continue;
    const k = l.slice(0, i).toLowerCase();
    headers.set(k, [...(headers.get(k) ?? []), l.slice(i + 1).trim()]);
  }
  let body: Buffer = raw.subarray(end + 4);
  if (!headRequest && /chunked/i.test(headers.get("transfer-encoding")?.[0] ?? "")) body = dechunk(body);
  return {
    status: m ? Number(m[1]) : 0, headers, body, head, text: body.toString("utf8"),
    header: (name) => headers.get(name.toLowerCase())?.[0],
    all: (name) => headers.get(name.toLowerCase()) ?? [],
    one: (name) => {
      const v = headers.get(name.toLowerCase()) ?? [];
      if (v.length > 1) throw new Error(`the response carries ${name} ${v.length} times: ${JSON.stringify(v)}`);
      return v[0];
    },
  };
}

function dechunk(raw: Buffer): Buffer {
  const out: Buffer[] = [];
  for (let at = 0; ;) {
    const eol = raw.indexOf("\r\n", at);
    if (eol < 0) break;
    const size = parseInt(raw.subarray(at, eol).toString("latin1"), 16);
    if (!(size > 0)) break;
    out.push(raw.subarray(eol + 2, eol + 2 + size));
    at = eol + 2 + size + 2;
  }
  return Buffer.concat(out);
}

/** Writes `text` to a new connection and reads until the server closes it; resolves the response, or rejects when none came. */
export function exchange(port: number, text: string | Buffer, o: { head?: boolean; ms?: number } = {}): Promise<Reply> {
  return new Promise((resolve, reject) => {
    const chunks: Buffer[] = [];
    const s = connect(port, "127.0.0.1", () => s.write(text));
    const timer = setTimeout(() => { s.destroy(); reject(new Error(`no complete response within ${o.ms ?? 15_000} ms`)); }, o.ms ?? 15_000);
    s.on("data", (d: Buffer) => chunks.push(d));
    s.on("error", (e) => { clearTimeout(timer); reject(e); });
    s.on("close", () => {
      clearTimeout(timer);
      const r = parse(Buffer.concat(chunks), o.head ?? false);
      if (r) resolve(r); else reject(new Error(`the connection closed with no response (${Buffer.concat(chunks).length} bytes)`));
    });
  });
}

export interface RequestOptions {
  method?: string;
  headers?: Record<string, string>;
  /** `Host` header lines: the default is one naming the port; an empty list sends none (HTTP/1.0, as HTTP/1.1 without one is a 400). */
  hosts?: readonly string[];
  body?: string | Buffer;
  version?: "1.0" | "1.1";
}

/** One request with `Connection: close`; the response is read to the end of the connection. */
export function request(port: number, path: string, o: RequestOptions = {}): Promise<Reply> {
  const method = o.method ?? "GET";
  const hosts = o.hosts ?? [`127.0.0.1:${port}`];
  const version = o.version ?? (hosts.length === 0 ? "1.0" : "1.1");
  const body = o.body === undefined ? undefined : Buffer.from(o.body);
  const head = `${method} ${path} HTTP/${version}\r\n${hosts.map((h) => `Host: ${h}\r\n`).join("")}${Object.entries(o.headers ?? {}).map(([k, v]) => `${k}: ${v}\r\n`).join("")}${body ? `Content-Length: ${body.length}\r\n` : method === "POST" || method === "PUT" ? "Content-Length: 0\r\n" : ""}Connection: close\r\n\r\n`;
  return exchange(port, body ? Buffer.concat([Buffer.from(head, "latin1"), body]) : head, { head: method === "HEAD" });
}

/** A kept-alive connection: write requests, read one response each by its framing. */
export class Conn {
  private buf = Buffer.alloc(0);
  private waiting: (() => void) | undefined;
  closedAt: number | undefined;
  readonly closed: Promise<void>;
  constructor(private readonly s: Socket) {
    s.on("data", (d: Buffer) => { this.buf = Buffer.concat([this.buf, d]); this.waiting?.(); });
    this.closed = new Promise((r) => {
      s.on("close", () => { this.closedAt = Date.now(); this.waiting?.(); r(); });
      s.on("error", () => undefined);
    });
  }
  static open(port: number): Promise<Conn> {
    return new Promise((resolve, reject) => {
      const s = connect(port, "127.0.0.1", () => resolve(new Conn(s)));
      s.once("error", reject);
    });
  }
  write(text: string): void { this.s.write(text); }
  /** The bytes received and not yet read as a response. */
  get pending(): number { return this.buf.length; }
  /** The next response, framed by `content-length` or chunked (a head alone when it has neither); rejects when the connection closes first. */
  async read(): Promise<Reply> {
    for (;;) {
      const end = this.buf.indexOf("\r\n\r\n");
      if (end >= 0) {
        const head = parse(this.buf, true)!;
        const bodyless = head.status === 304 || head.status === 204;
        let total: number | undefined;
        if (bodyless) total = end + 4;
        else if (/chunked/i.test(head.header("transfer-encoding") ?? "")) {
          const last = this.buf.indexOf("\r\n0\r\n\r\n", end + 2);
          total = last >= 0 ? last + 7 : undefined;
        } else total = end + 4 + Number(head.header("content-length") ?? 0);
        if (total !== undefined && this.buf.length >= total) {
          const r = parse(this.buf.subarray(0, total), false)!;
          this.buf = this.buf.subarray(total);
          return r;
        }
      }
      if (this.closedAt !== undefined) throw new Error("the connection closed before a whole response");
      await new Promise<void>((r) => { this.waiting = r; });
    }
  }
  destroy(): void { this.s.destroy(); }
}
