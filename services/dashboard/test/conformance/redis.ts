/**
 * The Redis the conformance suite's feed cases use (dashboard-server DSRV-PAR-002, DSRV-PAR-006 to DSRV-PAR-009): the server that
 * `COHOST_CONFORMANCE_REDIS_URL` names, and no other. The suite never reads `REDIS_URL`, so it can never reach the Redis that
 * the owner's live stack or `mise run test` uses; and it uses the URL only when it names a logical database other than 0, which
 * keeps its streams apart from that default database's, and only for the two streams, and the upload keys its own requests made, that it deletes when a run begins and ends.
 *
 * When the variable is unset, names no database, or names a Redis that cannot be reached, the cases that need Redis are skipped
 * with one message that says why, and the rest of the suite runs as before.
 */
import { connect } from "node:net";

export type Redis = { url: string } | { skip: string };

/** The streams the two servers write under the default key prefix: what a run creates, and all that it deletes. */
export const STREAMS = ["cohost:events", "cohost:health"] as const;

/** One command as the RESP protocol writes it. */
const command = (...args: string[]): string => `*${args.length}\r\n${args.map((a) => `$${Buffer.byteLength(a)}\r\n${a}\r\n`).join("")}`;

interface Parsed { value: unknown; rest: Buffer }

/** One reply from the front of `buf`, or undefined when it is not whole yet. */
function parseReply(buf: Buffer): Parsed | undefined {
  const eol = buf.indexOf("\r\n");
  if (eol < 0) return undefined;
  const kind = String.fromCharCode(buf[0]!);
  const line = buf.subarray(1, eol).toString("utf8");
  const after = buf.subarray(eol + 2);
  if (kind === "+") return { value: line, rest: after };
  if (kind === "-") return { value: new Error(line), rest: after };
  if (kind === ":") return { value: Number(line), rest: after };
  if (kind === "$") {
    const n = Number(line);
    if (n < 0) return { value: null, rest: after };
    if (after.length < n + 2) return undefined;
    return { value: after.subarray(0, n).toString("utf8"), rest: after.subarray(n + 2) };
  }
  if (kind === "*") {
    let rest = after;
    const items: unknown[] = [];
    for (let i = 0; i < Number(line); i++) {
      const item = parseReply(rest);
      if (!item) return undefined;
      items.push(item.value);
      rest = item.rest;
    }
    return { value: items, rest };
  }
  throw new Error(`unknown RESP reply ${JSON.stringify(buf.toString("utf8", 0, 20))}`);
}

