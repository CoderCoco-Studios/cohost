import { createContext, useCallback, useContext, useEffect, useLayoutEffect, useMemo, useRef, useState, type ReactNode, type SyntheticEvent } from "react";
import { ActionStatus } from "../components/ActionStatus";
import { Button } from "../components/Button";
import { Dialog } from "../components/Dialog";
import { Icon } from "../components/Icon";
import { useFeed, type useMute } from "../state/hooks";
import { ConfirmBars } from "./ConfirmBars";
import { useRuntime } from "./providers";

type Mute = ReturnType<typeof useMute>;
import type { ProgressRow, StackProgress } from "../state/types";
import { KIND_LABEL, outcomeWords, phaseWords, rowStateWords } from "../screens/services/model";

/** What the shell and the stack card need from the launch progress dialog: whether it is open, and a way to reopen it on the kept record. */
export interface LaunchDialogControl { open: boolean; show: () => void }

const Ctx = createContext<LaunchDialogControl>({ open: false, show: () => {} });

/** The launch progress dialog's state, for the stack card's "Last launch: details" link (DASH-HOST-UI-063). */
export function useLaunchDialog(): LaunchDialogControl { return useContext(Ctx); }

/** A row whose build or restart has finished: it reads complete, with no step (DASH-HOST-UI-055). */
const FINISHED: ReadonlySet<ProgressRow["state"]> = new Set(["pulled", "built", "cached", "done", "healthy"]);
/** The states of a row that follows its container (control-plane CTRL-STACK-024): no build step or step count is shown. */
const CONTAINER: ReadonlySet<ProgressRow["state"]> = new Set(["creating", "created", "starting", "started", "waiting", "healthy"]);

/** What the build log disclosure shows beside a control when `GET /stack/log` is answered 401 (DASH-HOST-UI-076). */
export const LOG_LOCKED = "Unlock the dashboard to copy, download or read the log as text.";

type LogControl = "Copy" | "Download .log" | "Text view";
type LogFetch = { ok: true; text: string; headers?: Headers } | { ok: false; message: string };

/** The file name in a `content-disposition` header, if it names one; as written when it is not valid percent-encoding. */
function dispositionName(header: string | null | undefined): string | undefined {
  const m = /filename\*?=(?:UTF-8'')?"?([^";]+)"?/i.exec(header ?? "");
  if (!m?.[1]) return undefined;
  try { return decodeURIComponent(m[1]); } catch { return m[1]; }
}

/**
 * The record's build log in a collapsed disclosure (DASH-HOST-UI-057): the page's one terminal (DASH-HOST-UI-072), attached to a region of
 * its own that scrolls sideways, and above it `Copy`, `Download .log` and the `Text view` toggle, each reading `GET /stack/log`
 * through the `api` module with the token the page holds, else the session cookie (DASH-HOST-UI-073 to 075). A 401 never opens the
 * Access dialog over this one: the control says to unlock and the terminal stays (DASH-HOST-UI-076). The text view is fetched when it
 * is turned on and once when the record stops running (DASH-HOST-UI-077), and follows its last line while scrolled to the bottom.
 */
