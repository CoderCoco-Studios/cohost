// Records what the TypeScript model store (`services/dashboard/src/models.ts`) makes of a corpus of small glTF binaries and of upload names,
// for the golden file the Rust model store is held to (DSRV-RTE-079, DSRV-RTE-081, DSRV-RTE-082):
//   models-cases.json  `heads`: for each case the file's bytes (hex), what `judgeHead` decides about the whole of them and what the
//                      store's listing of a file holding them makes of it (its metadata, or its error; a head for which `judgeHead` throws is
//                      recorded as `{throws: true}`); `names`: each upload name
//                      and the stored name `derivedName` derives from it.
// A text with a lone surrogate is written by `JSON.stringify` as its `\udXXX` escape. A case with `deep` set nests its JSON deeper than
// the 512 levels the Rust JSON reader reads (DSRV-RTE-078): Node's verdict is recorded and the Rust test holds the crate to the error.
// Run from a checkout with its dependencies and addons built, to rewrite the file:
//   TSX_TSCONFIG_PATH=tsconfig.test.json pnpm exec tsx crates/cohost-dashboard/tests/golden/models.mts
// `services/dashboard/test/models-golden.test.ts` calls `generate()` and fails when the file differs from its output.
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { derivedName, judgeHead, ModelStore, type HeadVerdict } from "../../../../services/dashboard/src/models.js";

const here = dirname(fileURLToPath(import.meta.url));

/** A glTF binary: the header, then a JSON chunk (padded with spaces to a multiple of 4) and, optionally, a BIN chunk of `bin` zero bytes. */
function glb(json: Buffer | string, o: { magic?: string; version?: number; chunkType?: number; jsonLen?: number; total?: number; bin?: number; pad?: boolean } = {}): Buffer {
  let body = typeof json === "string" ? Buffer.from(json) : json;
  if (o.pad !== false) while (body.length % 4) body = Buffer.concat([body, Buffer.from(" ")]);
  const jh = Buffer.alloc(8);
  jh.writeUInt32LE(o.jsonLen ?? body.length, 0);
  jh.writeUInt32LE(o.chunkType ?? 0x4e4f534a, 4);
  const parts = [jh, body];
  if (o.bin !== undefined) {
    const bh = Buffer.alloc(8);
    bh.writeUInt32LE(o.bin, 0);
    bh.writeUInt32LE(0x004e4942, 4);
    parts.push(bh, Buffer.alloc(o.bin));
  }
  const rest = Buffer.concat(parts);
  const head = Buffer.alloc(12);
  head.write(o.magic ?? "glTF", 0, "latin1");
  head.writeUInt32LE(o.version ?? 2, 4);
  head.writeUInt32LE(o.total ?? 12 + rest.length, 8);
  return Buffer.concat([head, rest]);
}

const j = (v: unknown): Buffer => glb(JSON.stringify(v));
const V1 = (ext: Record<string, unknown>, more: Record<string, unknown> = {}) => ({ asset: { version: "2.0" }, extensionsUsed: ["VRMC_vrm"], extensions: { VRMC_vrm: { specVersion: "1.0", ...ext } }, ...more });
const V0 = (ext: Record<string, unknown>, more: Record<string, unknown> = {}) => ({ asset: { version: "2.0" }, extensionsUsed: ["VRM"], extensions: { VRM: { ...ext } }, ...more });
const emoji = "\u{1F600}";

interface Case { name: string; bytes: Buffer; deep?: boolean }
const cases: Case[] = [];
const add = (name: string, bytes: Buffer, deep = false): void => { cases.push({ name, bytes, ...(deep ? { deep } : {}) }); };

