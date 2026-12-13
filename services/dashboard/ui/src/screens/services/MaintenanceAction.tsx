import { useState } from "react";
import { ActionStatus } from "../../components/ActionStatus";
import { Button } from "../../components/Button";
import { ConfirmDialog } from "../../components/Dialog";
import { memoryRunning } from "../../state/derive";
import { useAction, useApi, useFeed } from "../../state/hooks";
import { KIND_LABEL, MAINTENANCE, MEMORY_RUNNING, STARTED, blockReason, sentOutcome, type MaintenanceKind, type SentAction } from "./model";

/**
 * One of the stack card's Memory maintenance actions, offered in a lab: what it does, its button under the card's conditions
 * (shown while Docker answers; disabled while a stack action runs and, with the reason, while the memory service runs), the
 * card's confirmation dialog, the request, and the result in the card's words.
 */
// @spec DASH-BODY-LAB-111, DASH-BODY-LAB-133, DASH-HOST-UI-078, DASH-HOST-UI-079, DASH-HOST-UI-080
export function MaintenanceAction({ kind }: { kind: MaintenanceKind }) {
  const api = useApi();
  const act = useAction();
  const stack = useFeed((f) => f.stack);
  const [asking, setAsking] = useState(false);
  const [sent, setSent] = useState<SentAction | null>(null);
  const m = MAINTENANCE[kind];
  const last = stack?.last ?? null;
  const besideMemory = memoryRunning(stack) ? MEMORY_RUNNING : undefined;
  const refusal = blockReason(stack) ?? besideMemory;
  const submit = async () => {
    const before = last;
    const r = await act.run(() => api.stackAction(kind, KIND_LABEL[kind]), STARTED[kind]);
    if (r.ok) { setAsking(false); setSent({ kind, before }); }
  };
  // While the dialog is open its failure shows inside it.
  const ended = act.state.kind === "ok" ? sentOutcome(sent, last) : undefined;
  const shown = asking && act.state.kind === "error" ? { kind: "idle" as const } : ended ? { kind: "ok" as const, message: ended } : act.state;
  return (
    <>
      <p>{m.about}</p>
      {stack === null ? <p className="lab-note">Waiting for the stack status…</p>
        : !stack.docker.ok ? <p className="lab-note">Offered while Docker is available.</p>
          : (
            <div className="row">
              <Button disabled={refusal !== undefined} onClick={() => { act.dismiss(); setSent(null); setAsking(true); }}>{m.button}</Button>
              {besideMemory ? <span className="small muted">{besideMemory}</span> : null}
              <ActionStatus state={shown} onDismiss={act.dismiss} />
            </div>
          )}
      <ConfirmDialog open={asking} title={m.ask.title} confirmLabel={m.ask.confirm} disabledReason={refusal} busy={act.state.kind === "pending"}
        error={act.state.kind === "error" ? act.state.message : undefined} onConfirm={() => void submit()} onCancel={() => setAsking(false)}>
        <p>{m.ask.body}</p>
      </ConfirmDialog>
    </>
  );
}