// @spec DASH-HOST-UI-057, DASH-HOST-UI-073, DASH-HOST-UI-074, DASH-HOST-UI-075, DASH-HOST-UI-076, DASH-HOST-UI-077
function BuildLogPane({ p }: { p: StackProgress }) {
  const rt = useRuntime();
  const label = p.kind === "restart" ? "Output" : "Build log";
  const termRef = useRef<HTMLDivElement>(null);
  const preRef = useRef<HTMLPreElement>(null);
  const atBottom = useRef(true);
  const [textOn, setTextOn] = useState(false);
  const [text, setText] = useState("");
  const [outcome, setOutcome] = useState<Partial<Record<LogControl, string>>>({});
  const say = (c: LogControl, message: string): void => setOutcome((o) => ({ ...o, [c]: message }));

  useLayoutEffect(() => { if (termRef.current) rt.buildLog?.attach(termRef.current); }, [rt]);

  const fetchLog = useCallback(async (keepHeaders = false): Promise<LogFetch> => {
    const token = rt.access.getToken("control");
    // The held token if any, else the session cookie; never the Access dialog, which would cover this one (DASH-HOST-UI-076).
    const r = await rt.api.get<string>("/stack/log", { ...(token !== undefined ? { token } : {}), keepHeaders });
    if (r.ok) return { ok: true, text: typeof r.data === "string" ? r.data : "", headers: r.headers };
    return { ok: false, message: r.status === 401 ? LOG_LOCKED : `Failed: ${r.detail}` };
  }, [rt]);

  const copy = async (): Promise<void> => {
    say("Copy", "");
    const r = await fetchLog();
    if (!r.ok) { say("Copy", r.message); return; }
    try { await navigator.clipboard.writeText(r.text); say("Copy", "Copied"); }
    catch (err) { say("Copy", `Failed: ${err instanceof Error ? err.message : String(err)}`); }
  };

  const download = async (): Promise<void> => {
    say("Download .log", "");
    const r = await fetchLog(true);
    if (!r.ok) { say("Download .log", r.message); return; }
    const url = URL.createObjectURL(new Blob([r.text], { type: "text/plain;charset=utf-8" }));
    const a = document.createElement("a");
    a.href = url;
    a.download = dispositionName(r.headers?.get("content-disposition")) ?? `cohost-${p.kind}-${p.startedAt}.log`;
    a.click();
    setTimeout(() => URL.revokeObjectURL(url), 0);
  };

  const lastFetch = useRef(-Infinity);
  const scheduled = useRef<number | undefined>(undefined);
  const unschedule = useCallback((): void => {
    if (scheduled.current !== undefined) { rt.clearTimeout(scheduled.current); scheduled.current = undefined; }
  }, [rt]);
  useEffect(() => unschedule, [unschedule]);

  const latest = useRef(0);
  /** Fetches the text view; an answer to a request older than the newest is dropped, so it never replaces newer text. */
  const loadText = useCallback(async (): Promise<void> => {
    unschedule();
    lastFetch.current = rt.now();
    const n = ++latest.current;
    const r = await fetchLog();
    if (n !== latest.current) return;
    if (r.ok) { setText(r.text); setOutcome((o) => ({ ...o, "Text view": "" })); return; }
    setOutcome((o) => ({ ...o, "Text view": r.message }));
    if (r.message === LOG_LOCKED) setTextOn(false); // the terminal stays shown (DASH-HOST-UI-076)
  }, [fetchLog, rt, unschedule]);

  const toggleText = (): void => {
    if (textOn) { unschedule(); setTextOn(false); return; }
    atBottom.current = true;
    setTextOn(true);
    void loadText();
  };

  // While the record runs, a growth of logLines with no fetch scheduled schedules one for 2 s after the previous fetch started
  // (at once when that has passed), covering later growth: a throttle with a trailing fetch. Once more when the record stops
  // running, which replaces a scheduled fetch (DASH-HOST-UI-077).
  const wasRunning = useRef(p.running);
  const lastLines = useRef(p.logLines);
  useEffect(() => {
    const stopped = wasRunning.current && !p.running;
    const grew = p.logLines > lastLines.current;
    wasRunning.current = p.running;
    lastLines.current = p.logLines;
    if (!textOn) return;
    if (stopped) { void loadText(); return; }
    if (!p.running || !grew || scheduled.current !== undefined) return;
    const wait = lastFetch.current + 2000 - rt.now();
    if (wait <= 0) { void loadText(); return; }
    scheduled.current = rt.setTimeout(() => { scheduled.current = undefined; void loadText(); }, wait);
  }, [p.running, p.logLines, textOn, loadText, rt]);

  const follow = (): void => {
    const el = preRef.current;
    if (el && atBottom.current) el.scrollTop = el.scrollHeight;
  };
  useLayoutEffect(follow, [text, textOn]);
  const onScroll = (): void => {
    const el = preRef.current;
    if (el) atBottom.current = el.scrollHeight - el.scrollTop - el.clientHeight < 8;
  };
  const onToggle = (e: SyntheticEvent<HTMLDetailsElement>): void => { if (e.currentTarget.open) follow(); };
  const status = (c: LogControl) => <span className="small launch-log-outcome" role="status" data-outcome={c}>{outcome[c] ?? ""}</span>;

  return (
    <details className="launch-log" onToggle={onToggle}>
      <summary>{`${label} (${p.logLines} ${p.logLines === 1 ? "line" : "lines"})`}</summary>
      <div className="row launch-log-controls">
        <Button size="sm" onClick={() => void copy()}>Copy</Button>{status("Copy")}
        <Button size="sm" onClick={() => void download()}>Download .log</Button>{status("Download .log")}
        <Button size="sm" aria-pressed={textOn} onClick={toggleText}>Text view</Button>{status("Text view")}
      </div>
      <div ref={termRef} className="launch-term" hidden={textOn} />
      {textOn ? <pre ref={preRef} className="launch-pre launch-text" tabIndex={0} aria-label={`${label}, as text`} onScroll={onScroll}>{text}</pre> : null}
    </details>
  );
}