// ---- accepted heads
const full1 = V1({
  meta: {
    name: "Aiko", authors: ["A", "B", 3, null, "C"], licenseUrl: "https://example.com/l", avatarPermission: "everyone", commercialUsage: "personalNonProfit",
    creditNotation: "required", modification: "prohibited", redistribution: "prohibited", allowExcessivelyViolentUsage: false, allowExcessivelySexualUsage: true,
    allowPoliticalOrReligiousUsage: false, allowAntisocialOrHateUsage: true, copyrightInformation: "c", contactInformation: "x",
  },
  expressions: { preset: { happy: {}, aa: {}, blink: {} }, custom: { zeta: {}, alpha: {}, happy: {} } },
});
add("v1 full", glb(JSON.stringify(full1), { bin: 16 }));
add("v1 minimal", j(V1({})));
add("v1 no meta object", j(V1({ meta: 5 })));
add("v1 usage of other types", j(V1({ meta: { avatarPermission: 5, commercialUsage: null, creditNotation: ["x"], modification: true, redistribution: "" } })));
add("v1 title not a string", j(V1({ meta: { name: 12, authors: "nope", licenseUrl: false } })));
add("v1 expressions not objects", j(V1({ expressions: { preset: [1, 2], custom: "x" } })));
add("v1 expressions only custom", j(V1({ expressions: { custom: { b: {}, a: {} } } })));
add("v1 integer-like expression keys", j(V1({ expressions: { preset: { "10": {}, "2": {}, "1": {}, b: {} }, custom: { "01": {}, "4294967295": {}, "4294967294": {} } } })));
add("v1 expression keys by code unit", j(V1({ expressions: { custom: { [emoji]: {}, "\uffff": {}, "\ue000": {}, a: {}, A: {}, "é": {}, "": {} } } })));
add("v1 expression keys with lone surrogates", glb(`{"asset":{"version":"2.0"},"extensionsUsed":["VRMC_vrm"],"extensions":{"VRMC_vrm":{"expressions":{"custom":{"\\ud800x":{},"\\udc00":{},"a":{},"\\ud83d\\ude00":{},"\\ud800":{}}}}}}`));
add("v1 more than 256 expressions", j(V1({ expressions: { custom: Object.fromEntries(Array.from({ length: 300 }, (_, i) => [`e${String(i).padStart(3, "0")}`, {}])) } })));
add("v1 more than 256 expressions in two lists", j(V1({ expressions: { preset: Object.fromEntries(Array.from({ length: 200 }, (_, i) => [`p${i}`, {}])), custom: Object.fromEntries(Array.from({ length: 200 }, (_, i) => [`q${i}`, {}])) } })));
add("v1 cut at 500 code points", j(V1({ meta: { name: emoji.repeat(600), authors: ["x".repeat(2000), emoji.repeat(501)], licenseUrl: "é".repeat(501) } })));
add("v1 cut keeps a pair at the limit", j(V1({ meta: { name: "a".repeat(499) + emoji + "b" } })));
add("v1 cut with a lone high surrogate", glb(`{"asset":{},"extensionsUsed":["VRMC_vrm"],"extensions":{"VRMC_vrm":{"meta":{"name":"${"a".repeat(499)}\\ud83d${"b".repeat(10)}","authors":["\\ud800${"x".repeat(600)}","\\udc00"],"licenseUrl":"\\ud83d\\ude00\\ud83d"}}}}`));
add("v1 lone surrogates in the usage", glb(`{"extensionsUsed":["VRMC_vrm"],"extensions":{"VRMC_vrm":{"meta":{"avatarPermission":"\\ud800","modification":"a\\udc00b"}}}}`));
add("v1 duplicate keys", glb(`{"extensionsUsed":["x"],"extensionsUsed":["VRMC_vrm"],"extensions":{"VRMC_vrm":{"meta":{"name":"first","name":"second"}},"VRMC_vrm":{"meta":{"name":"third"}}}}`));
add("v1 __proto__ keys", glb(`{"__proto__":{"x":1},"extensionsUsed":["VRMC_vrm"],"extensions":{"__proto__":{},"VRMC_vrm":{"expressions":{"custom":{"__proto__":{},"constructor":{}}}}}}`));
add("v1 extensionsUsed with non-strings", glb(`{"extensionsUsed":[1,null,"VRMC_vrm",{}],"extensions":{"VRMC_vrm":{}}}`));
add("v1 listed twice", glb(`{"extensionsUsed":["VRMC_vrm","VRMC_vrm"],"extensions":{"VRMC_vrm":{}}}`));
add("v1 with whitespace and unicode escapes", glb(`  {\n "extensionsUsed" : [ "VRMC\\u005fvrm" ] ,\n "extensions":{"VRMC_vrm":{"meta":{"name":"\\u00e9\\n\\t\\"q\\""}}}\n}  `));
add("v1 invalid UTF-8 in a name", glb(Buffer.concat([Buffer.from(`{"extensionsUsed":["VRMC_vrm"],"extensions":{"VRMC_vrm":{"meta":{"name":"a`), Buffer.from([0xff, 0xc3, 0x28, 0xe2, 0x82]), Buffer.from(`b"}}}}`)])));
add("v1 numbers in extension lists", glb(`{"extensionsUsed":["VRMC_vrm"],"extensionsRequired":["VRMC_vrm","VRMC_springBone","KHR_materials_unlit","EXT_texture_webp"],"extensions":{"VRMC_vrm":{}},"x":[1e999,-0,1.5e300]}`));
add("v1 every supported extension required", j(V1({}, { extensionsRequired: ["VRM", "VRMC_vrm", "VRMC_springBone", "VRMC_node_constraint", "VRMC_materials_mtoon", "VRMC_materials_hdr_emissiveMultiplier", "KHR_materials_unlit", "KHR_materials_emissive_strength", "KHR_texture_transform", "KHR_mesh_quantization", "EXT_texture_webp"] })));
add("v1 data uris are allowed", j(V1({}, { buffers: [{ uri: "data:application/octet-stream;base64,AAAA", byteLength: 3 }, {}], images: [{ uri: "data:image/png;base64,AA" }, 5, null, "x", []] })));
add("v1 extensionsRequired not an array", j(V1({}, { extensionsRequired: "Foo" })));
add("v1 buffers not an array", j(V1({}, { buffers: { uri: "x.bin" }, images: "x" })));
add("v1 uri undefined in an object", j(V1({}, { buffers: [{ byteLength: 1 }], images: [{ name: "x" }] })));
add("v1 total length is not checked", glb(JSON.stringify(V1({})), { total: 7 }));
add("v1 no BIN chunk but a large total", glb(JSON.stringify(V1({})), { total: 0xffffffff }));
add("v1 deep 512 levels", glb(`{"extensionsUsed":["VRMC_vrm"],"extensions":{"VRMC_vrm":{}},"junk":${"[".repeat(511)}${"]".repeat(511)}}`));
add("v1 deep 513 levels", glb(`{"extensionsUsed":["VRMC_vrm"],"extensions":{"VRMC_vrm":{}},"junk":${"[".repeat(512)}${"]".repeat(512)}}`), true);
add("v1 deep 600 levels", glb(`{"extensionsUsed":["VRMC_vrm"],"extensions":{"VRMC_vrm":{}},"junk":${"[".repeat(600)}${"]".repeat(600)}}`), true);
add("v1 deep objects 513 levels", glb(`{"extensionsUsed":["VRMC_vrm"],"extensions":{"VRMC_vrm":{}},"junk":${'{"a":'.repeat(512)}1${"}".repeat(512)}}`), true);

