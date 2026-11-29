import { test, after } from "node:test";
import assert from "node:assert/strict";
import http from "node:http";
import { FakeBus, recordingLog } from "@cohost/testing";
import { deriveOptionalServices, type StackStatus } from "@cohost/control";
import { createDashboardHandler } from "../src/routes.js";
import { StackService, storeDerivation, type StackSnapshot } from "../src/stack.js";
import { TOKEN, testControl } from "./control-fixture.js";
import { testStore } from "./store-fixture.js";
import { StoreError } from "@cohost/store";

const ORDER = ["eyes", "ears", "mouth", "connector-discord", "tts-pocket", "stt-nemotron", "stt-kyutai"];
const DISCORD_TOKEN = "discord-bot-token-value-never-shown-0123456789";

/** A stack service over the probe `status`, deriving from `derive`, with its pushes recorded. */
function service(derive: () => ReturnType<ReturnType<typeof storeDerivation>>, status: StackStatus = { docker: { ok: true }, services: [] }) {
  const rec = recordingLog();
  const svc = new StackService({ log: rec.log, bus: () => "connected", pid: 4242, derive });
  svc.attach({
    status: async () => status, launch: async () => ({ ok: true }), rebuild: async () => ({ ok: true }), stopAll: async () => ({ ok: true }),
    restartAll: async () => ({ ok: true }), consolidate: async () => ({ ok: true }),
  });
  const pushed: StackSnapshot[] = [];
  svc.onChange((s) => pushed.push(s));
  return { svc, pushed };
}

// @spec DASH-HOST-STACK-018
test("the snapshot carries derived for the seven optional services in order, from one store read per probe", async () => {
  const st = await testStore();
  after(() => st.close());
  let reads = 0;
  const read = storeDerivation({ stackRead: () => { reads++; return st.store.stackRead(); } });
  const { svc } = service(read);
  await svc.probe();
  assert.equal(reads, 1, "one read of the store for the probe");
  const derived = svc.snapshot().derived!;
  assert.deepEqual(derived.map((d) => d.service), ORDER);
  assert.deepEqual(derived, deriveOptionalServices(st.store.stackRead()));
  for (const d of derived) assert.equal("reason" in d, !d.on, `${d.service}: a reason exactly when off`);
  await svc.probe();
  assert.equal(reads, 2, "and again after the next probe");
});

// @spec DASH-HOST-STACK-018
test("while the store cannot be read the snapshot carries no derived", async () => {
  const { svc } = service(storeDerivation({ stackRead: () => { throw new Error("the stored settings fail the schema"); } }));
  await svc.probe();
  assert.equal("derived" in svc.snapshot(), false);
});

// @spec DASH-SRV-FEED-008, DASH-HOST-STACK-018
test("a change of the derivation is pushed to the feed's listener; the same derivation pushes nothing", async () => {
  let vision = false;
  const derive = () => deriveOptionalServices({
    config: { ...baseConfig, vision: { ...baseConfig.vision, enabled: vision } }, credentials: [],
  });
  const { svc, pushed } = service(derive);
  await svc.probe();
  const n = pushed.length;
  svc.rederive();
  assert.equal(pushed.length, n, "nothing changed, nothing pushed");
  vision = true;
  svc.rederive();
  assert.equal(pushed.length, n + 1);
  assert.deepEqual(pushed.at(-1)!.derived![0], { service: "eyes", on: true });
});

let baseConfig: Parameters<typeof deriveOptionalServices>[0]["config"];
{
  const st = await testStore();
  baseConfig = st.store.stackRead().config;
  st.close();
}

/** The dashboard's routes over a real store and a stack service deriving from it. */
async function boot() {
  const st = await testStore();
  after(() => st.close());
  const rec = recordingLog();
  let reads = 0;
  const { svc, pushed } = service(storeDerivation({ stackRead: () => { reads++; return st.store.stackRead(); } }));
  await svc.probe();
  const server = http.createServer(createDashboardHandler({
    bus: new FakeBus(), log: rec.log, cohostName: "Coco", voiceUrl: "http://127.0.0.1:1",
    store: st.store, root: st.root, services: () => [], stack: svc, control: testControl(),
  }));
  await new Promise<void>((r) => server.listen(0, "127.0.0.1", r));
  after(() => server.close());
  const base = `http://127.0.0.1:${(server.address() as { port: number }).port}`;
  const put = (path: string, body: unknown) => fetch(base + path, { method: "PUT", body: JSON.stringify(body), headers: { authorization: `Bearer ${TOKEN}` } });
  const stack = async () => (await (await fetch(`${base}/stack`)).json()) as StackSnapshot;
  const of = (s: StackSnapshot | undefined, service: string) => s?.derived?.find((d) => d.service === service);
  return { st, svc, pushed, put, stack, of, reads: () => reads };
}

