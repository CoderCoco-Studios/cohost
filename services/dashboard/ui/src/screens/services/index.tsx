import { useCallback, useEffect, useMemo, useState } from "react";
import { useStale } from "../../app/connection";
import type { ScreenProps } from "../../app/screens";
import { PageHeading } from "../../components/PageHeading";
import { EmptyState, ErrorState, LoadingState } from "../../components/StateBlocks";
import { useApi, useFeed } from "../../state/hooks";
import { attentionCount, offServices } from "../../state/derive";
import { useEgress, type EgressEntry } from "../../state/egress";
import type { UnitDescriptor } from "../../state/types";
import { blockReason, infraContainers, sortServices } from "./model";
import { HelperRow } from "./HelperRow";
import { InfraRow, OffInfraRow } from "./InfraRow";
import { ServiceRow } from "./ServiceRow";
import { StackCard } from "./StackCard";
import { TestSheet } from "./TestSheet";

type Loaded =
  | { status: "loading" }
  | { status: "error"; message: string }
  | { status: "ready"; units: Map<string, UnitDescriptor>; advanced: boolean };

/**
 * Reads `GET /services/control` and `GET /services/manifest` together; either failing is the error state, whose Retry
 * repeats both (DASH-SHELL-UI-031).
 */
function useControlAndManifest(): [Loaded, () => void] {
  const api = useApi();
  const [state, setState] = useState<Loaded>({ status: "loading" });
  const [attempt, setAttempt] = useState(0);
  useEffect(() => {
    let alive = true;
    setState({ status: "loading" });
    void Promise.all([api.controlInfo(), api.manifest()]).then(([c, m]) => {
      if (!alive) return;
      if (!c.ok) setState({ status: "error", message: `Could not load the service control settings: ${c.status ? `${c.status} ` : ""}${c.detail}` });
      else if (!m.ok) setState({ status: "error", message: `Could not load the service manifest: ${m.status ? `${m.status} ` : ""}${m.detail}` });
      else setState({ status: "ready", units: new Map((m.data.units ?? []).map((u) => [u.id, u])), advanced: c.data.advanced });
    });
    return () => { alive = false; };
  }, [api, attempt]);
  return [state, useCallback(() => setAttempt((n) => n + 1), [])];
}

/**
 * The Services screen: the always-visible stack card, then the service list as a real table (one row per service, keyed
 * by name, needing-attention rows first) with the lifecycle, pause and Test actions of the manifest's units, then the
 * Infrastructure group of the containers that send no heartbeat (and the engine servers the settings turn off), the Host
 * helpers group of the programs the app runs on the host (DASH-HOST-UI-081), and the per-unit test side sheet. An optional service the stack derives off and that has no container reads Off (DASH-HOST-UI-071). Loading, empty, error
 * and stale (socket closed) states follow the design.
 */
// @spec DASH-SHELL-UI-007, DASH-HOST-UI-059, DASH-SHELL-UI-021, DASH-SHELL-UI-025, DASH-SHELL-UI-030, DASH-SHELL-UI-031, DASH-SHELL-UI-032, DASH-SHELL-UI-001, DASH-HOST-UI-065, DASH-HOST-UI-071, DASH-HOST-UI-081
export function Screen(_props: ScreenProps) {
  const [load, reload] = useControlAndManifest();
  const services = useFeed((f) => f.services);
  const stack = useFeed((f) => f.stack);
  const helpers = useFeed((f) => f.helpers);
  const stale = useStale();
  const [testing, setTesting] = useState<string | null>(null);
  const blocked = blockReason(stack);
  const off = useMemo(() => offServices(stack), [stack]);
  const rows = useMemo(() => (services ? sortServices(services, off) : null), [services, off]);
  const attention = attentionCount(services, off);
  const infra = useMemo(() => infraContainers(stack, services, off), [stack, services, off]);
  const overrides = useMemo(() => new Map((stack?.services ?? []).map((c) => [c.service, Object.entries(c.overrides ?? {}).map(([k, v]) => `${k}=${v}`).join(", ")])), [stack]);
  const onTest = useCallback((id: string) => setTesting(id), []);
  const egress = useEgress();
  const egressBy = useMemo(() => {
    const by = new Map<string, EgressEntry[]>();
    for (const e of egress) if (e.offLan) by.set(e.service, [...(by.get(e.service) ?? []), e]);
    return by;
  }, [egress]);
  const sheetUnit = testing && load.status === "ready" ? load.units.get(testing) : undefined;

  return (
    <>
      <PageHeading>Services</PageHeading>
      <StackCard />
      <section {...stale} className={`card${stale.className ? ` ${stale.className}` : ""}`} aria-labelledby="svc-h">
        <div className="card-h">
          <h2 id="svc-h">Services</h2>
          {attention > 0 ? <span className="small muted">{`${attention} ${attention === 1 ? "needs" : "need"} attention`}</span> : null}
          <span className="grow" /><a className="small" href="/cohost/guide/operate/health#the-states" target="_blank" rel="noopener">How to read these states</a>
        </div>
        {load.status === "error" ? <ErrorState message={load.message} onRetry={reload} />
          : services === null || load.status === "loading" ? <LoadingState label="Loading services…" />
          : rows!.length === 0 && infra.length === 0 && helpers.length === 0 ? <EmptyState title="No services reported yet">Services appear here once they send their first heartbeat.</EmptyState>
          : (
            <div className="svc-scroll">
              <table className="svc-table" aria-label="Services">
                <colgroup><col className="svc-col-name" /><col className="svc-col-state" /><col className="svc-col-why" /><col className="svc-col-seen" /><col className="svc-col-actions" /></colgroup>
                <thead><tr><th scope="col">Service</th><th scope="col">State</th><th scope="col">Why</th><th scope="col">Last seen</th><th scope="col">Actions</th></tr></thead>
                <tbody>
                  {rows!.map((s) => (
                    <ServiceRow key={s.service} s={s} off={off.get(s.service)} unit={load.units.get(s.service)} blocked={blocked} isolatedBy={overrides.get(s.service) ?? ""} onTest={onTest} egress={egressBy.get(s.service) ?? []} />
                  ))}
                </tbody>
                {infra.length ? (
                  <tbody className="svc-group">
                    <tr className="svc-group-h"><th scope="colgroup" colSpan={5}>Infrastructure</th></tr>
                    {infra.map((e) => {
                      if (e.kind === "off") return <OffInfraRow key={e.service} service={e.service} reason={e.reason} />;
                      const unit = load.units.get(e.c.service);
                      return <InfraRow key={e.c.service} c={e.c} action={stack?.action?.kind} restartable={unit !== undefined && (!unit.infra || load.advanced)} blocked={blocked} />;
                    })}
                  </tbody>
                ) : null}
                {helpers.length ? (
                  <tbody className="svc-group">
                    <tr className="svc-group-h"><th scope="colgroup" colSpan={5}>Host helpers</th></tr>
                    {helpers.map((h) => <HelperRow key={h.id} h={h} />)}
                  </tbody>
                ) : null}
              </table>
            </div>
          )}
      </section>
      {sheetUnit ? <TestSheet key={sheetUnit.id} unit={sheetUnit} blocked={blocked} onClose={() => setTesting(null)} /> : null}
    </>
  );
}