add("v0 full", j(V0({
  meta: { title: "Hana", author: "Someone", licenseName: "Other", otherLicenseUrl: "https://example.com/o", allowedUserName: "OnlyAuthor", commercialUssageName: "Allow", violentUssageName: "Disallow", sexualUssageName: "Disallow" },
  blendShapeMaster: { blendShapeGroups: [
    { name: "Joy", presetName: "joy" }, { name: "A", presetName: "a" }, { name: "Neutral", presetName: "neutral" }, { name: "Blink_L", presetName: "blink_l" }, { name: "LookDown", presetName: "lookdown" },
    { name: "Sorrow", presetName: "sorrow" }, { name: "Fun", presetName: "fun" }, { name: "Mine", presetName: "unknown" }, { name: "Plain" }, { name: 5, presetName: "joy" },
    { presetName: "joy" }, null, "x", { name: "Odd", presetName: "constructor" }, { name: "Odd2", presetName: "toString" }, { name: "Odd3", presetName: "__proto__" },
    { name: "Joy", presetName: "joy" }, { name: "I", presetName: "i" }, { name: "U", presetName: "u" }, { name: "E", presetName: "e" }, { name: "O", presetName: "o" },
    { name: "Angry", presetName: "angry" }, { name: "Blink", presetName: "blink" }, { name: "Blink_R", presetName: "blink_r" }, { name: "LookUp", presetName: "lookup" },
    { name: "LookLeft", presetName: "lookleft" }, { name: "LookRight", presetName: "lookright" },
  ] },
})));
add("v0 minimal", j(V0({})));
add("v0 author empty", j(V0({ meta: { title: "T", author: "" } })));
add("v0 author only", j(V0({ meta: { author: "Z" } })));
add("v0 meta not an object", j(V0({ meta: [1] })));
add("v0 groups not an array", j(V0({ blendShapeMaster: { blendShapeGroups: {} } })));
add("v0 master not an object", j(V0({ blendShapeMaster: [] })));
add("v0 group names cut at 500", j(V0({ blendShapeMaster: { blendShapeGroups: [{ name: emoji.repeat(600) }, { name: "x".repeat(600) }, { name: "x".repeat(500) + "y" }] } })));
add("v0 group name with a lone surrogate", glb(`{"extensionsUsed":["VRM"],"extensions":{"VRM":{"blendShapeMaster":{"blendShapeGroups":[{"name":"\\ud800"},{"name":"a\\udc00"},{"name":"\\ud800"}]}}}}`));
add("v0 usage and license cut", j(V0({ meta: { title: "t".repeat(600), licenseName: emoji.repeat(501), otherLicenseUrl: "u".repeat(501), allowedUserName: "w".repeat(700) } })));
add("v0 with VRMC_vrm present but not used", glb(`{"extensionsUsed":["VRM"],"extensions":{"VRM":{"meta":{"title":"zero"}},"VRMC_vrm":{"meta":{"name":"one"}}}}`));
add("both versions", glb(`{"extensionsUsed":["VRM","VRMC_vrm"],"extensions":{"VRM":{"meta":{"title":"zero"}},"VRMC_vrm":{"meta":{"name":"one"}}}}`));
add("v0 used but v1 object present", glb(`{"extensionsUsed":["VRM"],"extensions":{"VRMC_vrm":{"meta":{"name":"one"}}}}`));
add("v0 used but its object is an array", glb(`{"extensionsUsed":["VRM"],"extensions":{"VRM":[]}}`));
add("v0 used but its object is null", glb(`{"extensionsUsed":["VRM"],"extensions":{"VRM":null}}`));

