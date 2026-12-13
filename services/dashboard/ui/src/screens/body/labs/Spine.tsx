// The Spine lab (design: Labs, Spine): the unscoped feed sits below it; send a raw event to one part, follow one line, and
// the bus reachability and the services on the bus, and the latency report.
import { useEffect, useId, useMemo, useState } from "react";
import { ActionStatus } from "../../../components/ActionStatus";
import { Button } from "../../../components/Button";
import { Status, serviceStatus } from "../../../components/Status";
import { useAction, useApi, useFeed } from "../../../state/hooks";
import { useStore } from "../../../state/store";
import type { UnitDescriptor } from "../../../state/types";
import { kindLabel, rowText } from "../feedRows";
import type { BodyModel } from "../model";
import { sampleFor } from "../../services/samples";
import { isBusInput, unitTest } from "../../services/model";
import { formatHash } from "../../../app/routes";
import { LabSection, Wiring } from "./common";
import { Latency } from "./Latency";

/** Bus test inputs are event types (`chat.message`); the other inputs (`text`, `image`, `audio`) go through the real pipeline. */
const busInputs = (u: UnitDescriptor): string[] => unitTest(u).inputs.filter(isBusInput);

/**
 * Send a raw event to one part: a unit that declares bus test inputs, one of them, and an editable JSON sample (DASH-BODY-LAB-050).
 * It opens on the unit and type a Services test sheet link names (`pick`, DASH-BODY-UI-078); one the manifest does not offer falls
 * back to the first. Choosing a unit or type rewrites the hash's `unit` and `type` in place (no history entry), so the address
 * always names the form's choice.
 */
// @spec DASH-BODY-LAB-050, DASH-BODY-UI-078
function RawEvent({ pick }: { pick?: { unit?: string; type?: string } | undefined }) {
  const api = useApi();
  const action = useAction();
  const ids = { unit: useId(), type: useId(), json: useId() };
  const [units, setUnits] = useState<UnitDescriptor[]>([]);
  const [unit, setUnit] = useState(pick?.unit ?? "");
  const [type, setType] = useState(pick?.type ?? "");
  useEffect(() => { if (pick?.unit) setUnit(pick.unit); if (pick?.type) setType(pick.type); }, [pick?.unit, pick?.type]);
  const [text, setText] = useState("");
  useEffect(() => {
    let live = true;
    void api.manifest().then((r) => { if (live && r.ok) setUnits((r.data?.units ?? []).filter((u) => !u.infra && busInputs(u).length > 0)); });
    return () => { live = false; };
  }, [api]);
  const chosen = units.find((u) => u.id === unit) ?? units[0];
  const types = chosen ? busInputs(chosen) : [];
  const chosenType = types.includes(type) ? type : types[0] ?? "";
  useEffect(() => { setText(chosenType ? JSON.stringify(sampleFor(chosenType), null, 2) : ""); }, [chosenType]);
  /** Records a choice in the hash without a history entry or a route change: the form already shows it. */
  const remember = (u: UnitDescriptor | undefined) => {
    if (!u) return;
    const t = busInputs(u);
    const next = { unit: u.id, type: t.includes(type) ? type : t[0] };
    history.replaceState(null, "", formatHash({ view: "body", part: "spine", unit: next.unit, ...(next.type ? { type: next.type } : {}) }));
  };
  const pickUnit = (id: string) => { setUnit(id); remember(units.find((u) => u.id === id)); };
  const pickType = (t: string) => {
    setType(t);
    if (chosen) history.replaceState(null, "", formatHash({ view: "body", part: "spine", unit: chosen.id, type: t }));
  };
  const send = () => {
    if (!chosen || !chosenType) return;
    let data: unknown;
    try { data = JSON.parse(text); } catch (e) { void action.run(async () => ({ ok: false as const, status: 0, detail: `The JSON does not parse: ${e instanceof Error ? e.message : String(e)}` }), ""); return; }
    void action.run(() => api.post<{ id: string }>("/inject/event", { unit: chosen.id, type: chosenType, data }, { auth: "control", action: `Send ${chosenType} to ${chosen.id}` }),
      (d) => `Published ${chosenType} (bus id ${d?.id ?? "?"})`);
  };
  return (
    <LabSection title="Send a raw event to one part">
      {units.length === 0 ? <p className="lab-note">No unit declares a bus event as a test input, or the manifest could not be read.</p> : (
        <>
          <div><label className="label" htmlFor={ids.unit}>Unit</label>
            <select id={ids.unit} className="field" value={chosen?.id ?? ""} onChange={(e) => pickUnit(e.target.value)}>
              {units.map((u) => <option key={u.id} value={u.id}>{u.id}</option>)}
            </select></div>
          <div><label className="label" htmlFor={ids.type}>Event type</label>
            <select id={ids.type} className="field" value={chosenType} onChange={(e) => pickType(e.target.value)}>
              {types.map((t) => <option key={t} value={t}>{t}</option>)}
            </select></div>
          <div><label className="label" htmlFor={ids.json}>Data (JSON)</label>
            <textarea id={ids.json} className="field mono" rows={8} spellCheck={false} value={text} onChange={(e) => setText(e.target.value)} /></div>
          <div className="row"><Button variant="primary" onClick={send} busy={action.state.kind === "pending"}>Send</Button><ActionStatus state={action.state} onDismiss={action.dismiss} /></div>
        </>
      )}
    </LabSection>
  );
}

