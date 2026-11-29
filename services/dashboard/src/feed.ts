import type { Bus, BusEvent } from "@cohost/bus";
import type { HealthTracker, ServiceHealth } from "@cohost/control";
import { retryWithBackoff } from "@cohost/shared";

/** The slice of a ws WebSocket the feed uses. */
export interface FeedSocket {
  readyState: number;
  /** Bytes queued and not yet sent; a `stack-log` delta skips a socket over `LOG_BACKLOG_MAX` (DASH-HOST-FEED-016). */
  bufferedAmount?: number;
  send(data: string): void;
}
const OPEN = 1;
/** The buffered amount above which a socket is sent no `stack-log` delta (DASH-HOST-FEED-016). */
export const LOG_BACKLOG_MAX = 1_048_576;
/** How often a socket that missed deltas is checked for a drained buffer (DASH-HOST-FEED-016). */
export const LOG_FLUSH_MS = 100;

/** A `stack-log` message's body: a delta, or with `reset` a snapshot of the record's terminal (DASH-HOST-FEED-014, DASH-HOST-FEED-015). */
export interface StackLogBody {
  run: number;
  seq: number;
  reset?: true;
  data: string;
}

export type BusReach = "connected" | "unreachable";

export interface FeedDeps {
  bus: Pick<Bus, "recent" | "tail" | "recentHealth" | "tailHealth">;
  tracker: HealthTracker;
  /** Applied to every services snapshot before it is sent (the Compose restart counts overlay, DASH-SRV-FEED-010). */
  decorate?: (snapshot: ServiceHealth[]) => ServiceHealth[];
  clients: () => Iterable<FeedSocket>;
  /** True for a socket that arrived beyond loopback (LAN listener, or a non-loopback full surface): its tool events are sent redacted (DASH-SET-FEED-011). Default: none. */
  redacts?: (ws: FeedSocket) => boolean;
  /** The stack state the feed carries to clients: the `GET /stack` body, and a hook for each change of it. */
  stack: {
    snapshot(): object;
    onChange(cb: (snapshot: object) => void): () => void;
    /** The launch progress record (DASH-HOST-STACK-011), null before the first; sent as `stack-progress` (DASH-HOST-FEED-013). */
    progress?(): object | null;
    onProgress?(cb: (progress: object) => void): () => void;
    /** Each `stack-log` delta and each new record's empty snapshot (DASH-HOST-FEED-015, DASH-HOST-FEED-017). */
    onLog?(cb: (m: StackLogBody) => void): () => void;
    /** A snapshot of the record's terminal in order with the deltas, or null without a record (DASH-HOST-FEED-014). */
    logSnapshot?(done: (m: StackLogBody | null) => void): void;
  };
  /** Where the seed retry's warnings go. */
  log?: { warn(obj: unknown, msg: string): void };
  /** Called when the bus reachability flips (the stack state includes it). */
  onBusChange?: (state: BusReach) => void;
  /** How often staleness is re-evaluated and pushed; default 1000 ms. */
  tickMs?: number;
  replay?: number;
  /** Pause between seed retries (default: a timer that `stop()` cuts short). */
  sleep?: (ms: number) => Promise<void>;
  /** Receives each `memory.viewers.reply` seen on the stream (the Viewers routes wait on these); the feed itself never forwards it. */
  onViewersReply?: (ev: BusEvent<"memory.viewers.reply">) => void;
  /** Receives the driver of each `avatar.state` seen on the stream: the renderer relay's state comes from it (DASH-AV-AVR-020). */
  onAvatarState?: (driver: string) => void;
  /** Every heartbeat, seeded and live: the credentials re-delivery follows them (settings-store STORE-DLV-005). */
  onHeartbeat?: (hb: { service: string; state: string; detail?: string; intervalMs?: number }) => void;
}

/** The slice of the service logger the feed's failure handling uses. */
export interface FeedLog {
  error(obj: unknown, msg: string): void;
}

// @spec DASH-SRV-FEED-007
/** Events that carry viewer-note text (health and family notes included): never sent to a `/ws` browser, live or replayed. */
const WITHHELD: ReadonlySet<string> = new Set(["memory.notes.request", "memory.notes.reply", "memory.viewers.request", "memory.viewers.reply"]);
const forwardable = (ev: BusEvent): boolean => ev.type !== "service.heartbeat" && !WITHHELD.has(ev.type);

