import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { Readable } from "node:stream";
import type http from "node:http";
import { BodyNotUtf8, BodyTooLarge, bodyText, readBody, readText } from "../src/body.js";

const req = (chunks: string[], headers: Record<string, string> = {}) => Object.assign(Readable.from(chunks.map((c) => Buffer.from(c))), { headers }) as unknown as http.IncomingMessage;

// @spec DASH-SRV-HTTP-015
test("readBody returns the bytes up to the cap and flags a larger body, draining the rest", async () => {
  assert.deepEqual(await readBody(req(["ab", "cd"]), 4), { data: Buffer.from("abcd"), tooLarge: false });
  assert.deepEqual(await readBody(req(["abc", "de"]), 4), { data: Buffer.alloc(0), tooLarge: true });
  assert.deepEqual(await readBody(req(["x"], { "content-length": "99" }), 4), { data: Buffer.alloc(0), tooLarge: true }, "declared length over the cap");
});

// @spec DASH-SRV-HTTP-015
test("readText gives the body as text, up to 64 KiB, and throws BodyTooLarge past it", async () => {
  assert.equal(await readText(req(["héllo"])), "héllo");
  await assert.rejects(readText(req(["x".repeat(64 * 1024 + 1)])), BodyTooLarge);
  assert.equal((await readText(req(["x".repeat(64 * 1024)]))).length, 64 * 1024);
});

// @spec DASH-SRV-HTTP-015
test("the routes, inject and viewers modules read bodies only through body.ts", () => {
  for (const f of ["routes", "inject", "viewers"]) {
    const src = readFileSync(new URL(`../src/${f}.ts`, import.meta.url), "utf8");
    assert.doesNotMatch(src, /req\.on\(\s*"data"/, `${f}.ts reads the request stream itself`);
  }
});

// @spec DASH-SRV-HTTP-018
test("a body is decoded as UTF-8 strictly: bytes that are not valid UTF-8 throw BodyNotUtf8, and a byte order mark stays", async () => {
  const bytes = (...parts: (string | number[])[]) => Object.assign(Readable.from([Buffer.concat(parts.map((p) => Buffer.from(p as never)))]), { headers: {} }) as unknown as http.IncomingMessage;
  // A lone continuation byte, a lead byte at the end, an overlong form, a surrogate written as three bytes.
  for (const bad of [[0x80], [0xc3], [0xc0, 0xaf], [0xed, 0xa0, 0xbd]]) {
    await assert.rejects(readText(bytes("# Coco ", bad)), BodyNotUtf8);
    assert.throws(() => bodyText(Buffer.from(bad)), BodyNotUtf8);
  }
  assert.equal(await readText(bytes([0xef, 0xbb, 0xbf], "héllo 😀")), "\ufeffhéllo 😀");
  assert.equal(bodyText(Buffer.from("\ufffd")), "\ufffd", "a replacement character that was sent is text");
});

// @spec DASH-SRV-HTTP-018
test("no module of the server decodes a request body leniently", () => {
  for (const f of ["routes", "inject", "viewers", "recovery", "secrets", "settings", "expressions", "tools-routes", "routing", "body"]) {
    const src = readFileSync(new URL(`../src/${f}.ts`, import.meta.url), "utf8");
    assert.doesNotMatch(src, /\.toString\(\s*"utf-?8"\s*\)/, `${f}.ts decodes bytes with Buffer's lenient decoder`);
  }
});