/** A byte count in base-1000 units: `B` whole, then `kB`, `MB`, `GB` with one decimal (DASH-HOST-UI-055). */
export function byteSize(n: number): string {
  const units = ["kB", "MB", "GB", "TB"];
  if (n < 1000) return `${Math.max(0, Math.round(n))} B`;
  let v = n / 1000;
  let i = 0;
  while (v >= 1000 && i < units.length - 1) { v /= 1000; i++; }
  return `${v.toFixed(1)} ${units[i]}`;
}

function RowView({ r, ended }: { r: ProgressRow; ended: boolean }) {
  // A started container may still become healthy while the action runs; once it has finished ok, started is where it ends.
  const finished = FINISHED.has(r.state) || (r.state === "started" && ended);
  const steps = !finished && !CONTAINER.has(r.state);
  const step = steps && r.step !== undefined && r.of !== undefined ? `step ${r.step} of ${r.of}` : "";
  const count = finished ? "complete" : steps && r.total ? `${r.done ?? 0}/${r.total} steps${r.cached ? `, ${r.cached} cached` : ""}` : "";
  // A pull's bytes (DASH-HOST-UI-055): a bar with both sizes as text, so the bar never carries the amount alone.
  const amount = r.state === "pulling" && r.size ? `${byteSize(r.downloaded ?? 0)} of ${byteSize(r.size)}` : "";
  return (
    <tr className={r.state === "failed" ? "launch-row svc-attn" : "launch-row"}>
      <th scope="row"><span className="mono">{r.service}</span></th>
      <td><span className={`launch-st launch-st-${r.state}`}>{rowStateWords(r.state)}</span></td>
      <td>
        <div className="launch-step">
          {step ? <span>{step}</span> : null}
          {r.current && (r.state === "building" || r.state === "pulling") ? <span className="mono small muted launch-current" title={r.current}>{r.current}</span> : null}
          {r.detail ? <span className="small">{r.detail}</span> : null}
        </div>
      </td>
      <td className="small muted">
        {amount ? (
          <span className="launch-pull">
            <progress value={r.downloaded ?? 0} max={r.size} aria-label={`${r.service} downloaded: ${amount}`} />
            <span>{amount}</span>
          </span>
        ) : count}
      </td>
    </tr>
  );
}

/**
 * The record's body: the outcome, with the phase while it pulls (DASH-HOST-UI-085), the rows in their fixed-height region, the failure
 * and the log (DASH-HOST-UI-055 to 057, DASH-HOST-UI-064).
 */
function Progress({ p, alert, phase }: { p: StackProgress; alert: boolean; phase?: string }) {
  return (
    <>
      <p className="launch-outcome" tabIndex={-1} data-autofocus><strong>{KIND_LABEL[p.kind]}</strong>{` ${outcomeWords(p)}`}{phase === "pulling" ? ` · ${phaseWords(phase)}` : ""}</p>
      <div className="launch-rows">
        <table className="launch-table" aria-label={`${KIND_LABEL[p.kind]} services`}>
          <thead><tr><th scope="col">Service</th><th scope="col">State</th><th scope="col">Step</th><th scope="col">Progress</th></tr></thead>
          <tbody>{p.rows.map((r) => <RowView key={r.service} r={r} ended={!p.running && p.ok === true} />)}</tbody>
        </table>
      </div>
      {p.failure ? (
        <div role={alert ? "alert" : "status"} className="launch-failure">
          <p>{p.failure.service ? <><span className="mono">{p.failure.service}</span>{p.kind === "restart" ? " failed to restart." : " failed to build."}</> : `${KIND_LABEL[p.kind]} failed.`}</p>
          <pre className="launch-pre">{p.failure.lines.join("\n")}</pre>
        </div>
      ) : null}
      <BuildLogPane p={p} />
    </>
  );
}

