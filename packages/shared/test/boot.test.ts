import { test } from "node:test";
import assert from "node:assert/strict";
import type { Config } from "@cohost/config";
import { runService, type BootBus, type ServiceContext } from "../src/index.js";

function rig(over: Record<string, unknown> = {}) {
  const order: string[] = [];
  const lines: { level: string; obj: unknown; msg?: string }[] = [];
  const at = (level: string) => (obj: unknown, msg?: string) => { lines.push({ level, obj, msg: typeof obj === "string" ? obj : msg }); };
  const log = { warn: at("warn"), info: at("info"), error: at("error"), debug: at("debug"), fatal: at("fatal") };
  const published: string[] = [];
  let stopped = 0;
  const bus = {
    consumer: "b-1",
    publishHealth: async (d: { state: string }) => { published.push(d.state); return "1"; },
    stop: () => { stopped++; order.push("bus.stop"); },
  };
  const cfg = { marker: "cfg" };
  const exits: number[] = [];
  let shutdown: (() => void | Promise<void>) | undefined;
  const created: string[] = [];
  const env = {
    log: log as never,
    loadConfig: () => { order.push("loadConfig"); return cfg as never; },
    createBus: (service: string) => { order.push("createBus"); created.push(service); return bus as never; },
    onShutdown: (fn: () => void | Promise<void>) => { order.push("onShutdown"); shutdown = fn; },
    exit: (c: number) => { exits.push(c); },
    ...over,
  };
  return { env, order, lines, published, exits, created, cfg, bus, get stopped() { return stopped; }, get shutdown() { return shutdown; } };
}
const health = () => ({ service: "svc", mode: "live", deps: {} });

// @spec SHARED-BOOT-001, SHARED-BOOT-008
test("the bootstrap loads config, creates the bus under the service name, starts the heartbeat, then calls main with the context", async () => {
  const r = rig();
  let ctx: Record<string, unknown> | undefined;
  await runService({
    service: "svc", health: (cfg: Config) => { r.order.push("health"); assert.equal(cfg, r.cfg); return health() as never; },
    main: async (c: ServiceContext<BootBus>) => { r.order.push("main"); ctx = c as never; },
    ...r.env,
  } as never);
  await new Promise((x) => setTimeout(x, 5));
  assert.deepEqual(r.order.filter((o) => o !== "onShutdown"), ["loadConfig", "health", "createBus", "main"]);
  assert.deepEqual(r.created, ["svc"]);
  assert.deepEqual(r.published, ["starting"], "the heartbeat started in `starting`");
  assert.deepEqual(Object.keys(ctx!).toSorted(), ["bus", "cfg", "heartbeat", "log", "onStop"]);
  assert.equal(ctx!.cfg, r.cfg);
  assert.equal(ctx!.bus, r.bus);
  assert.deepEqual(r.exits, []);
  await (ctx!.heartbeat as { stop(): Promise<void> }).stop();
});

// @spec SHARED-BOOT-002
test("a failing config load logs the loader's message, creates no bus or heartbeat and exits 1", async () => {
  const r = rig({ loadConfig: () => { throw new Error("config/config.yaml: llm.model required"); } });
  let ran = false;
  await runService({ service: "svc", health: health as never, main: async () => { ran = true; }, ...r.env } as never);
  assert.deepEqual(r.exits, [1]);
  assert.deepEqual(r.created, []);
  assert.deepEqual(r.published, []);
  assert.equal(ran, false);
  assert.ok(r.lines.some((l) => l.level === "error" && String(l.msg).includes("llm.model required")));
});

// @spec SHARED-BOOT-003
test("a main that throws or rejects is logged as `fatal` and exits 1", async () => {
  for (const main of [async () => { throw new Error("rejected"); }, (() => { throw new Error("threw"); }) as never]) {
    const r = rig();
    await runService({ service: "svc", health: health as never, main, ...r.env } as never);
    assert.deepEqual(r.exits, [1]);
    assert.ok(r.lines.some((l) => l.level === "error" && l.msg === "fatal"));
  }
});

// @spec SHARED-BOOT-004
test("the bootstrap never declares readiness itself", async () => {
  const r = rig();
  await runService({ service: "svc", health: health as never, main: async () => {}, ...r.env } as never);
  await new Promise((x) => setTimeout(x, 20));
  assert.ok(!r.published.includes("ready") && !r.published.includes("degraded"), r.published.join());
});

