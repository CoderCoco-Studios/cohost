import { useCallback, useEffect, useId, useRef, useState, type ReactNode } from "react";
import { Banner } from "../../components/Banner";
import { Button } from "../../components/Button";
import { ConfirmDialog } from "../../components/Dialog";
import { TextField } from "../../components/Field";
import { FilePicker } from "../../components/FilePicker";
import { PageHeading } from "../../components/PageHeading";
import { Shown } from "../../components/Shown";
import { ErrorState, LoadingState } from "../../components/StateBlocks";
import { Switch } from "../../components/Switch";
import type { ApiResult } from "../../state/api";
import { useApi } from "../../state/hooks";
import { askForRecoveryKey, recoveryKeyConfirmed, recoveryKeySignals } from "../../state/recoveryKey";
import { useStore } from "../../state/store";
import { useSettings } from "./store";

/** The Store page's place in the Settings screen's routes (`#settings/store`). */
export const STORE = "store";
/** The largest file an import reads, and the shortest passphrase of an export with credentials (DASH-SET-STORE-006, -007). */
export const IMPORT_MAX_BYTES = 1024 * 1024;
export const MIN_PASSPHRASE = 12;
const ROTATE_PHRASE = "rotate key";
const DELETE_PHRASE = "delete credentials";
const ELSEWHERE = "The key is shown in the cohost app's window, on the machine cohost runs on.";

/** `GET /store` (DASH-SET-STORE-001). */
export interface StoreInfo {
  revision: string;
  problems: { path: string | null; message: string }[];
  backups: { name: string; time: string }[];
  recoveryKeyUnconfirmed: boolean;
  listenerKeySet: boolean;
  secretsSet: number;
}

/** What an import would change (DASH-SET-STORE-005): names and paths, never a value. */
export interface ImportPlan {
  sections: { added: string[]; changed: string[]; removed: string[] };
  documents: { added: string[]; changed: string[]; removed: string[] };
  secrets: string[];
  notes: string[];
}

type Replaced = { ok: true; restart: string[]; again: boolean };
type Failed = Extract<ApiResult<unknown>, { ok: false }>;

export interface StorePageProps {
  /** Reloads the page once the dashboard has started again in another mode. */
  reload?: () => void;
  /** Saves `text` as the file `name` through the browser's download. */
  save?: (name: string, text: string) => void;
  now?: () => Date;
  /** The time between two looks for the dashboard that is starting again. */
  pollMs?: number;
}

const failure = (r: Failed): string => (r.locked ? "Not done: the dashboard is locked." : r.status === 0 ? r.detail : `${r.status} ${r.detail}`);

function saveAsDownload(name: string, text: string): void {
  const url = URL.createObjectURL(new Blob([text], { type: "application/yaml;charset=utf-8" }));
  const a = document.createElement("a");
  a.href = url;
  a.download = name;
  document.body.append(a);
  a.click();
  a.remove();
  URL.revokeObjectURL(url);
}

/** `cohost-export-<yyyymmdd>.yaml`, the day being the browser's. */
export function exportName(day: Date): string {
  const two = (n: number): string => String(n).padStart(2, "0");
  return `cohost-export-${day.getFullYear()}${two(day.getMonth() + 1)}${two(day.getDate())}.yaml`;
}

/**
 * The text of a file picked for an import, or why it is refused: larger than 1 MiB, or bytes that are not valid UTF-8 under a
 * strict decode that keeps a byte order mark (DASH-SET-STORE-006).
 */
// @spec DASH-SET-STORE-006
export async function readImportFile(file: Blob): Promise<{ ok: true; text: string } | { ok: false; why: string }> {
  if (file.size > IMPORT_MAX_BYTES) return { ok: false, why: "The file is larger than 1 MiB, so it was not read. An export is far smaller." };
  const bytes = new Uint8Array(await file.arrayBuffer());
  try { return { ok: true, text: new TextDecoder("utf-8", { fatal: true, ignoreBOM: true }).decode(bytes) }; }
  catch { return { ok: false, why: "The file is not valid UTF-8 text, so it was not sent. Pick a file the Export button saved." }; }
}

