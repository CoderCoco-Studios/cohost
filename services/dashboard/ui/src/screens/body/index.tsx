// The Body page (design: The Body page): the dashboard's home. The overview is the figure, the status strip and the feed; a
// part's hash opens its lab beside the figure, with the feed scoped to that part.
import { useCallback, useEffect, useMemo, useState } from "react";
import { navigate } from "../../app/routes";
import type { ScreenProps } from "../../app/screens";
import { useRuntime } from "../../app/providers";
import { Button } from "../../components/Button";
import { PageHeading } from "../../components/PageHeading";
import { Status, type StatusInfo } from "../../components/Status";
import { useApi, useFeed, useFeedClock } from "../../state/hooks";
import { useStore } from "../../state/store";
import { Feed } from "./Feed";
import { Figure } from "./Figure";
import { LABS, type LabProps } from "./labs";
import { bodyModel, type BodyModel } from "./model";
import { PARTS, parentOf, part, type PartId } from "./parts";
import { keyNumber, partStatus, type TileInputs } from "./tiles";

/** The Body page's model, built once per runtime (the shell builds it at start, so its counts see every event). */
export function useBodyModel(): BodyModel {
  const rt = useRuntime();
  return useMemo(() => bodyModel(rt.feed, rt.now, rt), [rt]);
}

const open = (id: PartId | undefined) => navigate({ view: "body", ...(id ? { part: id } : {}) });

/** Every part's status, recomputed when the services or the stack change. */
function useStatuses(): Partial<Record<PartId, StatusInfo>> {
  const services = useFeed((f) => f.services);
  const stack = useFeed((f) => f.stack);
  return useMemo(() => Object.fromEntries(PARTS.map((p) => [p.id, partStatus(p.id, { services, stack })])), [services, stack]);
}

/** What the Long-term and Short-term memory tiles read when the Body page opens (DASH-BODY-040, DASH-BODY-041). */
function useTileReads(): Pick<TileInputs, "viewers" | "workingMemoryEvents"> {
  const api = useApi();
  const { access } = useRuntime();
  const [reads, setReads] = useState<Pick<TileInputs, "viewers" | "workingMemoryEvents">>({});
  useEffect(() => {
    let live = true;
    // The held token or this browser's session cookie, and never the Access dialog: a locked page still shows the overview.
    void api.get<{ viewers?: unknown[] }>("/viewers", { token: access.getToken("control") ?? "" }).then((r) => {
      if (live) setReads((x) => ({ ...x, viewers: r.ok ? (r.data?.viewers?.length ?? 0) : r.status === 401 ? "locked" : "failed" }));
    });
    void api.get<{ keys?: Record<string, { value?: unknown }> }>("/config/brain.working_memory_events").then((r) => {
      const v = r.ok ? r.data?.keys?.working_memory_events?.value : undefined;
      if (live && typeof v === "number") setReads((x) => ({ ...x, workingMemoryEvents: v }));
    });
    return () => { live = false; };
  }, [api, access]);
  return reads;
}

/** One tile per organ and then per lobe: the part's name, its status and its key number; a tile opens the part's lab. */
// @spec DASH-BODY-005, DASH-BODY-007, DASH-BODY-008, DASH-BODY-015, DASH-BODY-040, DASH-BODY-041, DASH-BODY-042
function StatusStrip({ model, statuses }: { model: BodyModel; statuses: Partial<Record<PartId, StatusInfo>> }) {
  const now = useFeedClock();
  useStore(model.state, (s) => s.counted); // at most once a second (the model throttles it)
  const lastReload = useStore(model.state, (s) => s.lastReload);
  const latest = useFeed((f) => f.latest);
  const services = useFeed((f) => f.services);
  const stack = useFeed((f) => f.stack);
  const reads = useTileReads();
  const { now: clock } = useRuntime();
  const inputs: TileInputs = { now: Math.max(now, clock()), log: model.log, latest, lastReload, services, stack, ...reads };
  return (
    <div className="status-strip" data-region="status-strip" role="group" aria-label="Status of each part">
      {PARTS.map((p) => {
        const st = statuses[p.id];
        const key = keyNumber(p.id, inputs);
        return (
          <button key={p.id} type="button" className={`tile${p.lobe ? " tile-lobe" : ""}`} onClick={() => open(p.id)}
            aria-label={`${p.name}, ${st ? st.word : "no status"}, ${key}`}>
            <span className="tile-name">{p.name}</span>{" "}
            {st ? <Status status={st.status} label={st.word} /> : null}{" "}
            <span className="tile-key">{key}</span>
          </button>
        );
      })}
    </div>
  );
}