// @spec SHARED-BOOT-005
test("shutdown runs onStop steps in reverse order, awaited, skipping ones that throw, then stops the bus", async () => {
  const r = rig();
  const ran: string[] = [];
  await runService({
    service: "svc", health: health as never,
    main: async ({ onStop }: ServiceContext<BootBus>) => {
      onStop(() => { ran.push("first"); });
      onStop(async () => { throw new Error("second broke"); });
      onStop(async () => { await new Promise((x) => setTimeout(x, 20)); ran.push("third"); });
    },
    ...r.env,
  } as never);
  await r.shutdown!();
  assert.deepEqual(ran, ["third", "first"]);
  assert.equal(r.stopped, 1);
  assert.equal(r.order.at(-1), "bus.stop");
  assert.ok(r.lines.some((l) => l.level === "error" && String(l.msg).includes("onStop")));
});

// @spec SHARED-BOOT-006
test("steps that do not settle within the limit are abandoned: the bus is stopped and the sequence ends", async () => {
  const r = rig();
  await runService({
    service: "svc", health: health as never, stopTimeoutMs: 50,
    main: async ({ onStop }: ServiceContext<BootBus>) => { onStop(() => new Promise<void>(() => {})); },
    ...r.env,
  } as never);
  const t0 = performance.now();
  await r.shutdown!();
  const took = performance.now() - t0;
  assert.ok(took >= 40 && took < 1000, `took ${took}`);
  assert.equal(r.stopped, 1);
  assert.deepEqual(r.exits, [], "exit(0) is the lifecycle's job, not the bootstrap's");
});

// @spec SHARED-BOOT-007
test("a signal before main resolves runs only the steps registered so far; later registrations never run", async () => {
  const r = rig();
  const ran: string[] = [];
  let release!: () => void;
  const gate = new Promise<void>((x) => { release = x; });
  let late!: (fn: () => void) => void;
  const done = runService({
    service: "svc", health: health as never,
    main: async ({ onStop }: ServiceContext<BootBus>) => { onStop(() => { ran.push("early"); }); late = onStop; await gate; late(() => { ran.push("late"); }); },
    ...r.env,
  } as never);
  await new Promise((x) => setTimeout(x, 5));
  const sd = r.shutdown!();
  release();
  await done;
  await sd;
  late(() => { ran.push("after"); });
  assert.deepEqual(ran, ["early"]);
});

/** A rig for a unit that gets a credentials message (salience declares the LLM credentials), with a scripted receiver. */
function messagedRig(receive: (unit: string, o?: { signal?: AbortSignal }) => Promise<unknown>, loadConfig?: (c: Readonly<Record<string, string>>) => unknown) {
  const r = rig();
  const details: (string | undefined)[] = [];
  r.bus.publishHealth = async (d: { state: string; detail?: string }) => { r.published.push(d.state); details.push(d.detail); return "1"; };
  const loaded: unknown[] = [];
  const env = {
    ...r.env,
    receiveCredentials: async (unit: string, o?: { signal?: AbortSignal }) => { r.order.push("receive"); return receive(unit, o); },
    loadConfig: (c: Readonly<Record<string, string>>) => { r.order.push("loadConfig"); loaded.push(c); return (loadConfig ?? (() => r.cfg))(c) as never; },
  };
  return { ...r, env, details, loaded, get stopped() { return r.stopped; }, get shutdown() { return r.shutdown; } };
}

// @spec SHARED-BOOT-009, SHARED-BOOT-008, STORE-DLV-004
test("a unit that gets a message: bus, heartbeat starting with `waiting for credentials`, the message, then the config with the credentials, then main", async () => {
  const key = Buffer.alloc(32, 7);
  const r = messagedRig(async () => ({ revision: 3, credentials: { "llm.openai.api_key": "k" }, stateKey: key }));
  let ctx: Record<string, unknown> | undefined;
  await runService({
    service: "salience", health: () => { r.order.push("health"); return { ...health(), detail: "standing" } as never; },
    main: async (c: ServiceContext<BootBus>) => { r.order.push("main"); ctx = c as never; },
    ...r.env,
  } as never);
  assert.deepEqual(r.order.filter((o) => o !== "onShutdown"), ["createBus", "receive", "loadConfig", "health", "main"]);
  assert.deepEqual(r.loaded, [{ "llm.openai.api_key": "k" }], "the received credentials reach the loader");
  assert.equal(r.published[0], "starting");
  assert.equal(r.details[0], "waiting for credentials");
  assert.equal(ctx!.stateKey, key);
  await new Promise((x) => setTimeout(x, 1100));
  assert.equal(r.details.at(-1), "standing", "the detail becomes the service's own once the config is loaded");
  await (ctx!.heartbeat as { stop(): Promise<void> }).stop();
});