// ---- refused heads
const ok0 = (more: Record<string, unknown>) => j(V1({}, more));
add("not VRM: nothing listed", j({ asset: { version: "2.0" } }));
add("not VRM: used but no extensions", j({ extensionsUsed: ["VRMC_vrm"] }));
add("not VRM: extensions an array", j({ extensionsUsed: ["VRMC_vrm"], extensions: [] }));
add("not VRM: extensions null", j({ extensionsUsed: ["VRMC_vrm"], extensions: null }));
add("not VRM: extensionsUsed a string", j({ extensionsUsed: "VRMC_vrm", extensions: { VRMC_vrm: {} } }));
add("not VRM: extensionsUsed an object", j({ extensionsUsed: { 0: "VRMC_vrm" }, extensions: { VRMC_vrm: {} } }));
add("not VRM: object missing", j({ extensionsUsed: ["VRM", "VRMC_vrm"], extensions: { KHR_materials_unlit: {} } }));
add("required: unsupported string", ok0({ extensionsRequired: ["Foo"] }));
add("required: unsupported after supported", ok0({ extensionsRequired: ["VRMC_vrm", "KHR_texture_basisu", "Nope"] }));
add("required: wrong case", ok0({ extensionsRequired: ["vrmc_vrm"] }));
add("required: empty string", ok0({ extensionsRequired: [""] }));
add("required: lone surrogate string", glb(`{"extensionsUsed":["VRMC_vrm"],"extensions":{"VRMC_vrm":{}},"extensionsRequired":["a\\ud800","b"]}`));
add("required: astral string", ok0({ extensionsRequired: [`${emoji}x`] }));
add("required: a number", ok0({ extensionsRequired: [1] }));
add("required: zero", ok0({ extensionsRequired: [0] }));
add("required: negative zero", glb(`{"extensionsUsed":["VRMC_vrm"],"extensions":{"VRMC_vrm":{}},"extensionsRequired":[-0]}`));
add("required: a fraction", ok0({ extensionsRequired: [0.1] }));
add("required: a small number", ok0({ extensionsRequired: [0.000001] }));
add("required: a smaller number", ok0({ extensionsRequired: [0.0000001] }));
add("required: 1e21", glb(`{"extensionsUsed":["VRMC_vrm"],"extensions":{"VRMC_vrm":{}},"extensionsRequired":[1e21]}`));
add("required: 1e20", glb(`{"extensionsUsed":["VRMC_vrm"],"extensions":{"VRMC_vrm":{}},"extensionsRequired":[100000000000000000000]}`));
add("required: a long integer", glb(`{"extensionsUsed":["VRMC_vrm"],"extensions":{"VRMC_vrm":{}},"extensionsRequired":[123456789012345678901234567890]}`));
add("required: infinity", glb(`{"extensionsUsed":["VRMC_vrm"],"extensions":{"VRMC_vrm":{}},"extensionsRequired":[1e999]}`));
add("required: minus infinity", glb(`{"extensionsUsed":["VRMC_vrm"],"extensions":{"VRMC_vrm":{}},"extensionsRequired":[-1e999]}`));
add("required: 5e-324", glb(`{"extensionsUsed":["VRMC_vrm"],"extensions":{"VRMC_vrm":{}},"extensionsRequired":[5e-324]}`));
add("required: a large fraction", glb(`{"extensionsUsed":["VRMC_vrm"],"extensions":{"VRMC_vrm":{}},"extensionsRequired":[1.7976931348623157e308]}`));
add("required: 0.30000000000000004", glb(`{"extensionsUsed":["VRMC_vrm"],"extensions":{"VRMC_vrm":{}},"extensionsRequired":[0.30000000000000004]}`));
add("required: true", ok0({ extensionsRequired: [true] }));
add("required: false", ok0({ extensionsRequired: [false] }));
add("required: null", ok0({ extensionsRequired: [null] }));
add("required: an object", ok0({ extensionsRequired: [{ a: 1 }] }));
add("required: an empty object", ok0({ extensionsRequired: [{}] }));
add("required: an empty array", ok0({ extensionsRequired: [[]] }));
add("required: an array of members", ok0({ extensionsRequired: [[1, "x", null, [2, [null, true]], {}, false, "\u0000"]] }));
add("required: an array holding a null first", ok0({ extensionsRequired: [[null, null]] }));
add("required: an array holding an array of nulls", ok0({ extensionsRequired: [[[null], [[]], [null, 1]]] }));
add("required: an array with a lone surrogate", glb(`{"extensionsUsed":["VRMC_vrm"],"extensions":{"VRMC_vrm":{}},"extensionsRequired":[["a\\ud800",1.5]]}`));
// `String(entry)` throws a TypeError for an object with an own `toString` member (JSON never makes one callable, and the inherited `valueOf` answers
// the object itself), also inside an array, whose join converts each member: `judgeHead` throws and the listing gives `unknown error`.
add("required: an object with an own toString number", ok0({ extensionsRequired: [{ toString: 1 }] }));
add("required: an object with an own toString null", ok0({ extensionsRequired: [{ toString: null }] }));
add("required: an object with an own toString string", ok0({ extensionsRequired: [{ toString: "x", a: 1 }] }));
add("required: an object with an own toString object", ok0({ extensionsRequired: [{ toString: {} }] }));
add("required: an object with an own toString and valueOf", ok0({ extensionsRequired: [{ toString: 1, valueOf: 1 }] }));
add("required: an object with an own valueOf only", ok0({ extensionsRequired: [{ valueOf: 1 }] }));
add("required: an object with an own valueOf null", ok0({ extensionsRequired: [{ valueOf: null, a: [1] }] }));
add("required: an object with a proto key holding toString", glb(`{"extensionsUsed":["VRMC_vrm"],"extensions":{"VRMC_vrm":{}},"extensionsRequired":[{"__proto__":{"toString":1}}]}`));
add("required: an array holding an object with toString", ok0({ extensionsRequired: [[{ toString: 1 }]] }));
add("required: an array holding a number then toString", ok0({ extensionsRequired: [[1, { toString: 1 }]] }));
add("required: an array nested deeper with toString", ok0({ extensionsRequired: [[[null, [{ toString: true }]]]] }));
add("required: an array of nulls and an object with toString", ok0({ extensionsRequired: [[null, null, { toString: 0 }]] }));
add("required: an array holding an object with valueOf", ok0({ extensionsRequired: [[null, { valueOf: 1 }]] }));
add("required: a toString object after a supported name", ok0({ extensionsRequired: ["VRMC_vrm", { toString: 1 }] }));
add("required: an unsupported name before a toString object", ok0({ extensionsRequired: ["Foo", { toString: 1 }] }));
add("required: a number first", ok0({ extensionsRequired: [3, "Foo"] }));
add("required: the first unsupported wins", ok0({ extensionsRequired: ["VRMC_vrm", "A", "B"] }));
add("required: before the undecodable", ok0({ extensionsUsed: ["VRMC_vrm", "KHR_draco_mesh_compression"], extensionsRequired: ["Zed"] }));
add("undecodable: draco", ok0({ extensionsUsed: ["VRMC_vrm", "KHR_draco_mesh_compression"] }));
add("undecodable: basisu", ok0({ extensionsUsed: ["VRMC_vrm", "KHR_texture_basisu"] }));
add("undecodable: meshopt", ok0({ extensionsUsed: ["VRMC_vrm", "EXT_meshopt_compression"] }));
add("undecodable: the first listed wins", ok0({ extensionsUsed: ["VRMC_vrm", "EXT_meshopt_compression", "KHR_draco_mesh_compression"] }));
add("undecodable: also required", ok0({ extensionsUsed: ["VRMC_vrm", "KHR_draco_mesh_compression"], extensionsRequired: ["KHR_draco_mesh_compression"] }));
add("uri: a buffer file", ok0({ buffers: [{ uri: "model.bin", byteLength: 1 }] }));
add("uri: an image file", ok0({ images: [{ uri: "a.png" }] }));
add("uri: a later buffer", ok0({ buffers: [{ uri: "data:x" }, { uri: "x.bin" }] }));
add("uri: the buffer wins over the image", ok0({ buffers: [{ uri: "x.bin" }], images: [{ uri: "y.png" }] }));
add("uri: upper-case data", ok0({ buffers: [{ uri: "DATA:x" }] }));
add("uri: empty", ok0({ buffers: [{ uri: "" }] }));
add("uri: a number", ok0({ buffers: [{ uri: 5 }] }));
add("uri: null", ok0({ images: [{ uri: null }] }));
add("uri: a url", ok0({ images: [{ uri: "https://example.com/a.png" }] }));
add("uri: undecodable and uri together", ok0({ extensionsUsed: ["VRMC_vrm", "EXT_meshopt_compression"], buffers: [{ uri: "x.bin" }] }));

