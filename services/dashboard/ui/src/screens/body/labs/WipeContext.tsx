import { useState } from "react";
import { ActionStatus } from "../../../components/ActionStatus";
import { Button } from "../../../components/Button";
import { ConfirmDialog } from "../../../components/Dialog";
import { useAction, useApi } from "../../../state/hooks";

/**
 * The Short-term memory lab's Wipe context section, a danger button. The button opens a confirmation dialog that says what is lost; only its
 * confirm button sends `POST /control {cmd: "forget_context"}`. A failure is shown inside the dialog, which stays open
 * (DASH-BODY-UI-028, DASH-SHELL-UI-015).
 */
// @spec DASH-BODY-UI-028, DASH-SHELL-UI-015, DASH-BODY-LAB-120
export function WipeContext() {
  const api = useApi();
  const action = useAction();
  const [open, setOpen] = useState(false);
  const failure = action.state.kind === "error" ? action.state.message : undefined;

  const wipe = async () => {
    const r = await action.run(() => api.control({ cmd: "forget_context" }, "Wipe context"), "Context wiped");
    if (r.ok) setOpen(false);
  };
  const cancel = () => { setOpen(false); action.dismiss(); };

  return (
    <section className="card lab-section" aria-labelledby="lab-wipe-h">
      <div className="card-b row wipe-row">
        <div className="grow"><h2 id="lab-wipe-h">Wipe context</h2><p className="small faint">The co-host forgets the current conversation. Viewer notes are kept.</p></div>
        <Button variant="danger" onClick={() => { action.dismiss(); setOpen(true); }}>Wipe context</Button>
        <ActionStatus state={open && failure ? { kind: "idle" } : action.state} onDismiss={action.dismiss} />
      </div>
      <ConfirmDialog open={open} title="Wipe context?" confirmLabel="Wipe context" danger busy={action.state.kind === "pending"} error={failure}
        onConfirm={() => void wipe()} onCancel={cancel}>
        <p>The co-host forgets the current conversation: what was just said and answered is gone from its short-term context. Viewer notes are kept.</p>
      </ConfirmDialog>
    </section>
  );
}
