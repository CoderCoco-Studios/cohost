import type http from "node:http";

/** The cap on every JSON or text body the dashboard reads. */
export const BODY_LIMIT = 64 * 1024;

/** Thrown by `readText` when the body is over the cap (the rest has been drained and discarded). */
export class BodyTooLarge extends Error {}

/**
 * Collects a request body up to `max` bytes. Past the cap the rest is drained and discarded, `tooLarge` is true and
 * `data` is empty; a declared `content-length` over the cap is judged before any byte is kept.
 */
// @spec DASH-SRV-HTTP-015
export function readBody(req: http.IncomingMessage, max: number): Promise<{ data: Buffer; tooLarge: boolean }> {
  return new Promise((resolve, reject) => {
    const declared = Number(req.headers["content-length"]);
    let tooLarge = Number.isFinite(declared) && declared > max;
    const chunks: Buffer[] = [];
    let size = 0;
    req.on("data", (c: Buffer) => {
      if (tooLarge) return;
      size += c.length;
      if (size > max) { tooLarge = true; chunks.length = 0; return; }
      chunks.push(c);
    });
    req.on("end", () => resolve({ data: tooLarge ? Buffer.alloc(0) : Buffer.concat(chunks), tooLarge }));
    req.on("error", reject);
  });
}

/** Thrown by `bodyText` when the body is not valid UTF-8; the handlers answer it with `notUtf8` (DASH-SRV-HTTP-018). */
export class BodyNotUtf8 extends Error {}

/** The answer to a body that is not valid UTF-8: one issue at the empty path, the shape of a refused store write. */
export const NOT_UTF8 = { ok: false, issues: [{ path: "", message: "the body is not valid UTF-8" }] } as const;

const strict = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true });

/**
 * A body's bytes as text. They are decoded strictly: bytes that are not valid UTF-8 throw `BodyNotUtf8`, so no route saves or
 * publishes a text with U+FFFD where the sender wrote something else. A byte order mark stays in the text as U+FEFF.
 */
// @spec DASH-SRV-HTTP-018
export function bodyText(data: Uint8Array): string {
  try { return strict.decode(data); } catch { throw new BodyNotUtf8(NOT_UTF8.issues[0].message); }
}

/** Answers 400 with `NOT_UTF8`, or cuts the connection when the headers already went out. */
// @spec DASH-SRV-HTTP-018
export function notUtf8(res: http.ServerResponse): void {
  if (res.headersSent) { res.destroy(); return; }
  res.writeHead(400, { "content-type": "application/json", "cache-control": "no-store" });
  res.end(JSON.stringify(NOT_UTF8));
}

/** The request body as UTF-8 text, up to 64 KiB; past the cap `BodyTooLarge` is thrown, and `BodyNotUtf8` for bytes that are not UTF-8. */
// @spec DASH-SRV-HTTP-015, DASH-SRV-HTTP-018
export async function readText(req: http.IncomingMessage): Promise<string> {
  const { data, tooLarge } = await readBody(req, BODY_LIMIT);
  if (tooLarge) throw new BodyTooLarge();
  return bodyText(data);
}