/**
 * The form of an event a redacted socket is sent (DASH-SET-FEED-011): `tool.request` and `tool.confirm` with `arguments: {}`,
 * `tool.result` with empty `content` and no `truncated`, an `inject.request` for the tools unit with empty `text`, a
 * `tool.timer` with empty `note`, a `memory.recall.request` with empty `query`, and a `memory.recall.reply` with the empty
 * `text` of each memory. Every other member and event type is unchanged. An event that emptied something held gets
 * `redacted: true` in its `data`, so the owner's page can say why a call shows no arguments. Returns a copy; the shared
 * event is never mutated, so a loopback socket on the same feed still gets it whole.
 */
// @spec DASH-SET-FEED-011
export function redactEvent<E extends BusEvent>(ev: E): E {
  const data = ev.data as unknown as Record<string, unknown>;
  const marked = (held: boolean) => (held ? { redacted: true } : {});
  if (ev.type === "tool.request" || ev.type === "tool.confirm") {
    // Fails closed: anything but an empty plain object as `arguments` counts as held.
    return { ...ev, data: { ...data, arguments: {}, ...marked(!isEmptyPlainObject(data.arguments)) } };
  }
  if (ev.type === "tool.result") {
    const { truncated: _truncated, ...rest } = data;
    return { ...ev, data: { ...rest, content: "", ...marked(data.content !== "") } };
  }
  if (ev.type === "inject.request" && data.target === "tools") return { ...ev, data: { ...data, text: "" } };
  if (ev.type === "tool.timer") return { ...ev, data: { ...data, note: "" } };
  if (ev.type === "memory.recall.request") return { ...ev, data: { ...data, query: "", ...marked(data.query !== "") } };
  if (ev.type === "memory.recall.reply") {
    const list = Array.isArray(data.memories) ? data.memories : undefined;
    const held = list === undefined ? data.memories !== undefined : list.some((m) => !(isPlainObject(m) && m.text === ""));
    const emptied = (list ?? []).map((m) => (isPlainObject(m) ? { ...m, text: "" } : { text: "" }));
    return { ...ev, data: { ...data, memories: emptied, ...marked(held) } };
  }
  return ev;
}

const isPlainObject = (v: unknown): v is Record<string, unknown> => typeof v === "object" && v !== null && !Array.isArray(v);
/** A plain `{}`: the only `arguments` value with nothing in it to hide. */
const isEmptyPlainObject = (v: unknown): boolean => isPlainObject(v) && Object.getPrototypeOf(v) === Object.prototype && Object.keys(v).length === 0;

export const servicesMessage = (services: ServiceHealth[]): string => JSON.stringify({ type: "services", services });
export const stackMessage = (snapshot: object): string => JSON.stringify({ type: "stack", ...snapshot });
export const progressMessage = (progress: object): string => JSON.stringify({ type: "stack-progress", ...progress });
export const logMessage = (m: StackLogBody): string =>
  JSON.stringify(m.reset ? { type: "stack-log", run: m.run, seq: m.seq, reset: true, data: m.data } : { type: "stack-log", run: m.run, seq: m.seq, data: m.data });

/** The bus's own retry delays (250 ms doubling, capped at 30 s), for the seed. */
const RETRY_BASE_MS = 250;
const RETRY_MAX_MS = 30_000;

/**
 * The dashboard's live WebSocket feed: bus events (never heartbeats), `services` snapshots from the HealthTracker,
 * `stack` snapshots from the stack service, and the bus's reachability.
 */