// ---- refused containers
const good = JSON.stringify(V1({}));
add("an empty file", Buffer.alloc(0));
add("three bytes", Buffer.from("glT"));
add("only the magic", Buffer.from("glTF"));
add("eleven bytes", glb(good).subarray(0, 11));
add("a header and nothing more", glb(good).subarray(0, 12));
add("nineteen bytes", glb(good).subarray(0, 19));
add("a wrong magic", glb(good, { magic: "GLTF" }));
add("a wrong magic in a short file", Buffer.from("XXXX\u0002\u0000\u0000\u0000\u0000\u0000\u0000\u0000"));
add("a wrong magic in a longer file", Buffer.concat([Buffer.from("PNG\r"), Buffer.alloc(40)]));
add("version 1", glb(good, { version: 1 }));
add("version 3", glb(good, { version: 3 }));
add("version 0", glb(good, { version: 0 }));
add("version over 2^31", glb(good, { version: 0x80000002 }));
add("the first chunk is BIN", glb(good, { chunkType: 0x004e4942 }));
add("the first chunk has another type", glb(good, { chunkType: 0x12345678 }));
add("a JSON chunk of exactly 16 MiB declared in a short file", glb(good, { jsonLen: 16 * 1024 * 1024 }));
add("a JSON chunk of 16 MiB and one byte", glb(good, { jsonLen: 16 * 1024 * 1024 + 1 }));
add("a JSON chunk of 2^32 - 1", glb(good, { jsonLen: 0xffffffff }));
add("a JSON chunk longer than the file", glb(good, { jsonLen: good.length + 400 }));
add("a JSON chunk longer by one", glb(good, { jsonLen: good.length + 4 + 1 }));
add("a file cut inside its JSON chunk", glb(good).subarray(0, 20 + 30));
add("a file cut one byte short of its JSON chunk", glb(good).subarray(0, 20 + Math.ceil(good.length / 4) * 4 - 1));
add("a JSON chunk shorter than its JSON", glb(good, { jsonLen: 40 }));
add("an empty JSON chunk", glb("", { jsonLen: 0 }));
add("a JSON chunk of spaces", glb("    "));
add("a JSON chunk that is not JSON", glb("not json"));
add("a JSON chunk with a trailing comma", glb(`{"a":1,}`));
add("a JSON chunk with a trailing word", glb(`{"extensionsUsed":["VRMC_vrm"],"extensions":{"VRMC_vrm":{}}} x`));
add("a JSON chunk with a byte order mark", glb(Buffer.concat([Buffer.from([0xef, 0xbb, 0xbf]), Buffer.from(good)])));
add("a JSON chunk with a NUL", glb(Buffer.concat([Buffer.from(good), Buffer.from([0, 0, 0, 0])])));
add("a JSON chunk with single quotes", glb(`{'a':1}`));
add("a JSON chunk with an unquoted key", glb(`{a:1}`));
add("a JSON chunk with a raw newline in a string", glb(`{"a":"x\ny"}`));
add("a JSON chunk with a lone high escape ok but a bad escape", glb(`{"a":"\\x"}`));
add("a JSON chunk with a leading zero", glb(`{"a":01}`));
add("a JSON chunk with NaN", glb(`{"a":NaN}`));
add("a JSON chunk with a comment", glb(`{"a":1}/**/`));
add("a JSON chunk that is an array", glb("[]"));
add("a JSON chunk that is a number", glb("12"));
add("a JSON chunk that is null", glb("null"));
add("a JSON chunk that is a string", glb(`"x"`));
add("a JSON chunk that is true", glb("true"));
add("a JSON chunk that is an object without VRM", glb("{}"));
add("a JSON chunk with invalid UTF-8 outside a string", glb(Buffer.concat([Buffer.from("{"), Buffer.from([0xff]), Buffer.from(`"a":1}`)])));
add("a JSON chunk with invalid UTF-8 in a key", glb(Buffer.concat([Buffer.from(`{"extensionsUsed":["VRMC_vrm"],"extensions":{"VRMC_vrm":{"expressions":{"custom":{"a`), Buffer.from([0xff, 0xfe]), Buffer.from(`":{}}}}}}`)])));
add("a JSON chunk of a valid head cut inside an escape", glb(`{"a":"\\u12`));
add("a JSON chunk with a unicode line separator in a string", glb(`{"extensionsUsed":["VRMC_vrm"],"extensions":{"VRMC_vrm":{"meta":{"name":"a\u2028b"}}}}`));
add("a head with trailing garbage after the chunk", Buffer.concat([glb(good), Buffer.from("garbage after the file")]));
add("a head with the BIN chunk missing but a total", glb(good, { total: 100000 }));

