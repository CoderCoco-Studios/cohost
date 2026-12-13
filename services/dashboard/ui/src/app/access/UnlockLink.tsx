import { useEffect, useRef, useState } from "react";
import { Button } from "../../components/Button";
import { useApi } from "../../state/hooks";
import { useRuntime } from "../providers";

/** A link the dashboard made, and when it stops working by the page's clock. */
interface Made { url: string; until: number }

/** `m:ss` left, rounded up so the count reaches 0:00 only when the link has expired. */
function left(ms: number): string {
  const s = Math.max(0, Math.ceil(ms / 1000));
  return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, "0")}`;
}

/**
 * How long the link lasts from the answer's arrival: `expiresAt` less the server's time of answering (the `Date` header),
 * both read from the server's clock, so a page clock that differs from the server's changes nothing. An answer with no
 * readable `Date` is measured against the page's clock at its arrival.
 */
function lifetime(expiresAt: number, headers: Headers | undefined, arrived: number): number {
  const sent = Date.parse(headers?.get("date") ?? "");
  // The header carries whole seconds; a life longer than `expiresAt - arrived` by less than a second is that rounding.
  return expiresAt - (Number.isFinite(sent) ? sent : arrived);
}

/**
 * "Unlock another browser" in the Access panel: asks the dashboard for an unlock link (`POST /unlock/link`) and shows it
 * in a read-only field with Copy, that it works once, and a countdown to the time it stops working; past that time the link
 * is replaced by "This link has expired" and a control that makes another. The link is held in this component's state alone:
 * it leaves with the panel and is never written to storage, the address bar or the console (DASH-SHELL-UNL-014).
 */
// @spec DASH-SHELL-UNL-014
export function UnlockLink() {
  const api = useApi();
  const { now, setTimeout: later, clearTimeout: cancel } = useRuntime();
  const input = useRef<HTMLInputElement>(null);
  const [made, setMade] = useState<Made | null>(null);
  const [expired, setExpired] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [note, setNote] = useState("");
  const [at, setAt] = useState(now());

  // One timer a second while a link is shown, each arming the next; the chain ends with the link and with the panel.
  useEffect(() => {
    if (!made) return;
    let id = 0;
    const step = (): void => {
      const t = now();
      if (t >= made.until) { setMade(null); setExpired(true); setNote(""); return; }
      setAt(t);
      id = later(step, Math.min(1000, made.until - t));
    };
    id = later(step, Math.min(1000, Math.max(0, made.until - now())));
    return () => cancel(id);
  }, [made, now, later, cancel]);

  const ask = async (): Promise<void> => {
    setBusy(true); setError(""); setNote("");
    const r = await api.post<{ url: string; expiresAt: number }>("/unlock/link", undefined, { auth: "control", action: "Unlock another browser", keepHeaders: true });
    setBusy(false);
    if (!r.ok) { setError(r.detail); return; }
    const arrived = now();
    const life = lifetime(r.data.expiresAt, r.headers, arrived);
    setExpired(life <= 0);
    setAt(arrived);
    setMade(life > 0 ? { url: r.data.url, until: arrived + life } : null);
  };

  const copy = async (): Promise<void> => {
    if (!made) return;
    try {
      if (navigator.clipboard?.writeText) { await navigator.clipboard.writeText(made.url); setNote("Copied."); return; }
    } catch { /* fall through to selecting the text */ }
    input.current?.focus();
    input.current?.select();
    setNote("Selected. Press Ctrl+C to copy it by hand.");
  };

  return (
    <div role="group" aria-label="Unlock another browser" className="unlock-link">
      <div className="row"><strong>Unlock another browser</strong></div>
      <p className="help">Makes a link that unlocks one more browser on this network (a phone, a second PC) without the token.</p>
      {made ? (
        <>
          <div className="copy-command">
            <input ref={input} className="field mono" type="text" readOnly aria-label="Unlock link" value={made.url} onFocus={(e) => e.target.select()} />
            <Button size="sm" onClick={() => void copy()}>Copy</Button>
            <span className="help" role="status">{note}</span>
          </div>
          <p className="help">This link works once. <span role="timer">Stops working in {left(made.until - at)}.</span></p>
        </>
      ) : null}
      {expired && !made ? <p className="help" role="status">This link has expired.</p> : null}
      {error ? <p className="help error" role="alert">{error}</p> : null}
      <div className="row">
        <Button onClick={() => void ask()} disabled={busy}>{made || expired ? "Make another link" : "Unlock another browser"}</Button>
      </div>
    </div>
  );
}
