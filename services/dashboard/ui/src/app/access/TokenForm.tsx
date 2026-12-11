import { useId, useState, type FormEvent } from "react";
import { Banner } from "../../components/Banner";
import { Button } from "../../components/Button";
import { useAccess, useApi } from "../../state/hooks";
import type { Scope } from "../../state/access";
import type { TokenKind } from "../../state/types";
import { checkToken } from "./check";
import { CopyCommand } from "./CopyCommand";
import { CONTROL_NEW, ENV_NAME, TOKEN_LABEL, UNLOCKS } from "./text";

export interface TokenFormProps {
  kind: TokenKind;
  /** The waiting action ("Restart voice"), when a request is waiting for this token. */
  action?: string;
  /** The server rejected the token this page held, so it was forgotten (DASH-SHELL-ACC-006). */
  rejected?: boolean;
  /** The token was checked and stored (and, when storage is unavailable, the operator has read the note). */
  onStored: () => void;
  onCancel: () => void;
}

type Result = { kind: "rejected" } | { kind: "failed"; message: string } | { kind: "memory" } | null;

function Checks() {
  return (
    <ul className="checks">
      <li>Copy the whole value from your password manager, with no spaces or quotes.</li>
      <li>A token set with <code>mise run config:token</code> after the one you copied replaces it: use the newest.</li>
    </ul>
  );
}

/**
 * The masked field, the instructions and the check for one token. The typed value lives only in this component's state,
 * so it is gone when the dialog closes (DASH-SHELL-ACC-012). A submitted token is trimmed and checked against the server; it is
 * stored only after the server accepted it, in this tab or, when chosen, this browser (DASH-SHELL-ACC-004, DASH-SHELL-ACC-007).
 */
// @spec DASH-SHELL-ACC-003, DASH-SHELL-ACC-004, DASH-SHELL-ACC-005, DASH-SHELL-ACC-007, DASH-SHELL-ACC-010, DASH-SHELL-ACC-012
export function TokenForm({ kind, action, rejected, onStored, onCancel }: TokenFormProps) {
  const api = useApi();
  const { access } = useAccess();
  const id = useId();
  const [typed, setTyped] = useState("");
  const [shown, setShown] = useState(false);
  const [scope, setScope] = useState<Scope>("tab");
  const [busy, setBusy] = useState(false);
  const [result, setResult] = useState<Result>(null);
  const [pasteNote, setPasteNote] = useState("");
  const label = TOKEN_LABEL[kind];
  const env = ENV_NAME[kind];

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    const token = typed.trim();
    if (token === "" || busy) return;
    setBusy(true);
    setResult(null);
    const outcome = await checkToken(api, token);
    setBusy(false);
    if (outcome.kind === "accepted") {
      access.setToken(kind, token, scope);
      if (access.state.get().memoryOnly) setResult({ kind: "memory" });
      else onStored();
      return;
    }
    setResult(outcome);
  };

  const paste = async () => {
    try {
      if (!navigator.clipboard?.readText) throw new Error("no clipboard");
      setTyped(await navigator.clipboard.readText());
      setPasteNote("");
    } catch { setPasteNote("Paste is not available here. Click the field and press Ctrl+V."); }
  };

  const stored = result?.kind === "memory";
  return (
    <form className="token-form" onSubmit={(e) => void submit(e)} noValidate>
      {action ? <p>{action} is waiting. It runs as soon as the page is unlocked.</p> : null}
      {rejected ? (
        <Banner tone="warn" title="The saved token was rejected">
          The dashboard no longer accepts the {label.toLowerCase()} this page held, so it was forgotten. Enter it again.
          <Checks />
        </Banner>
      ) : null}
      <p className="help">{UNLOCKS[kind]}</p>
      <p className="help">The <code>{env}</code> you keep in your password manager. Set a new one with <code>mise run config:token</code> on the machine that runs cohost.</p>
      <p className="help">Or open an unlock link, printed by <code>mise run app</code> in its terminal when it runs without a window (a fresh one: <code>mise run dashboard:unlock</code>): it unlocks this browser without the token.</p>

      <div>
        <label className="label" htmlFor={`${id}-field`}>{label}</label>
        <div className="secret">
          <input id={`${id}-field`} className="field" data-autofocus type={shown ? "text" : "password"} autoComplete="off" spellCheck={false} value={typed}
            aria-describedby={result && result.kind !== "memory" ? `${id}-result` : undefined} aria-invalid={result?.kind === "rejected" || result?.kind === "failed" ? true : undefined}
            readOnly={stored} onChange={(e) => setTyped(e.target.value)} />
          <Button aria-pressed={shown} onClick={() => setShown((s) => !s)}>{shown ? "Hide" : "Show"}</Button>
          <Button onClick={() => void paste()} disabled={stored}>Paste</Button>
        </div>
        <span className="help paste-note" role="status">{pasteNote}</span>
      </div>

      <fieldset className="stay">
        <legend className="label">Stay unlocked</legend>
        <label className="check"><input type="radio" name={`${id}-scope`} checked={scope === "tab"} onChange={() => setScope("tab")} disabled={stored} />This tab</label>
        <label className="check"><input type="radio" name={`${id}-scope`} checked={scope === "browser"} onChange={() => setScope("browser")} disabled={stored} />This browser</label>
        <p className="help">{scope === "browser" ? "This browser keeps the token until you lock the page, so new tabs do not ask again." : "The token is forgotten when this tab closes."}</p>
      </fieldset>

      <div id={`${id}-result`}>
        {result?.kind === "rejected" ? (
          <Banner tone="bad">
            The dashboard rejected this token. Nothing was changed.
            <Checks />
          </Banner>
        ) : null}
        {result?.kind === "failed" ? <Banner tone="bad">The token could not be checked: {result.message}. Nothing was changed.</Banner> : null}
        {result?.kind === "memory" ? (
          <Banner tone="warn" title="Unlocked for this page only">
            This browser blocks storage, so the token is kept in memory and you will be asked for again after a reload.
          </Banner>
        ) : null}
      </div>

      <details open={!!action || undefined} className="find">
        <summary>Where do I find it?</summary>
        <p className="help">The installer printed it once and asked you to keep it in your password manager. If it is lost, set a new one: in the cohost folder, run this command and keep what it prints.</p>
        <CopyCommand text={CONTROL_NEW} />
      </details>

      <details className="where">
        <summary>Where these are set</summary>
        <p className="help">
          <code>--host</code> (the address other machines reach the dashboard at) and <code>--advanced</code> (Redis and Postgres
          can be restarted and stopped here) are flags of <code>mise run app</code>. The dashboard reads them once when it
          starts, so each is changed by restarting it with or without the flag; neither is on the Settings screen. The token is set with
          <code> mise run config:token</code> and takes effect at once; it ends every unlocked browser session.
          This dialog never sets anything: it only checks a token you paste and remembers it for this page.
        </p>
      </details>

      <div className="row form-actions">
        {stored ? (
          <Button type="button" variant="primary" onClick={onStored}>Continue</Button>
        ) : (
          <>
            <Button type="submit" variant="primary" busy={busy} disabled={typed.trim() === ""}>{result?.kind === "rejected" ? "Try again" : action ? `Unlock and ${action.charAt(0).toLowerCase()}${action.slice(1)}` : "Unlock"}</Button>
            <Button onClick={onCancel}>Cancel</Button>
          </>
        )}
        <span className="sr-only" role="status">{busy ? `Checking the ${env}` : ""}</span>
      </div>
    </form>
  );
}
