import { useCallback, useEffect, useRef, useState, type RefObject } from "react";
import { Banner } from "../components/Banner";
import { Button } from "../components/Button";
import { TextField } from "../components/Field";
import { PageHeading } from "../components/PageHeading";
import { SegmentedGroup } from "../components/SegmentedGroup";
import type { Api } from "../state/api";
import { useApi } from "../state/hooks";
import { DashboardWait, movedTo, useDashboardWait, type WaitDeps } from "./dashboardWait";

/** `GET /setup` in setup mode (DASH-HOST-SETUP-003). */
export interface SetupState {
  active: true;
  /** The request is an owner request: this page is in the app's window, or a browser its link opened on the same machine. */
  owner: boolean;
  /** The store holds a control-token verifier. */
  tokenSet: boolean;
}

/** How often a page that is not the owner's asks whether setup mode is over (DASH-HOST-SETUP-007). */
export const SETUP_POLL_MS = 2000;
/** The shortest control token the store takes (settings-store STORE-TOK-001). */
export const TOKEN_MIN = 32;

/**
 * Asks `GET /setup` before anything else loads: the setup state when the dashboard is in setup mode, else null (another mode,
 * or no answer, which leaves the next question to report it).
 */
// @spec DASH-HOST-SETUP-006
export async function setupState(api: Pick<Api, "get">): Promise<SetupState | null> {
  const r = await api.get<SetupState | { active: false }>("/setup");
  return r.ok && r.data.active ? r.data : null;
}

type Props = { initial: SetupState } & WaitDeps;

/**
 * The screen setup mode shows in place of the shell. The owner's page sets the control token, shows the recovery key and
 * finishes setup; any other page says where setup is finished and waits for it.
 */
// @spec DASH-HOST-SETUP-006, DASH-HOST-SETUP-007
export function SetupScreen(props: Props) {
  return props.initial.owner ? <OwnerSetup {...props} /> : <SetupElsewhere {...props} />;
}

/** The page of anyone but the owner: no control and no secret, only where setup is finished, and a reload once it is. */
// @spec DASH-HOST-SETUP-007
function SetupElsewhere({ reload = () => location.reload(), pollMs = SETUP_POLL_MS }: Props) {
  const api = useApi();
  useEffect(() => {
    let done = false;
    const id = setInterval(() => {
      void api.get<{ active: boolean }>("/setup").then((r) => {
        if (done || !r.ok || r.data.active) return;
        done = true;
        clearInterval(id);
        reload();
      });
    }, pollMs);
    return () => { done = true; clearInterval(id); };
  }, [api, reload, pollMs]);
  return (
    <main id="main" className="page setup" tabIndex={-1}>
      <PageHeading>Set up cohost</PageHeading>
      <p>cohost is not set up yet. Setup is finished in the cohost app's window, on the machine cohost runs on. Where the app runs without a window, open the link it printed in its terminal on that machine.</p>
      <p className="help">This page reloads when setup is finished.</p>
    </main>
  );
}

/** Copies a field's value, or selects it where the clipboard cannot be written, and says which. */
async function copyFrom(input: RefObject<HTMLInputElement | null>, value: string): Promise<string> {
  try {
    if (navigator.clipboard?.writeText) { await navigator.clipboard.writeText(value); return "Copied."; }
  } catch { /* fall through to selecting the text */ }
  input.current?.focus();
  input.current?.select();
  return "Selected. Press Ctrl+C to copy it by hand.";
}

/** A secret shown once in a read-only field with Copy. Its value lives in the caller's state alone (DASH-HOST-SETUP-008). */
function Shown({ label, value }: { label: string; value: string }) {
  const input = useRef<HTMLInputElement>(null);
  const [note, setNote] = useState("");
  return (
    <div className="copy-command">
      <input ref={input} className="field mono" type="text" readOnly aria-label={label} value={value} autoComplete="off" spellCheck={false} onFocus={(e) => e.target.select()} />
      <Button size="sm" onClick={() => void copyFrom(input, value).then(setNote)}>Copy</Button>
      <span className="help" role="status">{note}</span>
    </div>
  );
}

/**
 * The owner's setup screen. A generated token and the recovery key are held in this component's state alone: they leave with
 * the screen and are never written to storage, the address bar or the console, and the token is not stored as the page's
 * Access token, since the owner session unlocks the window (DASH-HOST-SETUP-008). No request of this screen carries a bearer.
 */
