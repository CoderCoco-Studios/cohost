import { memo } from "react";
import { ActionStatus } from "../../components/ActionStatus";
import { Button } from "../../components/Button";
import { Status, type StatusInfo } from "../../components/Status";
import { useAction, useApi } from "../../state/hooks";
import type { HelperEntry } from "../../state/types";
import { lifecycleResult } from "./ServiceRow";

const NA = "n/a — host process";
const NAMES: Record<string, string> = { "desktop-audio": "Desktop audio" };
const time = (ms: number) => new Date(ms).toLocaleTimeString(undefined, { hour: "numeric", minute: "2-digit", second: "2-digit" });

/** The name a helper's row carries: `Desktop audio` for `desktop-audio`, the id for any other. */
export const helperName = (id: string): string => NAMES[id] ?? id;
/** The device as the row says it: `the default output` for the empty name. */
export const deviceName = (device: string): string => (device === "" ? "the default output" : device);

/** A helper's state as a status (DASH-HOST-UI-081). */
export function helperStatus(h: Pick<HelperEntry, "state">): StatusInfo {
  switch (h.state) {
    case "running": return { status: "ok", word: "Running" };
    case "stopping": return { status: "building", word: "Stopping" };
    case "unavailable": return { status: "stopped", word: "Unavailable" };
    default: return { status: "stopped", word: "Stopped" };
  }
}

/** How the last process ended, for a `last` that is not ok: its exit code or the signal that ended it; empty for a start that failed. */
export function endedLine(last: NonNullable<HelperEntry["last"]>): string {
  if (last.exitCode !== undefined) return `exited with code ${last.exitCode}`;
  if (last.signal !== undefined) return `ended by signal ${last.signal}`;
  return "";
}

/**
 * One host helper, under the Services table's Host helpers group (DASH-HOST-UI-081): its state as a status, what it captures
 * and since when while it runs, how its last process ended while it is stopped after a failure, with that process's last
 * output in a collapsed disclosure; the stored device, which its next start captures also while a process captures another,
 * whether it starts with the app, and the link to the settings that hold both (DASH-HOST-UI-083); and Start or Stop, sent with no confirmation (DASH-HOST-UI-082).
 */
// @spec DASH-HOST-UI-081, DASH-HOST-UI-082, DASH-HOST-UI-083
export const HelperRow = memo(function HelperRow({ h }: { h: HelperEntry }) {
  const api = useApi();
  const act = useAction();
  const name = helperName(h.id);
  const info = helperStatus(h);
  const pending = act.state.kind === "pending";
  const failed = h.state === "stopped" && h.last && !h.last.ok ? h.last : undefined;
  const lines = (failed?.detail ?? "").split("\n").filter((l) => l !== "");
  const send = (op: "start" | "stop") => void act.run(async () => lifecycleResult(await api.helper(h.id, op, `${op === "start" ? "Start" : "Stop"} ${name}`)), `${op === "start" ? "Started" : "Stopped"} ${name}`);
  return (
    <tr className="svc-row svc-helper">
      <th scope="row" className="svc-name"><span className="wrap">{name}</span></th>
      <td data-label="State"><div className="svc-state"><Status status={info.status} label={info.word} /></div></td>
      <td data-label="Why">
        {h.state === "running" ? (
          <p className="svc-helper-why small">{`capturing ${deviceName(h.device)}${h.startedAt !== undefined ? ` since ${time(h.startedAt)}` : ""}`}{h.pid !== undefined ? <span className="muted">{` · pid ${h.pid}`}</span> : null}</p>
        ) : h.state === "unavailable" ? (
          <p className="svc-helper-why small">{h.detail ?? ""}</p>
        ) : failed ? (
          <>
            <p className="svc-helper-why small">{[endedLine(failed), lines.at(-1) ?? ""].filter((t) => t !== "").join(" · ")}</p>
            {lines.length > 0 ? <details className="svc-helper-last small"><summary>Last output</summary><pre className="launch-pre">{failed.detail}</pre></details> : null}
          </>
        ) : null}
        {h.id === "desktop-audio" ? (
          <p className="svc-helper-next small muted">
            {`Next start captures ${deviceName(h.storedDevice)} · ${h.autostart ? "starts with the app" : "started by hand"} · `}
            <a href="#settings/desktop_audio" aria-label={`Change the ${name} settings`}>Change</a>
          </p>
        ) : null}
      </td>
      <td data-label="Last seen"><span className="svc-age small muted">{NA}</span><span className="svc-restarts small muted" /></td>
      <td data-label="Actions">
        <div className="svc-actions">
          <div className="row">
            {h.state === "stopped" ? <Button size="sm" variant="primary" aria-label={`Start ${name}`} disabled={pending} onClick={() => send("start")}>Start</Button> : null}
            {h.state === "running" ? <Button size="sm" aria-label={`Stop ${name}`} disabled={pending} onClick={() => send("stop")}>Stop</Button> : null}
          </div>
          <ActionStatus state={act.state} onDismiss={act.dismiss} />
        </div>
      </td>
    </tr>
  );
});