export function createFeed(d: FeedDeps) {
  const broadcast = (msg: string) => {
    for (const c of d.clients()) if (c.readyState === OPEN) c.send(msg);
  };
  // Sockets whose connect replay is being read: live events for them wait here until the replay is out.
  const replaying = new Map<FeedSocket, BusEvent[]>();
  const form = (c: FeedSocket, ev: BusEvent): BusEvent => (d.redacts?.(c) ? redactEvent(ev) : ev);
  const deliver = (c: FeedSocket, ev: BusEvent) => {
    const held = replaying.get(c);
    if (held) held.push(ev); else if (c.readyState === OPEN) c.send(JSON.stringify(form(c, ev)));
  };
  let timer: NodeJS.Timeout | undefined;
  let offChange: (() => void) | undefined;
  let stopped = false;
  let wake: (() => void) | undefined;
  let bus: BusReach = "connected";
  const setBus = (next: BusReach) => {
    if (next === bus) return;
    bus = next;
    d.onBusChange?.(next);
  };
  const readOutcome = (err?: unknown) => setBus(err === undefined ? "connected" : "unreachable"); // @spec DASH-SRV-FEED-009
  const sleep = d.sleep ?? ((ms: number) => new Promise<void>((resolve) => {
    const t = setTimeout(done, ms);
    function done() { clearTimeout(t); wake = undefined; resolve(); }
    wake = done;
  }));
  // Subscribed at creation, not at start(): a page opened while Redis is down still hears every stack change.
  const snapshot = (): ServiceHealth[] => (d.decorate ?? ((s) => s))(d.tracker.snapshot());
  // @spec DASH-SRV-FEED-008, DASH-SRV-FEED-010
  const offStack = d.stack.onChange((snap) => { broadcast(stackMessage(snap)); if (d.decorate) broadcast(servicesMessage(snapshot())); });
  // Build output can name host paths and settings: only sockets whose tool events go whole get it.
  // @spec DASH-HOST-FEED-013
  const offProgress = d.stack.onProgress?.((p) => {
    const msg = progressMessage(p);
    for (const c of d.clients()) if (c.readyState === OPEN && !d.redacts?.(c)) c.send(msg);
  });
  const log = logFeed(d);

  return {
    // @spec DASH-SRV-FEED-001, DASH-SRV-FEED-007, DASH-SRV-FEED-008, DASH-SET-FEED-011, DASH-SET-FEED-012, DASH-HOST-FEED-013
    /** Wire up a new client: current services, then the stack state, then the recent event replay. */
    // Replayed events carry `replay: true`; a live event that lands meanwhile is held and sent after the replay (once).
    async onConnection(ws: FeedSocket): Promise<void> {
      const held: BusEvent[] = [];
      replaying.set(ws, held); // before the first await: the socket is already in the client set
      try {
        ws.send(servicesMessage(snapshot()));
        ws.send(stackMessage(d.stack.snapshot())); // before the replay read: a client that cannot get a replay still has both snapshots
        const progress = d.stack.progress?.();
        if (progress && !d.redacts?.(ws)) {
          ws.send(progressMessage(progress));
          await log.snapshotTo(ws); // DASH-HOST-FEED-014: after stack-progress
        }
        const sent = new Set<string>();
        let failure: { err: unknown } | undefined;
        try {
          for (const ev of await d.bus.recent(d.replay ?? 60)) {
            if (!forwardable(ev)) continue;
            sent.add(ev.id);
            ws.send(JSON.stringify({ ...form(ws, ev), replay: true }));
          }
        } catch (err) { failure = { err }; }
        replaying.delete(ws);
        for (const ev of held) if (!sent.has(ev.id) && ws.readyState === OPEN) ws.send(JSON.stringify(form(ws, ev))); // live events that landed meanwhile still reach this client
        if (failure) throw failure.err;
      } finally {
        replaying.delete(ws);
      }
    },

    // @spec DASH-SRV-FEED-002, DASH-SRV-FEED-003, DASH-SRV-FEED-004, DASH-SRV-FEED-005, DASH-SRV-FEED-007, DASH-SRV-FEED-009, DASH-SRV-HTTP-012
    /**
     * Seed the tracker from recent heartbeats (retrying with the bus's backoff while Redis is unreachable), then
     * follow the live feeds. Resolves once the tails are running, or when `stop()` ends the retry.
     */
    async start(): Promise<void> {
      const history = await retryWithBackoff(async () => {
        const h = await d.bus.recentHealth(500);
        setBus("connected");
        return h;
      }, {
        baseMs: RETRY_BASE_MS, maxMs: RETRY_MAX_MS, sleep, isStopped: () => stopped,
        onFailure: (err, failures, delayMs) => {
          setBus("unreachable");
          d.log?.warn({ err, delayMs, failures }, "feed seed failed: Redis is unreachable; retrying");
        },
      });
      if (stopped || !history) return;
      d.tracker.seed(history.map((h) => ({ ts: h.ts, data: h.data })));
      for (const h of history) d.onHeartbeat?.(h.data);
      const fromId = history.at(-1)?.id ?? "$";
      void d.bus.tailHealth((hb) => { d.tracker.ingest(hb.data); d.onHeartbeat?.(hb.data); }, fromId, readOutcome);
      void d.bus.tail((ev: BusEvent) => {
        if (ev.type === "memory.viewers.reply") d.onViewersReply?.(ev as BusEvent<"memory.viewers.reply">); // @spec DASH-VIEWERS-008
        if (ev.type === "avatar.state") d.onAvatarState?.((ev as BusEvent<"avatar.state">).data.driver); // @spec DASH-AV-AVR-020
        if (forwardable(ev)) for (const c of d.clients()) deliver(c, ev);
      }, "$", readOutcome);
      offChange = d.tracker.onChange(() => broadcast(servicesMessage(snapshot())));
      timer = setInterval(() => d.tracker.tick(), d.tickMs ?? 1000);
      timer.unref();
    },

    /** The bus's reachability as the stack message reports it (DASH-SRV-FEED-009). */
    busState(): BusReach { return bus; },

    stop(): void {
      stopped = true;
      wake?.();
      if (timer) clearInterval(timer);
      offChange?.();
      offStack();
      offProgress?.();
      log.stop();
    },
  };
}