/** Follow one line: every event of a line id the page has received, in order, its route highlighted (DASH-BODY-LAB-051). */
// @spec DASH-BODY-LAB-051, DASH-BODY-FLOW-011
function FollowLine({ model }: { model: BodyModel }) {
  const id = useId();
  const follow = useStore(model.state, (s) => s.follow);
  const lines = useStore(model.state, (s) => s.lines);
  const events = useMemo(() => (follow ? lines[follow.trim()] ?? [] : []), [lines, follow]);
  useEffect(() => {
    model.hover(follow.trim() ? { line: follow.trim() } : undefined);
    return () => model.hover(undefined);
  }, [model, follow]);
  return (
    <LabSection title="Follow one line">
      <div><label className="label" htmlFor={id}>Line id</label>
        <input id={id} className="field mono" type="text" value={follow} onChange={(e) => model.follow(e.target.value)} autoComplete="off" spellCheck={false} /></div>
      {follow.trim() ? (
        events.length ? (
          <ol className="follow-list">{events.map((e, i) => <li key={`${e.id}-${i}`}><span className="k" title={e.type}>{kindLabel(e.type)}</span> <span className="mono small">{e.type}</span> {rowText(e)}</li>)}</ol>
        ) : <p className="lab-note">No event of this line has arrived.</p>
      ) : <p className="lab-note">Paste a line id, or press Follow on a co-host or voice row of the feed.</p>}
    </LabSection>
  );
}

/** The bus reachability and the services on the bus (DASH-BODY-LAB-052). */
// @spec DASH-BODY-LAB-052
function OnTheBus() {
  const bus = useFeed((f) => f.stack?.bus);
  const services = useFeed((f) => f.services);
  return (
    <LabSection title="On the bus">
      <p>{bus === undefined ? "Waiting for the stack status…" : <Status status={bus === "connected" ? "ok" : "bad"} label={`Bus ${bus}`} />}</p>
      <ul className="lab-list">{(services ?? []).map((s) => { const st = serviceStatus(s); return <li key={s.service}><span className="mono">{s.service}</span> <Status status={st.status} label={st.word} plain /></li>; })}</ul>
    </LabSection>
  );
}

export function SpineLab({ model, pick }: { model: BodyModel; pick?: { unit?: string; type?: string } | undefined }) {
  return (
    <>
      <RawEvent pick={pick} />
      <FollowLine model={model} />
      <OnTheBus />
      <Latency />
      <Wiring id="spine" />
    </>
  );
}