/**
 * The launch progress dialog, owned by the operator shell so it covers every operator screen and survives a change of route
 * (the sink view renders no shell, so never shows it). It is driven by the `stack-progress` record alone: open whenever the
 * record runs, which a page loaded or reloaded mid-action, or another tab, receives on connect; not dismissible until the
 * action ends; then it shows the outcome and closes on request. A record that had ended before this page saw it running opens
 * nothing, but the stack card's link reopens it on the kept record. The failure is an alert only when this page saw the action
 * running and then fail and has not closed it since.
 */
// @spec DASH-HOST-UI-055, DASH-HOST-UI-056, DASH-HOST-UI-057, DASH-HOST-UI-060, DASH-HOST-UI-061, DASH-HOST-UI-062, DASH-HOST-UI-063, DASH-HOST-UI-064, DASH-HOST-UI-069, DASH-HOST-UI-070, DASH-HOST-UI-085
export function LaunchDialogHost({ mute, children }: { /** The shell's mute state, shared with the header and the `m` shortcut. */ mute: Mute; children?: ReactNode }) {
  const p = useFeed((f) => f.progress);
  const actionStart = useFeed((f) => f.stack?.action?.startedAt);
  const actionPhase = useFeed((f) => f.stack?.action?.phase);
  const offline = useFeed((f) => f.stoppedAt !== undefined);
  const sawRunning = useRef<number | null>(null);
  const [closed, setClosed] = useState<number | null>(null);
  const [reopened, setReopened] = useState<number | null>(null);
  // Running only while the server still reports the action the record belongs to (DASH-HOST-UI-060). This gates opening and
  // dismissal only: the title and outcome follow the record, since at an action's end the `stack` message without the action
  // arrives before the final record, whose `ok` is not known until then.
  const running = p !== null && p.running && actionStart === p.startedAt;
  if (running) sawRunning.current = p.startedAt;
  const key = p?.startedAt ?? null;
  const open = p !== null && (running || reopened === key || (sawRunning.current === key && closed !== key));
  const close = useCallback(() => { setClosed(key); setReopened(null); }, [key]);
  const show = useCallback(() => setReopened(key), [key]);
  const control = useMemo(() => ({ open, show }), [open, show]);
  const alert = p !== null && p.failure !== undefined && !p.running && sawRunning.current === key && reopened !== key;
  const title = p ? `${KIND_LABEL[p.kind]} ${outcomeWords(p)}` : "";
  return (
    <Ctx.Provider value={control}>
      {children}
      <Dialog open={open} title={title} className="launch-dialog" dismissible={!running} muteShortcut onClose={close}
        footer={p && !running ? <Button onClick={close}>Close</Button> : undefined}>
        {offline ? <p className="note note-warn small" role="status">Live updates stopped. What this shows may be out of date until the dashboard reconnects.</p> : null}
        {p ? <Progress p={p} alert={alert} phase={running ? actionPhase : undefined} /> : null}
        <div className="row launch-mute">
          <Button aria-pressed={mute.muted} busy={mute.pending} onClick={() => void mute.toggle()}><Icon name="mic" /><span className="btn-text">{mute.label}</span></Button>
          <ActionStatus state={mute.action.state} onDismiss={mute.action.dismiss} />
        </div>
        <ConfirmBars />
      </Dialog>
    </Ctx.Provider>
  );
}

/** The tool confirmation bars between the header and the screen, except while the launch progress dialog holds them (DASH-HOST-UI-069). */
export function ShellConfirmBars() {
  return useLaunchDialog().open ? null : <ConfirmBars />;
}