/** Runs `commands` in order on a new connection to the Redis `url` names, after its `AUTH` and `SELECT`, and returns the last reply. */
export async function redisRun(url: string, ...commands: string[][]): Promise<unknown> {
  const u = new URL(url);
  const db = u.pathname.replace(/^\//, "");
  const setup: string[][] = [];
  if (u.password) setup.push(u.username ? ["AUTH", decodeURIComponent(u.username), decodeURIComponent(u.password)] : ["AUTH", decodeURIComponent(u.password)]);
  if (db !== "") setup.push(["SELECT", db]);
  const all = [...setup, ...commands];
  return new Promise((resolve, reject) => {
    const s = connect(Number(u.port || 6379), u.hostname.replace(/^\[|\]$/g, ""), () => s.write(all.map((c) => command(...c)).join("")));
    const timer = setTimeout(() => { s.destroy(); reject(new Error("Redis did not answer within 5 s")); }, 5000);
    let buf: Buffer = Buffer.alloc(0);
    const replies: unknown[] = [];
    s.on("data", (d: Buffer) => {
      buf = Buffer.concat([buf, d]);
      for (;;) {
        const p = parseReply(buf);
        if (!p) break;
        replies.push(p.value);
        buf = Buffer.from(p.rest);
      }
      if (replies.length === all.length) {
        clearTimeout(timer);
        s.destroy();
        const failed = replies.find((r) => r instanceof Error);
        if (failed) reject(failed); else resolve(replies.at(-1));
      }
    });
    s.on("error", (e) => { clearTimeout(timer); reject(e); });
  });
}

async function probe(): Promise<Redis> {
  const url = process.env.COHOST_CONFORMANCE_REDIS_URL;
  if (!url) return { skip: "COHOST_CONFORMANCE_REDIS_URL is not set" };
  let db: string;
  try { db = new URL(url).pathname.replace(/^\//, ""); } catch { return { skip: "COHOST_CONFORMANCE_REDIS_URL is not a URL" }; }
  if (!/^[1-9][0-9]*$/.test(db)) return { skip: "COHOST_CONFORMANCE_REDIS_URL must name a logical database other than 0 (for example redis://127.0.0.1:6379/5), so the suite's streams stay apart from the default database's" };
  try {
    const pong = await redisRun(url, ["PING"]);
    return pong === "PONG" ? { url } : { skip: `COHOST_CONFORMANCE_REDIS_URL answered ${JSON.stringify(pong)} to PING` };
  } catch (e) {
    return { skip: `COHOST_CONFORMANCE_REDIS_URL cannot be reached: ${String(e)}` };
  }
}

export const REDIS: Redis = await probe();

let told = false;
/** Says once, on standard error, why the cases that need Redis are skipped. */
export function tellSkipped(): void {
  if (told || !("skip" in REDIS)) return;
  told = true;
  console.warn(`conformance: skipping the cases that need a Redis: ${REDIS.skip}`);
}

/** The avatar-frame stream under the default key prefix (BUS-AVF-001): created by the cases that publish a frame, which delete it themselves. */
export const AVATAR_FRAMES = "cohost:avatar.frames";

/** Appends an entry to the avatar-frame stream with exactly the fields given (name, value, name, value, ...), as a producer or a faulty one writes it. */
export async function xaddFrame(...fields: string[]): Promise<void> {
  if (!("url" in REDIS)) throw new Error("no Redis");
  await redisRun(REDIS.url, ["XADD", AVATAR_FRAMES, "*", ...fields]);
}

/** Appends `frames` to the avatar-frame stream in order on one connection, as `Bus.publishAvatarFrame` writes them (`ts`, then `data`). */
export async function publishFrames(...frames: string[]): Promise<void> {
  if (!("url" in REDIS)) throw new Error("no Redis");
  await redisRun(REDIS.url, ...frames.map((f) => ["XADD", AVATAR_FRAMES, "*", "ts", String(Date.now()), "data", f]));
}

/** Deletes the avatar-frame stream of the suite's Redis. */
export async function dropFrames(): Promise<void> {
  if (!("url" in REDIS)) return;
  await redisRun(REDIS.url, ["DEL", AVATAR_FRAMES]);
}

/** The key under which a server stores the upload `id` (BUS-UPL-001, DSRV-PAR-009). */
export const uploadKey = (id: string): string => `cohost:upload:${id}`;

const madeUploads = new Set<string>();
/** Records that a request of the run caused the upload `id` to be stored, so that the next `clean` deletes its key and no other. */
export function made(id: string): void { madeUploads.add(uploadKey(id)); }

/** Deletes the two streams a run's servers create and the upload keys the run's requests made (`made`), in the suite's own database. */
export async function clean(): Promise<void> {
  if (!("url" in REDIS)) return;
  const keys = [...STREAMS, ...madeUploads];
  madeUploads.clear();
  await redisRun(REDIS.url, ["DEL", ...keys]);
}

/** Appends an entry to `stream` as `Bus` writes it. */
export async function xadd(stream: (typeof STREAMS)[number], type: string, source: string, data: unknown, ts = Date.now()): Promise<void> {
  if (!("url" in REDIS)) throw new Error("no Redis");
  await redisRun(REDIS.url, ["XADD", stream, "*", "type", type, "ts", String(ts), "source", source, "data", JSON.stringify(data)]);
}
