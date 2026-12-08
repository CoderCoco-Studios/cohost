/** The suite's `/ws` client: a page's connection to the feed, with every message it receives kept in order. */
import { WebSocket } from "ws";

export interface FeedClient {
  ws: WebSocket;
  /** Every message received so far, parsed. */
  messages: Record<string, any>[];
  /** Resolves the first message at or after `from` for which `want` holds, or rejects after `ms` (default 15 s). */
  waitFor(want: (m: Record<string, any>) => boolean, ms?: number, from?: number): Promise<Record<string, any>>;
  close(): void;
}

const tidy = new Set<WebSocket>();
process.on("exit", () => { for (const w of tidy) w.terminate(); });

/** Opens `/ws` on `port`; resolves once the upgrade completed, rejects with the refusing status or the error. */
export function openFeed(port: number, headers: Record<string, string> = {}): Promise<FeedClient> {
  return new Promise((resolve, reject) => {
    const ws = new WebSocket(`ws://127.0.0.1:${port}/ws`, { headers });
    tidy.add(ws);
    const messages: Record<string, any>[] = [];
    const waiters = new Set<() => void>();
    ws.on("message", (d) => { messages.push(JSON.parse(String(d))); for (const w of waiters) w(); });
    ws.on("close", () => { tidy.delete(ws); for (const w of waiters) w(); });
    ws.on("unexpected-response", (_req, res) => { res.resume(); reject(new Error(`refused with ${res.statusCode}`)); });
    ws.on("error", (e) => { if (!/Unexpected server response/.test(String(e))) reject(e); });
    ws.on("open", () => resolve({
      ws, messages,
      waitFor(want, ms = 15_000, from = 0) {
        return new Promise((res, rej) => {
          const timer = setTimeout(() => { waiters.delete(check); rej(new Error(`no such message within ${ms} ms; got ${JSON.stringify(messages.map((m) => m.type))}`)); }, ms);
          const check = (): void => {
            const m = messages.slice(from).find(want);
            if (m) { clearTimeout(timer); waiters.delete(check); res(m); }
          };
          waiters.add(check);
          check();
        });
      },
      close() { ws.close(); },
    }));
  });
}
