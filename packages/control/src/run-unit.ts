#!/usr/bin/env node
/**
 * The unit runner (settings-store STORE-DLV-007): `node packages/control/dist/run-unit.js <unit> [entry]`. How a host-run
 * service starts in the dev loop (`mise run dev:<service>`, and nothing else): it opens the settings store the app set up,
 * writes the unit's projection, starts `node <entry> --config-dir <the projection directory>` with the service directory as
 * working directory and, when the unit gets a credentials message, `COHOST_CREDENTIALS_FD=3` and a pipe on descriptor 3
 * that carries the message and is then closed. It forwards SIGINT and SIGTERM and exits with the child's status. It applies no
 * personality outbox: the app alone does (STORE-OUT-002). It sets nothing up: with no store, or a store with no control token,
 * it creates nothing and says that cohost is set up in the app.
 */
import { spawn as nodeSpawn, type ChildProcess, type SpawnOptions } from "node:child_process";
import { join, resolve } from "node:path";
import { dataDir, findWorkspaceRoot, setLoggingSource, unitSettings } from "@cohost/config";
import {
  controlTokenRefusal, credentialsMessage, messageText, openStore, parseVerifier, peekStore, projectionDir, storeFile, writeProjections,
  type Store, type StoreOptions,
} from "@cohost/store";
import { existsSync } from "node:fs";

export interface RunUnitOptions {
  /** The workspace root (default: found from the working directory). */
  root?: string;
  /** The environment the child starts from (default `process.env`). */
  env?: NodeJS.ProcessEnv;
  /** How the store is opened (tests: a sandbox). */
  store?: StoreOptions;
  spawn?: (cmd: string, args: string[], opts: SpawnOptions) => ChildProcess;
  /** Where a line for the owner goes (default standard error). */
  err?: (line: string) => void;
  /** Signal forwarding; the process's own by default. */
  onSignal?: (signal: NodeJS.Signals, fn: () => void) => void;
}

/** What the runner says when there is no store, or no control token in it: setting cohost up is the app's. */
export const NOT_SET_UP = "cohost is not set up yet: it is set up in the app. Start the app, finish its setup, then run this again";

export const RUN_UNIT_USAGE = "usage: node packages/control/dist/run-unit.js <unit> [entry]";

/**
 * Runs `unit`'s `entry` (default `services/<unit>/dist/index.js`) as STORE-DLV-007 says. Resolves with the exit status: the
 * child's, 1 when cohost is not set up or the store, the projection or the start fails (one line naming the reason, never a value),
 * 2 for usage.
 */
// @spec STORE-DLV-007, STORE-DLV-001, STORE-OUT-002, STORE-PKG-003, DEPLOY-TOOL-014
export async function runUnit(argv: readonly string[], o: RunUnitOptions = {}): Promise<number> {
  const err = o.err ?? ((l: string) => { process.stderr.write(`${l}\n`); });
  const [unit, entryArg, ...rest] = argv;
  const def = unit === undefined ? undefined : unitSettings(unit);
  if (unit === undefined || rest.length > 0) { err(RUN_UNIT_USAGE); return 2; }
  if (def === undefined || (def.config.length === 0 && def.documents.length === 0)) { err(`run-unit: ${unit} is not a unit that runs on the host`); return 2; }
  const root = o.root ?? findWorkspaceRoot() ?? process.cwd();
  const env = o.env ?? process.env;
  const refusal = controlTokenRefusal(env);
  if (refusal) { err(`run-unit: ${refusal}`); return 1; }
  const entry = resolve(root, entryArg ?? join("services", unit, "dist", "index.js"));

  // The runner creates no store and no key: a missing store, or one the app's setup has not given a control token, is the app's to
  // set up. A store that exists and cannot be read is the open's to report.
  const data = o.store?.dataDir ?? dataDir();
  if (!existsSync(storeFile(data))) { err(`run-unit: ${NOT_SET_UP}`); return 1; }
  let peek: ReturnType<typeof peekStore>;
  try { peek = peekStore({ dataDir: data }); } catch { peek = undefined; }
  if (peek !== undefined && parseVerifier(peek.verifier) === undefined) { err(`run-unit: ${NOT_SET_UP}`); return 1; }

  let store: Store;
  try {
    store = await openStore({ ...o.store, profile: "other" });
  } catch (e) {
    err(`run-unit: ${(e as Error).message}`);
    return 1;
  }
  if (!store.hasVerifier()) { store.close(); err(`run-unit: ${NOT_SET_UP}`); return 1; }
  setLoggingSource(() => store.sections().logging);
  let message: string | undefined;
  try {
    writeProjections(store, root, [def]);
    const m = credentialsMessage(store, def.id);
    message = m === undefined ? undefined : messageText(m);
  } catch (e) {
    err(`run-unit: the projection of ${unit} could not be written: ${(e as Error).message}`);
    store.close();
    return 1;
  }

  const childEnv: NodeJS.ProcessEnv = { ...env };
  if (message !== undefined) childEnv.COHOST_CREDENTIALS_FD = "3";
  else delete childEnv.COHOST_CREDENTIALS_FD;
  const spawn = o.spawn ?? nodeSpawn;
  const child = spawn(process.execPath, [entry, "--config-dir", projectionDir(root, def.composeName)], {
    cwd: join(root, "services", unit),
    env: childEnv,
    stdio: message !== undefined ? ["inherit", "inherit", "inherit", "pipe"] : "inherit",
  });
  if (message !== undefined) {
    const pipe = child.stdio[3] as NodeJS.WritableStream | null | undefined;
    pipe?.on?.("error", () => { /* the child exited before reading: its status reports it */ });
    pipe?.end(message);
  }
  const onSignal = o.onSignal ?? ((s: NodeJS.Signals, fn: () => void) => { process.on(s, fn); });
  for (const s of ["SIGINT", "SIGTERM"] as const) onSignal(s, () => { child.kill(s); });
  const status = await new Promise<number>((done) => {
    child.on("error", (e) => { err(`run-unit: cannot start ${entry}: ${e.message}`); done(1); });
    child.on("exit", (code, signal) => { done(code ?? (signal ? 128 + (signalNumber(signal) ?? 0) : 1)); });
  });

  store.close();
  return status;
}

const SIGNALS: Readonly<Record<string, number>> = { SIGHUP: 1, SIGINT: 2, SIGQUIT: 3, SIGKILL: 9, SIGTERM: 15 };
const signalNumber = (s: string): number | undefined => SIGNALS[s];

if (process.argv[1]?.endsWith("run-unit.js")) {
  runUnit(process.argv.slice(2)).then((code) => { process.exitCode = code; }, (e: unknown) => { process.stderr.write(`run-unit: ${(e as Error).message}\n`); process.exitCode = 1; });
}