/**
 * The `stack-log` side of the feed: deltas to every open socket whose tool events go whole, each new record's empty snapshot,
 * a snapshot on connect, and a socket that cannot keep up skipped and later resynced with a snapshot instead of a backlog.
 * A socket is live (in no map: sent every delta), `pending` (a snapshot is being taken for it: sent nothing until it lands) or
 * `waiting` (over the backlog limit: sent nothing until it drains).
 */
// @spec DASH-HOST-FEED-014, DASH-HOST-FEED-015, DASH-HOST-FEED-016, DASH-HOST-FEED-017
function logFeed(d: FeedDeps) {
  type State = { mode: "pending" | "waiting" };
  const states = new Map<FeedSocket, State>();
  let tick: NodeJS.Timeout | undefined;
  const sendsTo = (c: FeedSocket): boolean => c.readyState === OPEN && !d.redacts?.(c);
  const drained = (c: FeedSocket): boolean => (c.bufferedAmount ?? 0) <= LOG_BACKLOG_MAX;

  /**
   * Takes a snapshot for `c` and sends it, unless `c` has been reset or closed meanwhile; resolves once it is settled. The send
   * and the end of `pending` happen inside the snapshot's write callback, so a delta whose write was queued after the snapshot's
   * finds `c` live and follows the snapshot.
   */
  const snapshotTo = (c: FeedSocket): Promise<void> => {
    const st: State = { mode: "pending" };
    states.set(c, st);
    return new Promise<void>((resolve) => {
      const done = (snap: StackLogBody | null): void => {
        try {
          if (states.get(c) !== st) return; // a new record's reset reached it meanwhile
          states.delete(c);
          if (snap && c.readyState === OPEN) c.send(logMessage(snap));
        } finally { resolve(); }
      };
      if (d.stack.logSnapshot) d.stack.logSnapshot(done);
      else done(null);
    });
  };

  const flush = (): void => {
    for (const [c, st] of states) {
      if (st.mode !== "waiting") continue;
      if (c.readyState !== OPEN) states.delete(c);
      else if (drained(c)) void snapshotTo(c);
    }
    if (![...states.values()].some((s) => s.mode === "waiting") && tick) {
      clearInterval(tick);
      tick = undefined;
    }
  };

  const wait = (c: FeedSocket): void => {
    states.set(c, { mode: "waiting" });
    if (!tick) {
      tick = setInterval(flush, LOG_FLUSH_MS);
      tick.unref?.();
    }
  };

  const off = d.stack.onLog?.((m) => {
    if (m.reset) { // a new record: every socket starts over from its empty terminal
      const msg = logMessage(m);
      for (const c of d.clients()) {
        states.delete(c);
        if (sendsTo(c)) c.send(msg);
      }
      return;
    }
    let msg: string | undefined;
    for (const c of d.clients()) {
      if (!sendsTo(c)) continue;
      const st = states.get(c);
      if (st?.mode === "pending") continue;
      if (st?.mode === "waiting") {
        if (drained(c)) void snapshotTo(c); // the snapshot holds this delta
        continue;
      }
      if (!drained(c)) { wait(c); continue; }
      c.send(msg ??= logMessage(m));
    }
  });

  return {
    /** Sends `c` a snapshot of the record's terminal, holding back its deltas until the snapshot has gone (DASH-HOST-FEED-014). */
    snapshotTo,
    stop(): void {
      off?.();
      if (tick) clearInterval(tick);
      tick = undefined;
      states.clear();
    },
  };
}

// @spec DASH-SRV-HTTP-012
/** Starts the feed. A seed that cannot complete is the feed's own retry, so only an unexpected failure lands here: log it. */
export function startFeed(feed: { start(): Promise<void> }, log: FeedLog): Promise<void> {
  return feed.start().catch((err) => { log.error({ err }, "feed failed to start"); });
}

// @spec DASH-SRV-HTTP-012
/** Replays history to a new client; if that fails, log it and leave the socket open without the replay. */
export function serveClient(feed: { onConnection(ws: FeedSocket): Promise<void> }, ws: FeedSocket, log: FeedLog): Promise<void> {
  return feed.onConnection(ws).catch((err) => {
    log.error({ err }, "connect replay failed");
  });
}