// @spec SHARED-BOOT-002, SHARED-BOOT-009
test("a unit that gets a message and whose config fails: the heartbeat is stopped and the bus stopped before exit 1; a refused message likewise", async () => {
  const r = messagedRig(async () => ({ revision: 1, credentials: {} }), () => { throw new Error("Invalid settings.json:\n  llm.model: required"); });
  let ran = false;
  await runService({ service: "salience", health: health as never, main: async () => { ran = true; }, ...r.env } as never);
  assert.deepEqual(r.exits, [1]);
  assert.equal(ran, false);
  assert.equal(r.stopped, 1);
  assert.equal(r.published.at(-1), "stopping");
  assert.ok(r.order.indexOf("bus.stop") > r.order.indexOf("loadConfig"));
  assert.ok(r.lines.some((l) => l.level === "error" && String(l.msg).includes("llm.model: required")));

  const refused = messagedRig(async () => { throw new Error("the credentials message on descriptor 3 was refused: the message is not JSON"); });
  await runService({ service: "salience", health: health as never, main: async () => { ran = true; }, ...refused.env } as never);
  assert.deepEqual(refused.exits, [1]);
  assert.equal(refused.stopped, 1);
  assert.equal(ran, false);
  assert.ok(!refused.order.includes("loadConfig"));
});

// @spec SHARED-BOOT-011
test("a shutdown signal while waiting for credentials stops the bus and calls no main and no loader", async () => {
  const r = messagedRig((_u, o) => new Promise((_res, rej) => { o?.signal?.addEventListener("abort", () => rej(o.signal!.reason as Error)); }));
  let ran = false;
  const done = runService({ service: "salience", health: health as never, main: async () => { ran = true; }, ...r.env } as never);
  await new Promise((x) => setTimeout(x, 10));
  assert.equal(r.details[0], "waiting for credentials");
  await r.shutdown!();
  await done;
  assert.equal(ran, false);
  assert.equal(r.stopped, 1);
  assert.ok(!r.order.includes("loadConfig"));
  assert.deepEqual(r.exits, [], "the lifecycle's shutdown sequence exits, not the bootstrap");
});

// @spec SHARED-BOOT-008
test("a replaced loader with no replaced receiver waits for nothing", async () => {
  const r = rig();
  let ran = false;
  await runService({ service: "salience", health: health as never, main: async () => { ran = true; }, ...r.env } as never);
  assert.equal(ran, true);
});

// @spec SHARED-BOOT-008, SHARED-LIFE-007
test("the test-only heartbeatIntervalMs reaches the heartbeat as its intervalMs; without it the heartbeat beats every 5000 ms", async () => {
  const intervals: (number | undefined)[] = [];
  for (const over of [{ heartbeatIntervalMs: 40 }, {}]) {
    const r = rig();
    const bus = { ...r.bus, publishHealth: async (d: { intervalMs?: number }) => { intervals.push(d.intervalMs); return "1"; } };
    await runService({ service: "svc", health: health as never, main: async () => {}, ...r.env, createBus: () => bus as never, ...over } as never);
    await r.shutdown?.();
  }
  assert.deepEqual([intervals[0], intervals.at(-1)], [40, 5000]);
});

