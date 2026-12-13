// The Long-term memory lab (design: Labs, Long-term memory): what it knows about a viewer, the recall test, consolidation, re-embed.
import { useEffect, useId, useState } from "react";
import { useRuntime } from "../../../app/providers";
import type { FeedEvent } from "../../../state/types";
import { navigate } from "../../../app/routes";
import { ActionStatus } from "../../../components/ActionStatus";
import { Button } from "../../../components/Button";
import { ConfirmDialog } from "../../../components/Dialog";
import { useAction, useApi, useFeed } from "../../../state/hooks";
import { MaintenanceAction } from "../../services/MaintenanceAction";
import { LabSection, Wiring } from "./common";

/** A search whose text opens the Viewers screen filtered by it (DASH-BODY-LAB-130). */
// @spec DASH-BODY-LAB-130
function ViewerSearch() {
  const id = useId();
  const [q, setQ] = useState("");
  return (
    <LabSection title="What it knows about a viewer">
      <form role="search" className="row" onSubmit={(e) => { e.preventDefault(); if (q.trim()) navigate({ view: "viewers", q: q.trim() }); }}>
        <label className="label" htmlFor={id}>Viewer</label>
        <input id={id} type="search" className="field" value={q} onChange={(e) => setQ(e.target.value)} placeholder="A viewer's name" />
        <Button type="submit">Open in Viewers</Button>
      </form>
      <p className="lab-note">Viewer notes are behind the dashboard's token, like the Viewers screen.</p>
    </LabSection>
  );
}

/** A recall sent to memory as a `memory.recall.request`, and the reply that answers it, matched by its id (DASH-BODY-LAB-131). */
// @spec DASH-BODY-LAB-131, DASH-BODY-046
function RecallTest() {
  const api = useApi();
  const action = useAction();
  const id = useId();
  const [query, setQuery] = useState("");
  const [sent, setSent] = useState<string | null>(null);
  // The reply is held in the lab's own state, so the feed dropping it never blanks it (DASH-BODY-046).
  const { feed } = useRuntime();
  const [reply, setReply] = useState<FeedEvent | undefined>(undefined);
  useEffect(() => {
    if (!sent) return;
    setReply(feed.state.get().events.find((e) => e.type === "memory.recall.reply" && (e.data as { id?: unknown }).id === sent));
    return feed.onEvent((ev) => { if (ev.type === "memory.recall.reply" && (ev.data as { id?: unknown } | null)?.id === sent) setReply(ev); });
  }, [feed, sent]);
  const send = async () => {
    const q = query.trim();
    if (!q) return;
    const rid = crypto.randomUUID();
    setSent(rid);
    await action.run(() => api.post("/inject/event", { unit: "memory", type: "memory.recall.request", data: { id: rid, query: q } }, { auth: "control", action: "Recall test" }), "Asked memory");
  };
  const memories = Array.isArray((reply?.data as { memories?: unknown })?.memories) ? (reply!.data as { memories: { who?: unknown; text?: unknown }[] }).memories : [];
  return (
    <LabSection title="Recall test">
      <form className="row" onSubmit={(e) => { e.preventDefault(); void send(); }}>
        <label className="label" htmlFor={id}>Recall</label>
        <input id={id} className="field" type="text" value={query} onChange={(e) => setQuery(e.target.value)} placeholder="What do you remember about…" />
        <Button type="submit" busy={action.state.kind === "pending"}>Send</Button>
        <ActionStatus state={action.state} onDismiss={action.dismiss} />
      </form>
      {reply ? (
        memories.length ? <ul className="lab-list">{memories.map((m, i) => <li key={i}>{`${typeof m.who === "string" ? `${m.who}: ` : ""}${typeof m.text === "string" ? m.text : ""}`}</li>)}</ul>
          : <p>Memory answered: nothing recalled.</p>
      ) : sent ? <p className="lab-note">Waiting for memory's reply…</p> : null}
    </LabSection>
  );
}

/** Run consolidation pass, offered while no action runs and after a stop that finished ok (DASH-HOST-UI-019, DASH-BODY-LAB-132). */
// @spec DASH-BODY-LAB-132, DASH-HOST-UI-019
function Consolidation() {
  const api = useApi();
  const action = useAction();
  const stack = useFeed((f) => f.stack);
  const [asking, setAsking] = useState(false);
  const offer = stack !== null && !stack.action && stack.last?.kind === "stop" && stack.last.ok;
  const run = async () => {
    const r = await action.run(() => api.stackAction("consolidate", "Consolidation"), "Consolidation started");
    if (r.ok) setAsking(false);
  };
  return (
    <LabSection title="Consolidation">
      <p>The consolidation pass turns the day's viewer notes into lasting ones. It runs while the stack is stopped and can take up to 30 minutes.</p>
      {offer ? <div className="row"><Button onClick={() => { action.dismiss(); setAsking(true); }}>Run consolidation pass</Button><ActionStatus state={asking ? { kind: "idle" } : action.state} onDismiss={action.dismiss} /></div>
        : <p className="lab-note">Offered after the stack has been stopped.</p>}
      <ConfirmDialog open={asking} title="Run the consolidation pass?" confirmLabel="Run consolidation pass" busy={action.state.kind === "pending"}
        error={action.state.kind === "error" ? action.state.message : undefined} onConfirm={() => void run()} onCancel={() => setAsking(false)}>
        <p>The viewer-note consolidation pass runs now and can take up to 30 minutes.</p>
      </ConfirmDialog>
    </LabSection>
  );
}

// @spec DASH-BODY-LAB-130, DASH-BODY-LAB-131, DASH-BODY-LAB-132, DASH-BODY-LAB-133
export function LongTermMemoryLab() {
  return (
    <>
      <ViewerSearch />
      <RecallTest />
      <Consolidation />
      <LabSection title="Re-embed"><MaintenanceAction kind="reembed" /></LabSection>
      <Wiring id="long-term-memory" />
    </>
  );
}