// @spec DASH-HOST-STACK-018
test("GET /stack answers the last derivation and reads no store; the next probe reads it again", async () => {
  const t = await boot();
  const before = t.of(await t.stack(), "eyes")!;
  assert.equal(t.st.store.setKey("vision.enabled", !before.on).ok, true, "a write the dashboard did not make");
  const reads = t.reads();
  assert.equal(t.of(await t.stack(), "eyes")!.on, before.on, "the cached derivation");
  assert.equal(t.reads(), reads, "GET /stack read nothing");
  await t.svc.probe();
  assert.equal(t.of(await t.stack(), "eyes")!.on, !before.on, "the probe read the store");
});

// @spec DASH-HOST-STACK-018
test("a busy store keeps the last derivation; a store that cannot be used drops it", async () => {
  const st = await testStore();
  after(() => st.close());
  let fail: Error | undefined;
  const { svc } = service(storeDerivation({ stackRead: () => { if (fail) throw fail; return st.store.stackRead(); } }));
  await svc.probe();
  const good = svc.snapshot().derived;
  assert.ok(good);
  fail = new StoreError("busy", "the settings store is busy");
  await svc.probe();
  assert.deepEqual(svc.snapshot().derived, good, "kept under a busy store");
  fail = Object.assign(new Error("database is locked"), { errcode: 5 });
  await svc.probe();
  assert.deepEqual(svc.snapshot().derived, good, "kept under SQLite's SQLITE_BUSY");
  fail = new StoreError("invalid", "the stored settings fail the schema");
  await svc.probe();
  assert.equal("derived" in svc.snapshot(), false, "dropped when the store cannot be used");
  fail = undefined;
  await svc.probe();
  fail = new Error("disk I/O error");
  await svc.probe();
  assert.equal("derived" in svc.snapshot(), false, "any other failure drops it too");
});

// @spec DASH-HOST-STACK-018, DASH-SRV-FEED-008
test("a successful PUT /config/:section, PUT /secrets/:path and PUT /secrets recompute derived and push it; a dry run does not", async () => {
  const t = await boot();
  const eyes = t.of(t.svc.snapshot(), "eyes")!.on;
  const dry = await t.put(`/config/vision?dryRun=1`, { etag: String(t.st.store.revision()), values: { enabled: !eyes } });
  assert.equal(dry.status, 200);
  assert.equal(t.of(t.svc.snapshot(), "eyes")!.on, eyes, "a dry run writes nothing");
  const saved = await t.put("/config/vision", { etag: String(t.st.store.revision()), values: { enabled: !eyes } });
  assert.equal(saved.status, 200, await saved.clone().text());
  assert.equal(t.of(t.pushed.at(-1), "eyes")!.on, !eyes, "pushed after the save, before any GET /stack");

  // connector-discord needs the token: clearing and setting it moves the reason.
  assert.equal(t.st.store.setKey("connections.discord.enabled", true).ok, true);
  await t.svc.probe();
  assert.equal((await t.put("/secrets/connections.discord.token", { value: null })).status, 200);
  assert.equal(t.of(t.pushed.at(-1), "connector-discord")!.reason, "connections.discord.token is not set");
  const pushes = t.pushed.length;
  assert.equal((await t.put("/secrets", { values: { "connections.discord.token": DISCORD_TOKEN } })).status, 200);
  assert.equal(t.pushed.length, pushes + 1, "recomputed and pushed after the multi-secret write");
  assert.notEqual(t.of(t.pushed.at(-1), "connector-discord")!.reason, "connections.discord.token is not set");
  assert.ok(!JSON.stringify(t.svc.snapshot()).includes(DISCORD_TOKEN), "no credential's value in the snapshot");
  assert.ok(!JSON.stringify(t.pushed).includes(DISCORD_TOKEN), "nor in any push");
});
