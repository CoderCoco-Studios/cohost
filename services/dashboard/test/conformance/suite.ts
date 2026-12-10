/**
 * One `describe` block over a server started for it (dashboard-server DSRV-PAR-002): `define` is called once, so every case is asserted
 * on the binary.
 */
import { after, before, describe } from "node:test";
import { basename, dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { COHOST_NAME, SELECTION, startServer, type Server, type StartOptions } from "./daemon.js";
import { Recorder, blessWhenPassed, knownSources, referenceFor, type Source } from "./recorded.js";
import { REDIS, clean, tellSkipped } from "./redis.js";

/** `redis`: the cases need the Redis of `COHOST_CONFORMANCE_REDIS_URL`; they are skipped, with one message, without it. */
export type SuiteOptions = StartOptions & {
  redis?: undefined;
  needsRedis?: true;
  /** Runs just before the suite deletes the two streams that precede the run (DSRV-PAR-009). */
  beforeClean?: () => Promise<void>;
  /** Runs just after the suite has deleted the two streams that follow the run (DSRV-PAR-009). */
  afterClean?: () => Promise<void>;
};

export function conformance(title: string, options: SuiteOptions, define: (server: () => Server) => void): void {
  const { needsRedis, beforeClean, afterClean, ...start } = options;
  record(); // registers the file's end-of-run checks here, at the top level of the test file, not inside a case
  if (needsRedis && "skip" in REDIS) {
    tellSkipped();
    describe(title, { skip: REDIS.skip }, () => {});
    return;
  }
  describe(title, () => {
    let server: Server | undefined;
    // The two event streams and the upload keys the run's requests made are deleted before a server that uses the suite's Redis starts and after it has
    // stopped; the cases that publish avatar frames create the frame stream and delete it themselves (`dropFrames`).
    before(async () => {
      if (needsRedis) {
        await beforeClean?.();
        await clean();
      }
      server = await startServer(needsRedis && "url" in REDIS ? { ...start, redis: REDIS.url } : start);
    });
    after(async () => {
      await server?.stop();
      if (needsRedis) {
        await clean();
        await afterClean?.();
      }
    });
    define(() => {
      if (!server) throw new Error("the server did not start");
      return server;
    });
  });
}

/** The files of recorded answers, beside the suite. */
export const RECORDED = join(dirname(fileURLToPath(import.meta.url)), "recorded");

/** The sources a body may be recorded as a token of: the page under the two names the suite's server can hold (the one it gives it, and the default). */
const sources = (): Source[] => (known ??= knownSources({ "the suite's co-host name": COHOST_NAME, "the default name": "cohost" }));
let known: Source[] | undefined;
/** The token of the source `text` equals byte for byte, if any (see `recorded.ts`). */
export const referenceOf = (text: string): string | undefined => referenceFor(text, sources());

let recorder: Recorder | undefined;
/**
 * This test file's record: `recorded/<file>.json` for the `<file>.test.ts` this process runs (the test runner starts one process for each
 * file). It is finished once the file's last case has run: a key of the file that no case read fails the run, and a blessing run writes
 * the file from the binary's answers, unless a case failed.
 */
// @spec DSRV-PAR-013, DSRV-PAR-020, DSRV-PAR-023
export function record(): Recorder {
  if (recorder) return recorder;
  const entry = process.argv[1];
  if (entry === undefined || !entry.endsWith(".test.ts")) throw new Error(`the recorded answers belong to a test file: this process runs ${String(entry)}`);
  const r = new Recorder({ file: join(RECORDED, `${basename(entry, ".test.ts")}.json`), bless: SELECTION.bless, sources: sources() });
  recorder = r;
  after(() => {
    const stale = r.stale();
    if (stale.length > 0) throw new Error(`${stale.length} key(s) of the recorded file were read by no case (run the suite with COHOST_BLESS_CONFORMANCE=1 to drop them): ${JSON.stringify(stale.slice(0, 10))}`);
  });
  process.on("exit", (code) => { blessWhenPassed(r, code); });
  return r;
}

/**
 * Holds the binary's answer to the recorded one (DSRV-PAR-010, DSRV-PAR-018, DSRV-PAR-019): `value` is compared, deeply and strictly, with the
 * value the recorded file holds under `key`. A key the file lacks fails, so the comparison is never silently skipped. When the suite
 * blesses, the answer is recorded instead and the file is rewritten from it.
 */
// @spec DSRV-PAR-010, DSRV-PAR-018, DSRV-PAR-019, DSRV-PAR-023
export function sameAsRecorded(key: string, value: unknown): void {
  record().same(key, value);
}

/** The value the recorded file holds under `key`: throws when it holds none. Not for a blessing run, which holds no expectation (`blessing`). */
export const recordedAnswer = (key: string): unknown => record().recorded(key);

/** Whether this run rewrites the recorded files from the binary's answers instead of comparing with them. */
export const blessing = (): boolean => SELECTION.bless;