// @spec DASH-HOST-SETUP-006, DASH-HOST-SETUP-008
function OwnerSetup({ initial, ...wait }: Props) {
  const api = useApi();
  const [tokenSet, setTokenSet] = useState(initial.tokenSet);
  const [choice, setChoice] = useState<"generate" | "own">("generate");
  const [own, setOwn] = useState("");
  const [again, setAgain] = useState("");
  const [generated, setGenerated] = useState<string | null>(null);
  const [setNow, setSetNow] = useState(false);
  const [recoveryKey, setRecoveryKey] = useState<string | null>(null);
  const [keyError, setKeyError] = useState("");
  const [unconfirmed, setUnconfirmed] = useState(false);
  const [busy, setBusy] = useState<"token" | "saved" | "finish" | null>(null);
  const [errors, setErrors] = useState<{ token?: string; saved?: string; finish?: string }>({});
  const [asking, setAsking] = useState(false);
  const [finished, setFinished] = useState<{ port?: number } | null>(null);

  useEffect(() => {
    let live = true;
    void api.get<{ ok: true; recoveryKey: string }>("/store/recovery-key").then((r) => {
      if (!live) return;
      if (r.ok) setRecoveryKey(r.data.recoveryKey); else setKeyError(r.detail || `Failed (${r.status}).`);
    });
    void api.get<{ active: boolean; recoveryKeyUnconfirmed?: boolean }>("/recovery").then((r) => {
      if (live && r.ok && !r.data.active) setUnconfirmed(r.data.recoveryKeyUnconfirmed === true);
    });
    return () => { live = false; };
  }, [api]);

  // Setup mode is over once `GET /setup` says so: normal mode, or recovery mode when the store failed its check.
  const over = useCallback(() => api.get<{ active: boolean }>("/setup").then((r) => r.ok && !r.data.active), [api]);
  const { target, ownAddress, misses } = useDashboardWait(finished, over, wait);

  const setToken = async (): Promise<void> => {
    let body: { generate: true } | { token: string };
    if (choice === "generate") body = { generate: true };
    else {
      const token = own.trim();
      if (token.length < TOKEN_MIN) { setErrors({ token: `The token must be at least ${TOKEN_MIN} characters.` }); return; }
      if (token !== again.trim()) { setErrors({ token: "The two tokens differ." }); return; }
      body = { token };
    }
    setBusy("token");
    const r = await api.post<{ ok: true; token?: string }>("/setup/token", body);
    setBusy(null);
    if (!r.ok) { setErrors({ token: r.detail || `Failed (${r.status}).` }); return; }
    setErrors({});
    setTokenSet(true);
    setSetNow(true);
    setGenerated(r.data.token ?? null);
    setOwn("");
    setAgain("");
  };

  const markSaved = async (): Promise<void> => {
    setBusy("saved");
    const r = await api.post("/recovery/key-confirmed");
    setBusy(null);
    if (r.ok) { setUnconfirmed(false); setErrors({}); return; }
    setErrors({ saved: r.detail || `Failed (${r.status}).` });
  };

  const finish = async (): Promise<void> => {
    setAsking(false);
    setBusy("finish");
    const r = await api.post<{ ok: true; moved?: true; port?: number }>("/setup/finish", {});
    setBusy(null);
    if (!r.ok) { setErrors({ finish: r.detail || `Failed (${r.status}).` }); return; }
    setGenerated(null);
    setRecoveryKey(null);
    setFinished(movedTo(r.data));
  };

  if (finished) return <DashboardWait heading="Set up cohost" title="Setup is finished. Starting the dashboard…" target={target} ownAddress={ownAddress} misses={misses} />;
  const busyAny = busy !== null;
  return (
    <main id="main" className="page setup" tabIndex={-1}>
      <PageHeading>Set up cohost</PageHeading>
      <p>Two things before cohost starts: a control token, which unlocks the dashboard from another browser, and the recovery key of the settings store. Keep both in your password manager.</p>

      <section className="card stack-y" aria-label="Control token">
        <h2>Control token</h2>
        <form className="stack-y" onSubmit={(e) => { e.preventDefault(); void setToken(); }}>
          <SegmentedGroup legend="How the token is made" name="setup-token" value={choice} disabled={busyAny}
            onChange={(v) => { setChoice(v === "own" ? "own" : "generate"); setErrors({}); }}
            options={[{ value: "generate", label: "Generate a token" }, { value: "own", label: "Use my own" }]} />
          {choice === "own" ? (
            <>
              <TextField label="Your token" type="password" autoComplete="new-password" value={own} onChange={setOwn} help={`At least ${TOKEN_MIN} characters.`} />
              <TextField label="Your token again" type="password" autoComplete="new-password" value={again} onChange={setAgain} />
            </>
          ) : null}
          <div className="row"><Button type="submit" variant="primary" busy={busy === "token"} disabled={busyAny}>Set</Button></div>
        </form>
        {errors.token ? <Banner tone="bad">{errors.token}</Banner> : null}
        {generated ? (
          <>
            <Shown label="Control token" value={generated} />
            <p className="help">This token is shown once: it cannot be read again after this screen. Keep it in your password manager.</p>
          </>
        ) : null}
        {tokenSet ? <p className="help" role="status">{setNow ? "The control token is set. Setting another replaces it." : "A control token is already set. Setting another replaces it."}</p> : null}
      </section>

      <section className="card stack-y" aria-label="Recovery key">
        <h2>Recovery key</h2>
        {recoveryKey ? <Shown label="Recovery key" value={recoveryKey} /> : null}
        {keyError ? <Banner tone="bad">{keyError}</Banner> : null}
        <p>The recovery key is the only way to recover the stored credentials if the key file is lost. Keep it in your password manager.</p>
        {unconfirmed ? (
          <div className="row"><Button busy={busy === "saved"} disabled={busyAny} onClick={() => void markSaved()}>I have saved it</Button></div>
        ) : null}
        {errors.saved ? <Banner tone="bad">{errors.saved}</Banner> : null}
      </section>

      {asking ? (
        <Banner tone="warn" title="The recovery key has not been confirmed as saved"
          actions={<><Button onClick={() => void finish()}>Finish without confirming</Button><Button variant="primary" onClick={() => setAsking(false)}>Go back</Button></>}>
          <p>Without it the stored credentials cannot be recovered if the key file is lost. The dashboard keeps reminding you until you confirm it.</p>
        </Banner>
      ) : null}
      {errors.finish ? <Banner tone="bad">{errors.finish}</Banner> : null}
      <div className="row">
        <Button variant="primary" busy={busy === "finish"} disabled={busyAny || !tokenSet || asking} onClick={() => { if (unconfirmed) setAsking(true); else void finish(); }}>Finish</Button>
        {!tokenSet ? <span className="help">Set a control token first.</span> : null}
      </div>
    </main>
  );
}