/** Slow-mo and Freeze, under the figure (DASH-BODY-FLOW-013, DASH-BODY-FLOW-014). */
// @spec DASH-BODY-FLOW-013, DASH-BODY-FLOW-014
function FlowControls({ model }: { model: BodyModel }) {
  const slow = useStore(model.state, (s) => s.slow);
  const frozen = useStore(model.state, (s) => s.frozen);
  return (
    <div className="flow-controls row" role="group" aria-label="Packets">
      <Button size="sm" aria-pressed={slow} onClick={() => model.setSlow(!slow)}>Slow-mo</Button>
      <Button size="sm" aria-pressed={frozen} onClick={() => model.setFrozen(!frozen)}>Freeze</Button>
      <span className="small muted">Every bus event travels through the body as a packet.</span>
    </div>
  );
}

/** The open lab: the part's name as the page's `<h1>`, a line naming what it is and its units, Back, then its sections. */
// @spec DASH-BODY-010
function Lab({ id, model, statuses, pick }: { id: PartId; model: BodyModel; statuses: Partial<Record<PartId, StatusInfo>>; pick: LabProps["pick"] }) {
  const p = part(id)!;
  const parent = parentOf(id);
  const runs = p.units.length ? `Runs on: ${p.units.join(", ")}.` : "Its status is the bus reachability.";
  return (
    <article className="lab" aria-labelledby={`lab-${id}-h`}>
      <div className="lab-head">
        <Button size="sm" variant="ghost" onClick={() => open(parent)}>{parent ? "Back to the Brain" : "Back to the whole body"}</Button>
        {statuses[id] ? <Status status={statuses[id]!.status} label={statuses[id]!.word} /> : null}
      </div>
      <h1 id={`lab-${id}-h`} className="page-title" tabIndex={-1}>{p.name}</h1>
      <p className="lab-about">{`${p.about[0]!.toUpperCase()}${p.about.slice(1)}. ${runs}`}</p>
      {LABS[id]({ model, onOpen: open, statuses, pick })}
    </article>
  );
}

/**
 * The Body page. The overview shows, at full width, the figure, the status strip and the feed; a lab shows the figure, the lab
 * and the feed, in two columns from 1000 px (the figure with the feed under it, the lab beside them) and in that order below.
 */
// @spec DASH-BODY-001, DASH-BODY-008, DASH-BODY-009, DASH-BODY-018, DASH-SHELL-NAV-001
export function Screen({ route }: ScreenProps) {
  const model = useBodyModel();
  const statuses = useStatuses();
  const id = route.part;
  const { unit, type } = route;
  const pick = useMemo(() => (unit || type ? { ...(unit ? { unit } : {}), ...(type ? { type } : {}) } : undefined), [unit, type]);
  const follow = useCallback((line: string) => { model.follow(line); open("spine"); }, [model]);
  return (
    <div className={id ? "body-lab" : "body-overview"}>
      {id ? null : <PageHeading><span className="sr-only">Body</span></PageHeading>}
      <div className="body-figure">
        <Figure model={model} open={id} onOpen={(p) => open(p)} statuses={statuses} />
        <FlowControls model={model} />
      </div>
      {id ? <div className="body-side"><Lab id={id} model={model} statuses={statuses} pick={pick} /></div> : <StatusStrip model={model} statuses={statuses} />}
      <div className="body-feed-wrap"><Feed scope={id ?? "overview"} model={model} onFollow={follow} /></div>
    </div>
  );
}
