import { once } from "node:events";
import { WebSocket } from "ws";

// A WebSocket client of `/avatar/ws` that the relay's cases and the Redis cases of the avatar frames share.

/** A relay client: every text message it receives, in order, and how it closed. */
export interface Page {
  ws: WebSocket;
  messages: string[];
  closeCode: () => number | undefined;
  /** Resolves when `n` messages have arrived. */
  until(n: number): Promise<void>;
  /** Resolves once the server has handled everything this client sent before. */
  barrier(): Promise<void>;
  closed: Promise<number>;
}

const open: WebSocket[] = [];
process.on("exit", () => { for (const w of open) w.terminate(); });

export function connect(port: number, o: { preview?: boolean; headers?: Record<string, string> } = {}): Promise<Page> {
  return new Promise((resolve, reject) => {
    const ws = new WebSocket(`ws://127.0.0.1:${port}/avatar/ws${o.preview ? "?preview=1" : ""}`, { headers: o.headers });
    open.push(ws);
    const messages: string[] = [];
    const waiters = new Set<() => void>();
    let code: number | undefined;
    const closed = new Promise<number>((res) => ws.on("close", (c) => { code = c; for (const w of waiters) w(); res(c); }));
    ws.on("message", (d, binary) => { if (!binary) messages.push(String(d)); for (const w of waiters) w(); });
    ws.on("unexpected-response", (_q, res) => { res.resume(); reject(new Error(`refused with ${res.statusCode}`)); });
    ws.on("error", (e) => { if (!/Unexpected server response/.test(String(e))) reject(e); });
    ws.on("open", () => resolve({
      ws, messages, closed, closeCode: () => code,
      until: (n) => new Promise((res) => { const check = (): void => { if (messages.length >= n || code !== undefined) { waiters.delete(check); res(); } }; waiters.add(check); check(); }),
      barrier: async () => { const p = once(ws, "pong"); ws.ping(); await p; },
    }));
  });
}

/** A page that has read its connect pair. */
export async function join(port: number, preview = false): Promise<Page> {
  const p = await connect(port, { preview });
  await p.until(2);
  return p;
}
