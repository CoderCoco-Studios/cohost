import { useState, type FormEvent } from "react";
import { useRuntime } from "../../../app/providers";
import { ActionStatus } from "../../../components/ActionStatus";
import { Button } from "../../../components/Button";
import { TextField } from "../../../components/Field";
import { useAction, useApi, useFeed } from "../../../state/hooks";
import { useStore } from "../../../state/store";

/** The output ids of a comma-separated field: trimmed, blanks dropped. */
export const parseRoute = (text: string): string[] => text.split(",").map((s) => s.trim()).filter(Boolean);

/** The note the Mouth lab shows while the co-host is muted or paused (DASH-LAB-019). */
export const MUTED_NOTE = "The co-host is muted. Lines you send from here are still spoken: an operator line overrides mute.";

/**
 * The Mouth lab's Give it a line section: the line field and Say on stream (Enter sends; `/` focuses the field), and the
 * "Send to specific outputs" disclosure holding the optional output ids. `POST /control {cmd: "say", text, route?}`; the field
 * clears and "Sent" shows only after a 2xx answer, a failure is an alert with the status and the server's detail and the text
 * stays (DASH-UI-015, -023). It also says when the co-host is muted or paused (an operator line is still spoken), when this
 * tab's audio is off, and when the bus is unreachable.
 */
// @spec DASH-UI-015, DASH-UI-023, DASH-NAV-003, DASH-LAB-017, DASH-LAB-019
export function SayLine({ paused = false }: { /** A pausable unit reports `paused` (MOD-PAUSE-003). */ paused?: boolean }) {
  const api = useApi();
  const action = useAction();
  const { audio } = useRuntime();
  const audioOn = useStore(audio.state, (s) => s.enabled);
  const muted = useFeed((f) => f.muted);
  const busDown = useFeed((f) => f.stack?.bus === "unreachable");
  const [text, setText] = useState("");
  const [route, setRoute] = useState("");

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    const line = text.trim();
    if (!line || action.state.kind === "pending") return;
    const ids = parseRoute(route);
    const r = await action.run(() => api.control({ cmd: "say", text: line, ...(ids.length ? { route: ids } : {}) }, "Say a line"), "Sent");
    if (r.ok) setText("");
  };

  return (
    <section className="card lab-section" aria-labelledby="lab-say-h">
      <div className="card-h"><h2 id="lab-say-h">Give it a line</h2><span className="grow" /><span className="small faint"><span className="kbd">/</span> to focus</span></div>
      <form className="card-b stack-y" onSubmit={(e) => void submit(e)}>
        <div className="row say-row">
          <TextField className="grow" label="Line for the co-host to speak" value={text} onChange={setText} data-shortcut="say" placeholder="Type a line for the co-host to speak" autoComplete="off" />
          <Button variant="primary" type="submit" busy={action.state.kind === "pending"}>Say on stream</Button>
        </div>
        <details>
          <summary>Send to specific outputs</summary>
          <div className="stack-y lab-outputs">
            <TextField label="Outputs" value={route} onChange={setRoute} placeholder="file, http" autoComplete="off"
              help="Output ids separated by commas (discord, dryrun, file, http). Leave blank to use every enabled output." />
          </div>
        </details>
        <div className="row">
          <ActionStatus state={action.state} onDismiss={action.dismiss} />
        </div>
        {muted || paused ? <p className="note note-warn">{MUTED_NOTE}</p> : null}
        {!audioOn ? <p className="help">Audio is off in this tab, so you will not hear the line here. Turn audio on in the header, or listen in the OBS sink.</p> : null}
        {busDown ? <p className="note note-bad">The bus is unreachable: the line cannot be sent until it is back.</p> : null}
      </form>
    </section>
  );
}
