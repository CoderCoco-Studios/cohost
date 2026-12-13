import { useRef, useState, type FormEvent } from "react";
import { Banner } from "../../components/Banner";
import { Button } from "../../components/Button";
import { Dialog } from "../../components/Dialog";
import { TextField } from "../../components/Field";
import { SegmentedGroup } from "../../components/SegmentedGroup";
import { ActionStatus } from "../../components/ActionStatus";
import { useAccess, useAction, useApi } from "../../state/hooks";
import { lifecycleResult } from "../../screens/services/ServiceRow";
import { settingsFor } from "../../screens/settings/store";
import { useRuntime } from "../providers";
import { LOST_TOKEN, TOKEN_MIN } from "./text";

/** The answer of `POST /access/token` (DASH-SHELL-ACC-013). */
interface Replaced { ok: true; token?: string; restart: string[]; helper: boolean }

/** What a replacement left to do, shown once it is made. */
interface Done { generated: string | null; restart: string[]; helper: boolean }

const HELPER_LINE = "The desktop audio helper holds the old listener key until its restart.";
const HELPER_ACTION = "Restart the desktop audio helper";

/**
 * The offer to restart the desktop audio helper after a replacement it ran through (DASH-SHELL-ACC-015): Stop, then Start, which
 * gives the new process the new listener key (DASH-HOST-HELPER-003). A helper that ended in the meantime (409) is started all the same.
 */
// @spec DASH-SHELL-ACC-015
function RestartHelper() {
  const api = useApi();
  const act = useAction();
  const run = () => void act.run(async () => {
    const stopped = await api.helper("desktop-audio", "stop", HELPER_ACTION);
    if (!stopped.ok && stopped.status !== 409) return stopped;
    return lifecycleResult(await api.helper("desktop-audio", "start", HELPER_ACTION));
  }, "The desktop audio helper was restarted with the new listener key.");
  return (
    <div className="row">
      <Button size="sm" disabled={act.state.kind === "pending"} onClick={run}>{HELPER_ACTION}</Button>
      <ActionStatus state={act.state} onDismiss={act.dismiss} />
    </div>
  );
}

function After({ done }: { done: Done }) {
  return (
    <>
      {done.restart.length > 0 ? <p className="help">{`Restart ${done.restart.join(", ")} to apply the new listener key: the restart banner on the Settings screen offers it.`}</p> : null}
      {done.helper ? <><p className="help">{HELPER_LINE}</p><RestartHelper /></> : null}
    </>
  );
}

/**
 * "Set a new control token" in the Access panel: a dialog that replaces the token with one the dashboard generates (the
 * default) or the owner's own, typed twice. A page that is not the owner's also asks for the current token and sends it as
 * the bearer. It says what replacing does and asks for a confirmation before it sends (DASH-SHELL-ACC-014).
 *
 * A generated token is shown once, in this component's state alone, until "I have saved it"; the token the page stored for
 * its own requests is replaced by the new one, and no token is written anywhere else (DASH-SHELL-ACC-015).
 */
