/**
 * One `describe` block per server kind over a server started for it (dashboard-server DSRV-PAR-002): `define` is called once for
 * each kind with the same options, so every case is asserted on the Node server and on the Rust server alike.
 */
import assert from "node:assert/strict";
import { after, before, describe } from "node:test";
import { KINDS, startServer, type Kind, type Server, type StartOptions } from "./daemon.js";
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

const nodeSaw = new Map<string, unknown>();
/**
 * Holds the Rust server to what the Node server gave for the same case: the Node suite runs first, so `value` is recorded under `key`
 * for the kind `node` and compared, deeply and strictly, for `rust`. A case whose Node run did not record its key fails the Rust run, so
 * the comparison is never silently skipped.
 */
export function sameAsNode(kind: Kind, key: string, value: unknown): void {
  if (kind === "node") { nodeSaw.set(key, value); return; }
  if (!nodeSaw.has(key)) throw new Error(`the Node server recorded nothing under ${JSON.stringify(key)}`);
  assert.deepEqual(value, nodeSaw.get(key), `the Rust server differs from the Node server on ${key}`);
}
