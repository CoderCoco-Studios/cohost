import assert from "node:assert/strict";
import type { Reply } from "./http.js";

const SKIP = ["date", "connection", "keep-alive", "transfer-encoding", "content-length"];

/** A body as a recorded file holds it: its text when it is valid UTF-8 (readable in review), else `base64:` and its bytes in base64. */
export const bodyValue = (body: Buffer): string => {
  const text = body.toString("utf8");
  return Buffer.from(text, "utf8").equals(body) ? text : `base64:${body.toString("base64")}`;
};

/**
 * What a case compares between the two servers: the status, the header names in the order they came, every value but the
 * connection's and the framing's (the parsers' to choose, DSRV-HTTP-006; a body is held to its `content-length` where it has one), and
 * the body, byte for byte.
 */
export const shape = (r: Reply): [number, string[], Record<string, string>, string] => {
  const length = r.header("content-length");
  if (length !== undefined && r.status !== 304 && r.body.length > 0) assert.equal(length, String(r.body.length), "content-length is the body's length");
  const names = [...r.headers.keys()].filter((k) => !SKIP.includes(k));
  const values: Record<string, string> = {};
  for (const k of names) values[k] = (r.headers.get(k) ?? []).join(", ");
  return [r.status, names, values, bodyValue(r.body)];
};

/** A glTF binary holding the head of a VRM 1.0 model and `bin` bytes of geometry after it. */
export function vrmFile(json: string, bin = 0): Buffer {
  let text = json;
  while (Buffer.byteLength(text) % 4) text += " ";
  const body = Buffer.from(text);
  const chunks = [Buffer.alloc(8), body];
  chunks[0]!.writeUInt32LE(body.length, 0);
  chunks[0]!.writeUInt32LE(0x4e4f534a, 4);
  if (bin) {
    const h = Buffer.alloc(8);
    h.writeUInt32LE(bin, 0);
    h.writeUInt32LE(0x004e4942, 4);
    chunks.push(h, Buffer.alloc(bin));
  }
  const rest = Buffer.concat(chunks);
  const head = Buffer.alloc(12);
  head.write("glTF", 0, "latin1");
  head.writeUInt32LE(2, 4);
  head.writeUInt32LE(12 + rest.length, 8);
  return Buffer.concat([head, rest]);
}
export const vrm = (name: string, bin: number): Buffer =>
  vrmFile(`{"asset":{"version":"2.0"},"extensionsUsed":["VRMC_vrm"],"extensions":{"VRMC_vrm":{"specVersion":"1.0","meta":{"name":"${name}"}}}}`, bin);