// @spec DASH-SHELL-ACC-014, DASH-SHELL-ACC-015
export function NewToken({ owner, onReplaced }: { owner: boolean; onReplaced: () => void }) {
  const api = useApi();
  const rt = useRuntime();
  const { access } = useAccess();
  const shown = useRef<HTMLInputElement>(null);
  const [open, setOpen] = useState(false);
  const [choice, setChoice] = useState<"generate" | "own">("generate");
  const [current, setCurrent] = useState("");
  const [own, setOwn] = useState("");
  const [again, setAgain] = useState("");
  const [confirming, setConfirming] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [done, setDone] = useState<Done | null>(null);
  const [note, setNote] = useState("");
  const [helper, setHelper] = useState(false);
  const [copied, setCopied] = useState("");

  const reset = (): void => { setChoice("generate"); setCurrent(""); setOwn(""); setAgain(""); setConfirming(false); setBusy(false); setError(""); setCopied(""); };
  const close = (): void => { setOpen(false); setDone(null); reset(); };

  /** What the page refuses before anything is sent, or the empty string. */
  const refusal = (): string => {
    if (!owner && current.trim() === "") return "Enter the current control token.";
    if (choice === "own") {
      if (own.trim().length < TOKEN_MIN) return `The new token must be at least ${TOKEN_MIN} characters.`;
      if (own.trim() !== again.trim()) return "The two tokens differ.";
    }
    return "";
  };

  const ask = (e: FormEvent): void => {
    e.preventDefault();
    const why = refusal();
    setError(why);
    setConfirming(why === "");
  };

  const send = async (): Promise<void> => {
    const typed = choice === "own" ? own.trim() : null;
    setBusy(true);
    setError("");
    const r = await api.post<Replaced>("/access/token", typed === null ? { generate: true } : { token: typed }, owner ? {} : { token: current.trim() });
    setBusy(false);
    setConfirming(false);
    if (!r.ok) {
      setError(r.status === 401 ? `The dashboard rejected the current token. Nothing was changed. ${LOST_TOKEN}` : `The token was not replaced: ${r.status === 0 ? r.detail : `${r.status} ${r.detail}`}. Nothing was changed.`);
      return;
    }
    const token = r.data.token ?? typed;
    // The token the page held for its own requests follows the replacement, in the storage that held it (DASH-SHELL-ACC-007).
    const held = access.state.get().control;
    if (held.present && token) access.setToken("control", token, held.scope ?? "tab");
    const restart = Array.isArray(r.data.restart) ? r.data.restart : [];
    settingsFor(rt).offerRestart(restart);
    onReplaced();
    const result: Done = { generated: r.data.token ?? null, restart, helper: r.data.helper };
    reset();
    if (result.generated) { setDone(result); return; }
    setOpen(false);
    setNote(`The control token was replaced.${restart.length > 0 ? ` Restart ${restart.join(", ")} to apply the new listener key.` : ""}${result.helper ? ` ${HELPER_LINE}` : ""}`);
    setHelper(result.helper);
  };

  const copy = async (): Promise<void> => {
    if (!done?.generated) return;
    try {
      if (navigator.clipboard?.writeText) { await navigator.clipboard.writeText(done.generated); setCopied("Copied."); return; }
    } catch { /* fall through to selecting the text */ }
    shown.current?.focus();
    shown.current?.select();
    setCopied("Selected. Press Ctrl+C to copy it by hand.");
  };

  return (
    <div role="group" aria-label="Set a new control token" className="new-token">
      <div className="row"><strong>Set a new control token</strong></div>
      <p className="help">Replaces the token, for one that may have leaked or is lost. Every browser is locked afterwards.</p>
      {note ? <p className="help" role="status">{note}</p> : null}
      {note && helper ? <RestartHelper /> : null}
      <div className="row"><Button onClick={() => { setNote(""); setHelper(false); setOpen(true); }}>Set a new control token</Button></div>
      <Dialog open={open} title="Set a new control token" onClose={close} dismissible={!done && !busy}>
        {done ? (
          <div className="new-token-form">
            <div className="copy-command">
              <input ref={shown} className="field mono" type="text" readOnly aria-label="New control token" value={done.generated ?? ""} autoComplete="off" spellCheck={false} onFocus={(e) => e.target.select()} />
              <Button size="sm" onClick={() => void copy()}>Copy</Button>
              <span className="help" role="status">{copied}</span>
            </div>
            <p className="help">This token is shown once: it cannot be read again after this dialog. Keep it in your password manager.</p>
            <After done={done} />
            <div className="row form-actions"><Button variant="primary" onClick={close}>I have saved it</Button></div>
          </div>
        ) : (
          <form className="new-token-form" onSubmit={ask} noValidate>
            {owner ? null : (
              <>
                <TextField label="Current control token" type="password" autoComplete="off" spellCheck={false} value={current} onChange={setCurrent} disabled={busy || confirming}
                  help="A browser session alone cannot replace the token: the current one is sent with this request." />
                <p className="help">{LOST_TOKEN} Or, where the app runs without a window, in the browser that opened the link the app printed, on the machine cohost runs on.</p>
              </>
            )}
            <SegmentedGroup legend="How the new token is made" name="new-token" value={choice} disabled={busy || confirming}
              onChange={(v) => { setChoice(v === "own" ? "own" : "generate"); setError(""); }}
              options={[{ value: "generate", label: "Generate a token" }, { value: "own", label: "Use my own" }]} />
            {choice === "own" ? (
              <>
                <TextField label="New token" type="password" autoComplete="new-password" spellCheck={false} value={own} onChange={setOwn} disabled={busy || confirming} help={`At least ${TOKEN_MIN} characters.`} />
                <TextField label="New token again" type="password" autoComplete="new-password" spellCheck={false} value={again} onChange={setAgain} disabled={busy || confirming} />
              </>
            ) : null}
            <Banner tone="warn" title="What replacing does">
              <ul className="plain">
                <li>Every browser is locked and needs the new token or a new unlock link{owner ? "; this window stays unlocked" : ", this one included"}.</li>
                <li>ears and the desktop audio helper must be restarted before a client with the new listener key is accepted.</li>
              </ul>
            </Banner>
            {error ? <Banner tone="bad">{error}</Banner> : null}
            {confirming ? (
              <Banner tone="warn" title="Replace the control token now?"
                actions={<><Button variant="danger" busy={busy} onClick={() => void send()}>Replace the token</Button><Button disabled={busy} onClick={() => setConfirming(false)}>Go back</Button></>}>
                The current token stops working at once.
              </Banner>
            ) : (
              <div className="row form-actions">
                <Button type="submit" variant="primary">Set a new token</Button>
                <Button onClick={close}>Cancel</Button>
              </div>
            )}
          </form>
        )}
      </Dialog>
    </div>
  );
}
