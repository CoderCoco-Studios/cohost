/**
 * One `describe` block per server kind over a server started for it (dashboard-server DSRV-PAR-002): `define` is called once for
 * each kind with the same options, so every case is asserted on the Node server and on the Rust server alike.
 */
import { after, before, describe } from "node:test";
import { KINDS, startServer, type Kind, type Server, type StartOptions } from "./daemon.js";
import { REDIS, clean, tellSkipped } from "./redis.js";

/** `redis`: the cases need the Redis of `COHOST_CONFORMANCE_REDIS_URL`; they are skipped, with one message, without it. */
export type SuiteOptions = StartOptions & { redis?: undefined; needsRedis?: true };

export function conformance(title: string, options: SuiteOptions, define: (server: () => Server, kind: Kind) => void): void {
  const { needsRedis, ...start } = options;
  for (const kind of KINDS) {
    if (needsRedis && "skip" in REDIS) {
      tellSkipped();
      describe(`${title} [${kind}]`, { skip: REDIS.skip }, () => {});
      continue;
    }
    describe(`${title} [${kind}]`, () => {
      let server: Server | undefined;
      // The two streams are deleted before a server that uses the suite's Redis starts and after it has stopped: they are all it creates.
      before(async () => {
        if (needsRedis) await clean();
        server = await startServer(kind, needsRedis && "url" in REDIS ? { ...start, redis: REDIS.url } : start);
      });
      after(async () => { await server?.stop(); if (needsRedis) await clean(); });
      define(() => {
        if (!server) throw new Error("the server did not start");
        return server;
      }, kind);
    });
  }
}

/** A case option that leaves `kind`'s run of the case failing-but-not-fatal, with the difference named (`todo`). */
export const todoFor = (kind: Kind, only: Kind, why: string): { todo: string | false } => ({ todo: kind === only ? why : false });
