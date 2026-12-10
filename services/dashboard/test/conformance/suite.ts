/**
 * One `describe` block per server kind over a server started for it (dashboard-server DSRV-PAR-002): `define` is called once for
 * each kind with the same options, so every case is asserted on the Node server and on the Rust server alike.
 */
import { after, before, describe } from "node:test";
import { basename, dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { COHOST_NAME, KINDS, SELECTION, startServer, type Kind, type Server, type StartOptions } from "./daemon.js";
import { Recorder, blessWhenPassed, knownSources, referenceFor, type Source } from "./recorded.js";
import { REDIS, clean, tellSkipped } from "./redis.js";

/** `redis`: the cases need the Redis of `COHOST_CONFORMANCE_REDIS_URL`; they are skipped, with one message, without it. */
export type SuiteOptions = StartOptions & {
  redis?: undefined;
  needsRedis?: true;
  /** Runs with the Redis cases' `kind` just before the suite deletes the two streams that precede that kind's run (DSRV-PAR-009). */
  beforeClean?: (kind: Kind) => Promise<void>;
  /** Runs just after the suite has deleted the two streams that follow that kind's run (DSRV-PAR-009). */
  afterClean?: (kind: Kind) => Promise<void>;
};

export function conformance(title: string, options: SuiteOptions, define: (server: () => Server, kind: Kind) => void): void {
  const { needsRedis, beforeClean, afterClean, ...start } = options;
  record(); // registers the file's end-of-run checks here, at the top level of the test file, not inside a case
  for (const kind of KINDS) {
    if (needsRedis && "skip" in REDIS) {
      tellSkipped();
      describe(`${title} [${kind}]`, { skip: REDIS.skip }, () => {});
      continue;
    }
    describe(`${title} [${kind}]`, () => {
      let server: Server | undefined;
      // The two event streams and the upload keys the run's requests made are deleted before a server that uses the suite's Redis starts and after it has
      // stopped; the cases that publish avatar frames create the frame stream and delete it themselves (`dropFrames`).
      before(async () => {
        if (needsRedis) {
          await beforeClean?.(kind);
          await clean();
        }
        server = await startServer(kind, needsRedis && "url" in REDIS ? { ...start, redis: REDIS.url } : start);
      });
      after(async () => {
        await server?.stop();
        if (needsRedis) {
          await clean();
          await afterClean?.(kind);
        }
      });
      define(() => {
        if (!server) throw new Error("the server did not start");
        return server;
      }, kind);
    });
  }
}

/** A case option that leaves `kind`'s run of the case failing-but-not-fatal, with the difference named (`todo`). */
export const todoFor = (kind: Kind, only: Kind, why: string): { todo: string | false } => ({ todo: kind === only ? why : false });

/** The files of recorded answers, beside the suite. */
export const RECORDED = join(dirname(fileURLToPath(import.meta.url)), "recorded");

/** The sources a body may be recorded as a token of: the page under the two names the suite's servers hold (the one it gives them, and the default). */
const sources = (): Source[] => (known ??= knownSources({ "the suite's co-host name": COHOST_NAME, "the default name": "cohost" }));
let known: Source[] | undefined;
/** The token of the source `text` equals byte for byte, if any (see `recorded.ts`). */
export const referenceOf = (text: string): string | undefined => referenceFor(text, sources());

let recorder: Recorder | undefined;
/**
 * This test file's record: `recorded/<file>.json` for the `<file>.test.ts` this process runs (the test runner starts one process for each
 * file). It is finished once the file's last case has run: a key of the file that no case recorded (with both servers) or read (the binary alone) fails the
 * run, and a blessing run writes the file, unless a case failed.
 */
// @spec DSRV-PAR-012, DSRV-PAR-013, DSRV-PAR-020
export function record(): Recorder {
  if (recorder) return recorder;
  const entry = process.argv[1];
  if (entry === undefined || !entry.endsWith(".test.ts")) throw new Error(`the recorded answers belong to a test file: this process runs ${String(entry)}`);
  const r = new Recorder({ file: join(RECORDED, `${basename(entry, ".test.ts")}.json`), mode: SELECTION.mode, bless: SELECTION.bless, sources: sources() });
  recorder = r;
  after(() => {
    const stale = r.stale();
    if (stale.length > 0) throw new Error(`${stale.length} key(s) of the recorded file were recorded by no case (run the suite with COHOST_BLESS_CONFORMANCE=1 to drop them): ${JSON.stringify(stale.slice(0, 10))}`);
  });
  process.on("exit", (code) => { blessWhenPassed(r, code); });
  return r;
}

/**
 * Holds the Rust server to what the Node server gave for the same case (DSRV-PAR-010 to DSRV-PAR-014): the Node run records `value` under
 * `key` and holds it to the recorded file; the Rust run compares it, deeply and strictly, with the Node run's value, or with the file's
 * when the binary runs alone. A key with no value fails, so the comparison is never silently skipped.
 */
// @spec DSRV-PAR-010, DSRV-PAR-011, DSRV-PAR-014
export function sameAsNode(kind: Kind, key: string, value: unknown): void {
  record().same(kind, key, value);
}

/** What the Node server gave under `key` (the recorded value when the binary runs alone): throws when nothing was recorded. */
export const nodeGave = (key: string): unknown => record().node(key);
