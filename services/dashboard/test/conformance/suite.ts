/**
 * One `describe` block per server kind over a server started for it (dashboard-server DSRV-PAR-002): `define` is called once for
 * each kind with the same options, so every case is asserted on the Node server and on the Rust server alike.
 */
import { after, before, describe } from "node:test";
import { KINDS, startServer, type Kind, type Server, type StartOptions } from "./daemon.js";

export function conformance(title: string, options: StartOptions, define: (server: () => Server, kind: Kind) => void): void {
  for (const kind of KINDS) {
    describe(`${title} [${kind}]`, () => {
      let server: Server | undefined;
      before(async () => { server = await startServer(kind, options); });
      after(async () => { await server?.stop(); });
      define(() => {
        if (!server) throw new Error("the server did not start");
        return server;
      }, kind);
    });
  }
}

/** A case option that leaves `kind`'s run of the case failing-but-not-fatal, with the difference named (`todo`). */
export const todoFor = (kind: Kind, only: Kind, why: string): { todo: string | false } => ({ todo: kind === only ? why : false });