/** The store's entries for the cases, listed from a temporary folder: the entry a file holding the bytes gets. */
async function listed(): Promise<Map<string, unknown>> {
  const dir = mkdtempSync(join(tmpdir(), "models-golden-"));
  try {
    const names = cases.map((c, i) => [c.name, `c${String(i).padStart(4, "0")}.vrm`] as const);
    cases.forEach((c, i) => writeFileSync(join(dir, names[i]![1]), c.bytes));
    const entries = await new ModelStore(dir).stored();
    const by = new Map(entries.map((e) => [e.name, e]));
    return new Map(names.map(([name, file]) => {
      const e = by.get(file);
      return [name, e === undefined ? null : e.error !== undefined ? { error: e.error } : { meta: e.meta }];
    }));
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

const NAMES = [
  "Aiko.vrm", "aiko.VRM", "a.VrM", "x.vrm.vrm", "x.vrm.VRM", "x.vrm ", ".vrm", ".VRM", "vrm", "", "/", "\\", "a/", "a\\", "dir/Hana.vrm", "C:\\models\\Hana.vrm", "..\\..\\x.vrm", "a/b\\c/d.vrm",
  "a b.vrm", "a  b", " lead", "   x", "-x", "_x", ".x", "..x", "-._x", "1-x", "x-", "x_", "x.", "x..vrm", "a.b.vrm",
  "é.vrm", "e\u0301.vrm", "xe\u0301", "xé", "\u00c5ngstr\u00f6m.vrm", "A\u030a.vrm", "\u212b.vrm", "a\u212b", "\u1100\u1161.vrm", "a\u1100\u1161", "a\u1100\u1161\u11a8b", "\u0041\u0301\u0302", "ᄀ", "\u01c6", "\ufb01", "x\u2460y",
  `${emoji}.vrm`, `${emoji}smile.vrm`, `a${emoji}b.vrm`, `a${emoji}${emoji}b`, `${emoji}${emoji}${emoji}x`, `a${emoji}`, "日本語.vrm", "日本語a", "a日本語", "ab日c", "ñ", "n\u0303", "\u00df", "ǅ",
  "x\u0000y", "x\ty", "x\ny.vrm", "a:b*c?d|e<f>g\"h", "a'b", "a~b", "a+b=c", "100%", "a%20b", "a@b#c$d",
  "a".repeat(75), "a".repeat(76), "a".repeat(77), "a".repeat(100), `${"a".repeat(76)}.vrm`, `${"a".repeat(80)}.vrm`, `${"a".repeat(75)}${emoji}`, `${"a".repeat(74)}${emoji}b`, `${"a".repeat(75)}é`, `${"a".repeat(76)}é`, "é".repeat(100), `b${"é".repeat(100)}`, `x${emoji.repeat(50)}`,
  `${"/".repeat(5)}name`, "a/b/", "a/b//", "path/to/.vrm", "path/to/ .vrm", "path/to/x .vrm",
  "model", "Model.vrm", "MODEL.VRM", "\u00a0x", "x\u00a0y", "\u3000x", "x\ufeffy", "\ufeffx", "x\u200by",
  "\u0301x", "\u0301\u0301e", "e\u0301\u0301", "ǹ", "n\u0300", "\u1e9b\u0323", "\u2126", "a\u2126b", "\ufa6c", "\ud7a3", "\ud7a3\u11a8",
];

export async function generate(): Promise<Record<string, string>> {
  const entries = await listed();
  const heads = cases.map((c) => {
    // `judgeHead` throws where `String(entry)` does (a TypeError); the listing gives such a file `the file cannot be read (unknown error)`.
    let v: HeadVerdict | { throws: true };
    try { v = judgeHead(c.bytes); } catch { v = { throws: true }; }
    const head = "throws" in v ? { throws: true } : "need" in v ? { need: v.need } : "error" in v ? { error: v.error } : { ok: true, total: v.total, meta: v.meta };
    return { name: c.name, hex: c.bytes.toString("hex"), head, listed: entries.get(c.name) ?? null, ...(c.deep ? { deep: true } : {}) };
  });
  const names = NAMES.map((input) => ({ input, output: derivedName(input) }));
  const lines = [
    "{",
    '"heads": [',
    heads.map((h) => JSON.stringify(h)).join(",\n"),
    "],",
    '"names": [',
    names.map((n) => JSON.stringify(n)).join(",\n"),
    "]",
    "}",
    "",
  ];
  return { "models-cases.json": lines.join("\n") };
}

if (process.argv[1] !== undefined && fileURLToPath(import.meta.url) === process.argv[1]) {
  for (const [name, text] of Object.entries(await generate())) writeFileSync(join(here, name), text);
}