// @spec SHARED-BOOT-012
test("a service that is no unit, with no replaced loader, reads no projection and runs main with a configuration of no section", async () => {
  const { mkdtempSync, rmSync } = await import("node:fs");
  const { tmpdir } = await import("node:os");
  const { join } = await import("node:path");
  const empty = mkdtempSync(join(tmpdir(), "boot-no-unit-"));
  const saved = process.env.CONFIG_DIR;
  process.env.CONFIG_DIR = empty; // no settings.json here: a projection read would fail
  try {
    const r = rig({ loadConfig: undefined });
    let seen: { health?: unknown; main?: unknown } = {};
    await runService({
      service: "not-a-unit",
      health: (cfg: Config) => { r.order.push("health"); seen.health = cfg; return health() as never; },
      main: async (c: ServiceContext<BootBus>) => { r.order.push("main"); seen.main = c.cfg; },
      ...r.env,
    } as never);
    assert.deepEqual(r.exits, []);
    assert.deepEqual(r.lines.filter((l) => l.level === "error"), []);
    assert.deepEqual(r.lines.filter((l) => l.level === "warn").map((l) => l.msg), ["not-a-unit is no unit of the manifest: running with no settings"]);
    assert.deepEqual(seen.health, {});
    assert.equal(seen.main, seen.health);
    assert.deepEqual(r.order, ["health", "createBus", "onShutdown", "main"]);
    await r.shutdown?.();

    // A unit of the manifest with no replaced loader still reads its projection, and its absence ends the process.
    const u = rig({ loadConfig: undefined });
    let ran = false;
    await runService({ service: "mouth", health: health as never, main: async () => { ran = true; }, ...u.env } as never);
    assert.deepEqual(u.exits, [1]);
    assert.equal(ran, false);
    assert.ok(!u.lines.some((l) => l.level === "warn" && /no unit of the manifest/.test(String(l.msg))), "a unit gets no warning");
  } finally {
    if (saved === undefined) delete process.env.CONFIG_DIR; else process.env.CONFIG_DIR = saved;
    rmSync(empty, { recursive: true, force: true });
  }
});

// @spec SHARED-BOOT-013
test("a malformed --config-dir argument is logged as one line and ends the process with status 1 before the bus, the credentials wait, the configuration and main", async () => {
  const saved = process.argv;
  try {
    for (const [args, fault] of [[["--config-dir"], /has no value/], [["--config-dir", ""], /has an empty value/], [["--config-dir", "/a", "--config-dir=/b"], /more than once/]] as const) {
      process.argv = [...saved.slice(0, 2), ...args];
      // a unit that gets no credentials message, one that waits for one, a program that is no unit, and a replaced loader
      for (const [service, extra] of [["mouth", { loadConfig: undefined }], ["chat", { loadConfig: undefined, receiveCredentials: async () => { throw new Error("waited for credentials"); } }], ["not-a-unit", { loadConfig: undefined }], ["mouth", {}]] as const) {
        const r = rig(extra as never);
        let ran = false;
        await runService({ service, health: () => { r.order.push("health"); return health() as never; }, main: async () => { ran = true; }, ...r.env } as never);
        assert.deepEqual(r.exits, [1], service);
        assert.equal(ran, false, service);
        assert.deepEqual(r.order, [], `${service}: no configuration, bus, heartbeat or shutdown hook`);
        const errors = r.lines.filter((l) => l.level === "error").map((l) => String(l.msg));
        assert.equal(errors.length, 1, service);
        assert.match(errors[0]!, /^--config-dir /);
        assert.match(errors[0]!, fault);
        assert.ok(!errors[0]!.includes("\n"), "one line");
        assert.deepEqual(r.lines.filter((l) => l.level === "warn"), [], `${service}: nothing else is reported`);
      }
    }
  } finally {
    process.argv = saved;
  }
});

// @spec SHARED-BOOT-002
test("a health spec that throws on the loaded configuration is logged and ends the process with status 1, with no bus and no main", async () => {
  const r = rig();
  let ran = false;
  await runService({
    service: "svc", health: () => { throw new Error("health needs a section the configuration lacks"); },
    main: async () => { ran = true; }, ...r.env,
  } as never);
  assert.deepEqual(r.exits, [1]);
  assert.equal(ran, false);
  assert.deepEqual(r.created, []);
  assert.ok(r.lines.some((l) => l.level === "error" && /health needs a section/.test(String(l.msg))));

  // A unit that waits for its credentials: the same, after the heartbeat and bus are stopped.
  const w = messagedRig(async () => ({ revision: 1, credentials: {} }));
  let ranW = false;
  await runService({
    service: "salience", health: () => { throw new Error("health needs a section the configuration lacks"); },
    main: async () => { ranW = true; }, ...w.env,
  } as never);
  assert.deepEqual(w.exits, [1]);
  assert.equal(ranW, false);
  assert.equal(w.stopped, 1);
  assert.ok(w.lines.some((l) => l.level === "error" && /health needs a section/.test(String(l.msg))));
});
