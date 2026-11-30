import { useMemo, useState, type FormEvent } from "react";
import { useRuntime } from "../../../app/providers";
import { ActionStatus } from "../../../components/ActionStatus";
import { Button } from "../../../components/Button";
import { TextField } from "../../../components/Field";
import { Switch } from "../../../components/Switch";
import { OUTPUT_KINDS, parseRouting } from "./routing";
import { EXISTS, SAY_PREVIEW, WIRING } from "../wiring";
import { useAction, useApi, useFeed } from "../../../state/hooks";
import { useStore } from "../../../state/store";

/** An output kind's state in words, from mouth's heartbeat (DASH-BODY-UI-023). */
function outputWord(id: string, outputs: ReturnType<typeof parseRouting>): string {
  const o = outputs.find((x) => x.id === id);
  return !o ? "not running" : o.enabled ? "on" : "switched off";
}

/** The note the Mouth lab shows while the co-host is muted or paused (DASH-BODY-LAB-019). */
export const MUTED_NOTE = "The co-host is muted. Lines you send from here are still spoken: an operator line overrides mute.";

/**
 * The Mouth lab's Give it a line section: the line field, Preview in this tab (the line as a preview, `preview: true` and no
 * route, which the dashboard routes to this tab alone and this tab plays whatever its Audio switch says, DASH-BODY-LAB-018),
 * Say on stream (Enter sends; `/` focuses the field), and the
 * "Send to specific outputs" disclosure: one checkbox per output kind with its state, none checked for every enabled output. `POST /control {cmd: "say", id, text, route?, voice?, speed?}`
 * (the voice and speed Pick a voice holds off the saved settings),
 * the id minted and registered in the say timeline first (DASH-SAY-010); the field
 * clears and "Sent" shows only after a 2xx answer, a failure is an alert with the status and the server's detail and the text
 * stays (DASH-SHELL-UI-015, DASH-BODY-UI-023). It holds the "Audio in this tab" switch, the same state as the header's Audio button
 * (DASH-BODY-LAB-022), and says when the co-host is muted or paused (an operator line is still spoken), when the browser blocked
 * playback (DASH-BODY-UI-080), and when the bus is unreachable.
 */
// @spec DASH-SHELL-UI-015, DASH-BODY-UI-023, DASH-SHELL-NAV-003, DASH-BODY-LAB-017, DASH-BODY-LAB-018, DASH-SAY-010, DASH-SAY-017, DASH-BODY-LAB-019, DASH-BODY-LAB-022, DASH-BODY-UI-080
export function SayLine({ paused = false, overrides = {} }: {
  /** A pausable unit reports `paused` (MOD-PAUSE-003). */
  paused?: boolean;
  /** The voice and speed Pick a voice sends with each line, each only when set (DASH-BODY-LAB-011, DASH-BODY-LAB-013). */
  overrides?: { voice?: string; speed?: number };
}) {
  const api = useApi();
  const action = useAction();
  const { audio, say } = useRuntime();
  const audioOn = useStore(audio.state, (s) => s.enabled);
  const blocked = useStore(audio.state, (s) => s.blocked);
  const detail = useFeed((f) => f.services?.find((s) => s.service === "mouth")?.heartbeat?.detail);
  const outputs = useMemo(() => parseRouting(detail), [detail]);
  const muted = useFeed((f) => f.muted);
  const busDown = useFeed((f) => f.stack?.bus === "unreachable");
  const [text, setText] = useState("");
  const [chosen, setChosen] = useState<string[]>([]);
  const toggle = (id: string, on: boolean) => setChosen((c) => (on ? [...c, id] : c.filter((x) => x !== id)));

  /** Sends the line on stream, or as a preview for this tab (no route: the dashboard routes a preview to itself, DASH-SAY-007). */
  const send = async (preview: boolean) => {
    const line = text.trim();
    if (!line || action.state.kind === "pending") return;
    const ids = OUTPUT_KINDS.filter((k) => chosen.includes(k));
    // The id is minted and registered before the request, so the line's first events on /ws already match (DASH-SAY-010).
    const id = say.begin(line);
    const body = preview
      ? { cmd: "say", id, text: line, preview: true as const, ...overrides }
      : { cmd: "say", id, text: line, ...(ids.length ? { route: ids } : {}), ...overrides };
    const r = await action.run(() => api.control(body, preview ? "Preview a line" : "Say a line"), "Sent");
    if (r.ok) { say.sent(id); setText(""); }
    else say.notSent(id, r.locked ? r.detail : r.status === 0 ? r.detail : `${r.status} ${r.detail}`);
  };
  const submit = (e: FormEvent) => { e.preventDefault(); void send(false); };
  /** Preview starts the silent clip within the press, so the browser lets the preview start with audio off (DASH-SAY-025). */
  const preview = () => { audio.unlock(); void send(true); };
  const previewOffered = (WIRING.mouth ?? []).some((w) => w.call === SAY_PREVIEW && w.status === EXISTS); // DASH-BODY-LAB-003

  return (
    <section className="card lab-section" aria-labelledby="lab-say-h">
      <div className="card-h"><h2 id="lab-say-h">Give it a line</h2><span className="grow" /><span className="small faint"><span className="kbd">/</span> to focus</span></div>
      <form className="card-b stack-y" onSubmit={submit}>
        <div className="row say-row">
          <TextField className="grow" label="Line for the co-host to speak" value={text} onChange={setText} data-shortcut="say" placeholder="Type a line for the co-host to speak" autoComplete="off" />
          {previewOffered ? <Button type="button" onClick={preview} disabled={action.state.kind === "pending"}>Preview in this tab</Button> : null}
          <Button variant="primary" type="submit" busy={action.state.kind === "pending"}>Say on stream</Button>
        </div>
        <details>
          <summary>Send to specific outputs</summary>
          <fieldset className="stack-y lab-outputs">
            <legend>Outputs</legend>
            {OUTPUT_KINDS.map((id) => (
              <label key={id} className="check">
                <input type="checkbox" checked={chosen.includes(id)} onChange={(e) => toggle(id, e.target.checked)} />
                <span className="mono">{id}</span> <span className="small muted">{outputWord(id, outputs)}</span>
              </label>
            ))}
            <p className="help">{chosen.length ? `Only to: ${OUTPUT_KINDS.filter((k) => chosen.includes(k)).join(", ")}.` : "None checked: the line goes to every enabled output."}</p>
          </fieldset>
        </details>
        <div className="row">
          <ActionStatus state={action.state} onDismiss={action.dismiss} />
        </div>
        {muted || paused ? <p className="note note-warn">{MUTED_NOTE}</p> : null}
        <Switch label="Audio in this tab" checked={audioOn} onChange={(on) => (on ? audio.enable() : audio.disable())} />
        {blocked && !audioOn ? <p className="note note-warn">The browser blocked playback in this tab. Turn audio on to try again.</p> : null}
        {!audioOn ? <p className="help">Audio is off, so the line will not be heard in this tab. Turn it on here, or listen in the OBS sink.</p> : null}
        {busDown ? <p className="note note-bad">The bus is unreachable: the line cannot be sent until it is back.</p> : null}
      </form>
    </section>
  );
}