function Part({ title, children }: { title: string; children: ReactNode }) {
  const id = useId();
  return <section className="card stack-y" aria-labelledby={id}><h2 id={id}>{title}</h2>{children}</section>;
}

const names = (list: string[]): string => (list.length === 0 ? "none" : list.join(", "));

/**
 * The Store page of the Settings screen (design: The Store screen): every operation on the settings store that is not a single
 * setting. A passphrase, an export's text and an import's text live in this component's state while their control is open and
 * nowhere else: nothing here writes to storage or the console (DASH-SET-STORE-007).
 */
// @spec DASH-SET-STORE-006, DASH-SET-STORE-007, DASH-SET-STORE-009, DASH-SET-STORE-010, DASH-SET-STORE-011, DASH-SET-STORE-012
export function StorePage({ reload = () => location.reload(), save = saveAsDownload, now = () => new Date(), pollMs = 2000 }: StorePageProps) {
  const api = useApi();
  const settings = useSettings();
  const [info, setInfo] = useState<StoreInfo | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [owner, setOwner] = useState(false);
  const [busy, setBusy] = useState<string | null>(null);
  const [errors, setErrors] = useState<Record<string, string>>({});
  const [notes, setNotes] = useState<Record<string, string>>({});
  /** The dashboard is starting again in setup mode or config recovery mode; the page follows it. */
  const [again, setAgain] = useState(false);
  const live = useRef(true);
  useEffect(() => { live.current = true; return () => { live.current = false; }; }, []);

  const fail = (part: string, message: string | undefined): void => setErrors((e) => { const next = { ...e }; if (message) next[part] = message; else delete next[part]; return next; });
  const note = (part: string, message: string | undefined): void => setNotes((n) => { const next = { ...n }; if (message) next[part] = message; else delete next[part]; return next; });

  const load = useCallback(async (): Promise<void> => {
    const r = await api.get<StoreInfo>("/store");
    if (!live.current) return;
    if (r.ok) { setInfo(r.data); setLoadError(null); } else setLoadError(failure(r));
  }, [api]);
  useEffect(() => {
    void load();
    void api.controlInfo().then((c) => { if (live.current && c.ok) setOwner(c.data.owner); });
  }, [api, load]);

  // The dashboard starts again after a restore or an import it cannot run on: the page reloads once the new mode answers.
  useEffect(() => {
    if (!again) return;
    let looks = 0;
    const id = setInterval(() => {
      looks += 1;
      void Promise.all([api.get<{ active: boolean }>("/setup"), api.get<{ active: boolean }>("/recovery")]).then(([s, r]) => {
        if (!live.current) return;
        if ((s.ok && s.data.active) || (r.ok && r.data.active) || looks >= 15) { clearInterval(id); reload(); }
      });
    }, pollMs);
    return () => clearInterval(id);
  }, [again, api, reload, pollMs]);

  /** After a restore or an import: the units to restart, and either the page's settings read again or the wait for the new mode. */
  const replaced = (part: string, answer: Replaced, done: string): void => {
    settings.offerRestart(answer.restart);
    if (answer.again) { setAgain(true); return; }
    note(part, done);
    for (const path of Object.keys(settings.state.get().sections)) void settings.loadSection(path);
    void load();
  };

  // ------------------------------------------------------------------------------------------------------------ backups
  const [restoring, setRestoring] = useState<{ name: string; time: string } | null>(null);
  const backUp = async (): Promise<void> => {
    setBusy("backup"); fail("backups", undefined); note("backups", undefined);
    const r = await api.post<{ ok: true; name: string; backups: StoreInfo["backups"] }>("/store/backups", {}, { auth: "control", action: "Back up the settings store" });
    setBusy(null);
    if (!r.ok) { fail("backups", failure(r)); return; }
    setInfo((i) => (i ? { ...i, backups: r.data.backups } : i));
    note("backups", "Backed up.");
  };
  const restore = async (): Promise<void> => {
    if (!restoring) return;
    setBusy("restore"); fail("restore", undefined);
    const r = await api.post<Replaced>("/store/restore", { backup: restoring.name }, { auth: "control", action: "Restore a backup of the settings store" });
    setBusy(null);
    if (!r.ok) { fail("restore", failure(r)); return; }
    setRestoring(null);
    replaced("backups", r.data, `Restored the backup of ${restoring.time}.`);
  };

  // ------------------------------------------------------------------------------------------------------------- export
  const [withSecrets, setWithSecrets] = useState(false);
  const [pass, setPass] = useState("");
  const [passAgain, setPassAgain] = useState("");
  const passProblem = !withSecrets ? undefined
    : [...pass].length < MIN_PASSPHRASE ? `The passphrase must be at least ${MIN_PASSPHRASE} characters long.`
    : pass !== passAgain ? "The two passphrases differ." : undefined;
  const exportNow = async (): Promise<void> => {
    setBusy("export"); fail("export", undefined); note("export", undefined);
    const r = await api.post<{ ok: true; text: string }>("/store/export", withSecrets ? { secrets: true, passphrase: pass } : { secrets: false }, { auth: "control", action: "Export the settings" });
    setBusy(null);
    if (!r.ok) { fail("export", failure(r)); return; }
    const name = exportName(now());
    save(name, r.data.text);
    setPass(""); setPassAgain("");
    note("export", `Saved as ${name}.`);
  };

  // ------------------------------------------------------------------------------------------------------------- import
  const [picked, setPicked] = useState<{ name: string; text: string } | null>(null);
  const [plan, setPlan] = useState<{ etag: string; plan: ImportPlan } | null>(null);
  const [importPass, setImportPass] = useState("");
  const [needsPass, setNeedsPass] = useState(false);
  const [changed, setChanged] = useState(false);
  const [issues, setIssues] = useState<{ path: string; message: string }[]>([]);
  const importFailed = (r: Failed): void => {
    const list = (r.data as { issues?: { path: string; message: string }[] } | undefined)?.issues;
    if (r.status === 400 && Array.isArray(list)) {
      setIssues(list);
      if (list.some((i) => i.path === "secrets")) setNeedsPass(true);
    } else fail("import", failure(r));
  };
  const dryRun = async (text: string, passphrase: string): Promise<void> => {
    setBusy("plan"); fail("import", undefined); note("import", undefined); setIssues([]); setChanged(false); setPlan(null);
    const r = await api.post<{ ok: true; etag: string; plan: ImportPlan }>("/store/import", { text, dryRun: true, ...(passphrase ? { passphrase } : {}) }, { auth: "control", action: "Plan an import of settings" });
    setBusy(null);
    if (!r.ok) { importFailed(r); return; }
    setPlan({ etag: r.data.etag, plan: r.data.plan });
    if (r.data.plan.secrets.length > 0) setNeedsPass(true);
  };
  const pick = async (file: File | null): Promise<void> => {
    setPicked(null); setPlan(null); setIssues([]); setChanged(false); setNeedsPass(false); setImportPass(""); fail("import", undefined); note("import", undefined);
    if (!file) return;
    const read = await readImportFile(file);
    if (!read.ok) { fail("import", read.why); return; }
    setPicked({ name: file.name, text: read.text });
    await dryRun(read.text, "");
  };
  const importNow = async (): Promise<void> => {
    if (!picked || !plan) return;
    setBusy("import"); fail("import", undefined); setIssues([]);
    const r = await api.post<Replaced>("/store/import", { text: picked.text, dryRun: false, etag: plan.etag, ...(importPass ? { passphrase: importPass } : {}) }, { auth: "control", action: "Import settings" });
    setBusy(null);
    if (!r.ok) {
      if (r.status === 409) { setChanged(true); setPlan(null); } else importFailed(r);
      return;
    }
    setPicked(null); setPlan(null); setImportPass(""); setNeedsPass(false);
    replaced("import", r.data, "Imported.");
  };

  // --------------------------------------------------------------------------------------------------------------- keys
  const [recoveryKey, setRecoveryKey] = useState<string | null>(null);
  const showKey = useCallback(async (): Promise<void> => {
    setBusy("key"); fail("key", undefined);
    const r = await api.get<{ ok: true; recoveryKey: string }>("/store/recovery-key");
    if (!live.current) return;
    setBusy(null);
    if (r.ok) setRecoveryKey(r.data.recoveryKey); else fail("key", failure(r));
  }, [api]);
  // The banner's "Show the recovery key" opens the key here (DASH-HOST-RCV-029): a request made before this page opened counts.
  const asked = useStore(recoveryKeySignals, (s) => s.show);
  const answered = useRef(0);
  useEffect(() => {
    if (!owner || asked === answered.current) return;
    answered.current = asked;
    void showKey();
  }, [asked, owner, showKey]);
  const markSaved = async (): Promise<void> => {
    setBusy("saved"); fail("key", undefined);
    const r = await api.post("/recovery/key-confirmed", undefined, { auth: "control", action: "Confirm the recovery key is saved" });
    setBusy(null);
    if (!r.ok) { fail("key", failure(r)); return; }
    recoveryKeyConfirmed();
    setInfo((i) => (i ? { ...i, recoveryKeyUnconfirmed: false } : i));
  };

  const [rotating, setRotating] = useState(false);
  const [rotateText, setRotateText] = useState("");
  const rotate = async (): Promise<void> => {
    setBusy("rotate"); fail("rotate", undefined); note("rotate", undefined);
    const r = await api.post<{ ok: true }>("/store/rotate-key", { confirm: ROTATE_PHRASE });
    setBusy(null);
    if (!r.ok) { fail("rotate", failure(r)); return; }
    setRotating(false); setRotateText("");
    note("rotate", "The master key was rotated. Save the new recovery key, shown above.");
    setInfo((i) => (i ? { ...i, recoveryKeyUnconfirmed: true } : i));
    await showKey();
  };

  const [deleteText, setDeleteText] = useState("");
  const deleteCredentials = async (): Promise<void> => {
    setBusy("delete"); fail("credentials", undefined); note("credentials", undefined);
    const r = await api.post<{ ok: true; restart: string[] }>("/store/reset-credentials", { confirm: DELETE_PHRASE }, { auth: "control", action: "Delete every stored credential" });
    setBusy(null);
    if (!r.ok) { fail("credentials", failure(r)); return; }
    setDeleteText(""); setRecoveryKey(null);
    settings.offerRestart(r.data.restart);
    note("credentials", "Every stored credential was deleted. Set them again on the Settings screen.");
    for (const path of Object.keys(settings.state.get().sections)) void settings.loadSection(path);
    void load();
  };

  const [listenerKey, setListenerKey] = useState<string | null>(null);
  const showListenerKey = async (): Promise<void> => {
    setBusy("listener"); fail("listener", undefined);
    const r = await api.get<{ ok: true; listenerKey: string }>("/store/listener-key", { auth: "control", action: "Show the ears listener key" });
    setBusy(null);
    if (r.ok) setListenerKey(r.data.listenerKey); else fail("listener", failure(r));
  };

  const errorOf = (part: string): ReactNode => (errors[part] ? <p className="action-error" role="alert">{errors[part]}</p> : null);
  const status = (part: string): ReactNode => <span className="help" role="status">{notes[part] ?? ""}</span>;
  const off = busy !== null || again;

  if (!info) {
    return <><PageHeading>Store</PageHeading>{loadError ? <ErrorState message={`Could not read the settings store's state: ${loadError}`} onRetry={() => void load()} /> : <LoadingState label="Reading the settings store…" />}</>;
  }
  return (
    <>
      <PageHeading>Store</PageHeading>
      <p className="help">Backups, export and import of the settings store, and its keys. A single setting is changed on its own page.</p>
      {again ? (
        <Banner tone="warn" title="cohost is starting again">
          <p>The settings that came back cannot run the dashboard as they are: it has no control token, or a setting needs fixing. The dashboard is starting again and this page reloads when it answers.</p>
        </Banner>
      ) : null}

      <Part title="Check">
        {info.problems.length === 0 ? <p>The settings store has no problem.</p> : (
          <ul>{info.problems.map((p, i) => <li key={i}>{p.path ? <><code className="mono">{p.path}</code>: </> : null}{p.message}</li>)}</ul>
        )}
        {loadError ? <p className="action-error" role="alert">{`The check could not be made again: ${loadError}`}</p> : null}
        <div className="row"><Button size="sm" disabled={off} onClick={() => void load()}>Check again</Button></div>
      </Part>

      <Part title="Backups">
        {info.backups.length === 0 ? <p>No backup yet. One is taken each day cohost starts, and before a restore, an import or a credential reset.</p> : (
          <ul className="plain stack-y">
            {info.backups.map((b) => (
              <li key={b.name} className="row">
                <time dateTime={b.time}>{b.time}</time>
                <Button size="sm" disabled={off} aria-label={`Restore the backup of ${b.time}`} onClick={() => { fail("restore", undefined); setRestoring(b); }}>Restore</Button>
              </li>
            ))}
          </ul>
        )}
        <div className="row"><Button busy={busy === "backup"} disabled={off} onClick={() => void backUp()}>Back up now</Button>{status("backups")}</div>
        {errorOf("backups")}
        <ConfirmDialog open={restoring !== null} title="Restore this backup?" confirmLabel="Restore" danger busy={busy === "restore"} error={errors.restore}
          onConfirm={() => void restore()} onCancel={() => setRestoring(null)}>
          <p>{`Every setting, credential and key becomes that of the backup taken at ${restoring?.time ?? ""}. A backup of the store as it is now is taken first.`}</p>
          <p>The control token and every browser session become those of the backup: a token set since then stops working, and browsers unlocked since then are locked.</p>
        </ConfirmDialog>
      </Part>

      <Part title="Export">
        <p className="help">The export is one file with every setting, the personality and the emotion map. It is saved by this browser, on the machine the browser runs on.</p>
        <Switch label="Include credentials" checked={withSecrets} disabled={off} onChange={(v) => { setWithSecrets(v); setPass(""); setPassAgain(""); }} />
        {withSecrets ? (
          <>
            <TextField label="Passphrase" type="password" autoComplete="new-password" value={pass} onChange={setPass}
              help={`At least ${MIN_PASSPHRASE} characters. The credentials are encrypted under it: without it they cannot be imported.`} />
            <TextField label="Passphrase again" type="password" autoComplete="new-password" value={passAgain} onChange={setPassAgain}
              error={pass !== "" && passAgain !== "" ? passProblem : undefined} />
          </>
        ) : null}
        <div className="row"><Button busy={busy === "export"} disabled={off || passProblem !== undefined} onClick={() => void exportNow()}>Export</Button>{status("export")}</div>
        {errorOf("export")}
      </Part>

      <Part title="Import">
        <p className="help">An import replaces every setting with the file's. Nothing is changed until you have seen what it would change and pressed Import.</p>
        <FilePicker id="store-import-file" accept=".yaml,.yml,text/yaml" aria-label="Export file to import" onChange={(f) => void pick(f)} />
        {busy === "plan" ? <p className="help" role="status">Working out what the import would change…</p> : null}
        {issues.length > 0 ? (
          <div className="action-error" role="alert">
            <p>The file was refused and nothing was changed:</p>
            <ul>{issues.map((i, n) => <li key={n}>{i.path ? <><code className="mono">{i.path}</code>: </> : null}{i.message}</li>)}</ul>
          </div>
        ) : null}
        {picked && needsPass ? (
          <TextField label="Passphrase of the export" type="password" autoComplete="off" value={importPass} onChange={setImportPass}
            help="The file holds credentials, encrypted under the passphrase it was exported with." />
        ) : null}
        {plan && picked ? (
          <div className="stack-y" data-testid="import-plan">
            <h3>{`What importing ${picked.name} would change`}</h3>
            <dl className="kv">
              <dt>Sections added</dt><dd>{names(plan.plan.sections.added)}</dd>
              <dt>Sections changed</dt><dd>{names(plan.plan.sections.changed)}</dd>
              <dt>Sections removed</dt><dd>{names(plan.plan.sections.removed)}</dd>
              <dt>Documents added</dt><dd>{names(plan.plan.documents.added)}</dd>
              <dt>Documents changed</dt><dd>{names(plan.plan.documents.changed)}</dd>
              <dt>Documents removed</dt><dd>{names(plan.plan.documents.removed)}</dd>
              <dt>Credentials set</dt><dd>{names(plan.plan.secrets)}</dd>
            </dl>
            {plan.plan.notes.length > 0 ? <ul>{plan.plan.notes.map((n, i) => <li key={i}>{n}</li>)}</ul> : null}
          </div>
        ) : null}
        {changed ? <Banner tone="warn" title="The settings changed since the plan was made" actions={<Button disabled={off || !picked} onClick={() => { if (picked) void dryRun(picked.text, importPass); }}>Plan again</Button>}><p>Nothing was imported. Make the plan again to see what the import would change now.</p></Banner> : null}
        <div className="row">
          {picked && !plan && !changed && busy !== "plan" ? <Button disabled={off} onClick={() => void dryRun(picked.text, importPass)}>Plan again</Button> : null}
          <Button variant="primary" busy={busy === "import"} disabled={off || !plan || (needsPass && importPass === "")} onClick={() => void importNow()}>Import</Button>
          {status("import")}
        </div>
        {errorOf("import")}
      </Part>

      <Part title="Recovery key">
        <p>The recovery key is the text of the store's master key file. It is the only way to read the stored credentials again if that file is lost, so keep it in your password manager.</p>
        {owner ? (
          <>
            {recoveryKey !== null ? <Shown label="Recovery key" value={recoveryKey} onHide={() => setRecoveryKey(null)} />
              : <div className="row"><Button busy={busy === "key"} disabled={off} onClick={() => void showKey()}>Show</Button></div>}
            {info.recoveryKeyUnconfirmed ? <div className="row"><Button busy={busy === "saved"} disabled={off} onClick={() => void markSaved()}>I have saved it</Button></div> : null}
            {errorOf("key")}
          </>
        ) : <p className="help">{ELSEWHERE}</p>}
      </Part>

      <Part title="Master key">
        <p className="help">The master key encrypts every stored credential. Rotating it makes a new one and encrypts them again; no credential changes and nothing restarts.</p>
        {owner ? (
          rotating ? (
            <>
              <p>The old recovery key stops working for new backups; backups taken before now still need it. The new recovery key must be saved: it is shown here once the key is rotated.</p>
              <TextField label={`Type "${ROTATE_PHRASE}" to confirm`} value={rotateText} onChange={setRotateText} autoComplete="off" spellCheck={false} />
              <div className="row">
                <Button variant="danger" busy={busy === "rotate"} disabled={off || rotateText !== ROTATE_PHRASE} onClick={() => void rotate()}>Rotate the master key</Button>
                <Button disabled={off} onClick={() => { setRotating(false); setRotateText(""); }}>Cancel</Button>
              </div>
            </>
          ) : <div className="row"><Button disabled={off} onClick={() => setRotating(true)}>Rotate the master key</Button>{status("rotate")}</div>
        ) : <p className="help">The master key is rotated in the cohost app's window, on the machine cohost runs on.</p>}
        {errorOf("rotate")}
      </Part>

      <Part title="Credentials">
        <p>{`The store holds ${info.secretsSet} ${info.secretsSet === 1 ? "credential" : "credentials"}.`}</p>
        <p className="help">Deleting them is for a clean slate, or a lost key. Every credential must then be set again on the Settings screen. A backup is taken first, every browser session ends, and a new recovery key is made, which the cohost app's window shows.</p>
        <TextField label={`Type "${DELETE_PHRASE}" to confirm`} value={deleteText} onChange={setDeleteText} autoComplete="off" spellCheck={false} />
        <div className="row"><Button variant="danger" busy={busy === "delete"} disabled={off || deleteText !== DELETE_PHRASE} onClick={() => void deleteCredentials()}>Delete every stored credential</Button>{status("credentials")}</div>
        {errorOf("credentials")}
      </Part>

      <Part title="Ears listener key">
        <p className="help">The key lets a program send audio to ears and nothing else. The desktop audio helper is given it by the app. It changes when the control token is replaced.</p>
        {listenerKey !== null ? <Shown label="Ears listener key" value={listenerKey} onHide={() => setListenerKey(null)} />
          : <div className="row"><Button busy={busy === "listener"} disabled={off} onClick={() => void showListenerKey()}>Show</Button>{info.listenerKeySet ? null : <span className="help">No key is stored yet: it is made when the control token is next used.</span>}</div>}
        {errorOf("listener")}
      </Part>
    </>
  );
}

export { askForRecoveryKey };
