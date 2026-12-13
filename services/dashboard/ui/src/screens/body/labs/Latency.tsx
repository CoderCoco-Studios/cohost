// The Spine lab's Latency section (design: Labs, Spine): the per-stage latency report of `GET /latency`, read when the lab opens
// and on Refresh, laid out as a Speech path and a Vision path table.
import { useCallback, useEffect, useId, useState } from "react";
import { Button } from "../../../components/Button";
import { useApi } from "../../../state/hooks";
import { useRuntime } from "../../../app/providers";
import { Since } from "../../services/Since";
import { parseLatency, validCount, type LatencySection } from "../latencyReport";
import { LabSection } from "./common";

interface Shown { count: number; lines: string[]; at: number }

const NO_SAMPLES = {
  speech: "A sample is one answer the co-host spoke after hearing someone; let it answer a few lines and refresh.",
  vision: "A sample is one answer the co-host spoke about what it saw.",
};

/** A p50 or p95: the number, or a dash read as `no samples`. */
const Duration = ({ value }: { value: string }) => (value === "-" ? <><span aria-hidden="true">–</span><span className="sr-only">no samples</span></> : <>{value}</>);

/** One path of the report: its table, or the sentence that it has no samples, then its other lines as text. */
// @spec DASH-BODY-LAB-054, DASH-BODY-LAB-055
function Path({ path, caption, section }: { path: "speech" | "vision"; caption: string; section: LatencySection }) {
  return (
    <div className="stack-y">
      {section.none !== undefined ? <p>{`No ${path}-path samples in the last ${section.none} events. ${NO_SAMPLES[path]}`}</p> : null}
      {section.rows.length > 0 ? (
        <table className="latency-table">
          <caption>{caption}</caption>
          <thead><tr><th scope="col">Stage</th><th scope="col" className="lat-num">Samples</th><th scope="col" className="lat-num">p50 (ms)</th><th scope="col" className="lat-num">p95 (ms)</th></tr></thead>
          <tbody>
            {section.rows.map((r, i) => (
              <tr key={`${r.stage}-${i}`}><th scope="row">{r.stage}</th><td className="lat-num">{r.samples}</td><td className="lat-num"><Duration value={r.p50} /></td><td className="lat-num"><Duration value={r.p95} /></td></tr>
            ))}
          </tbody>
        </table>
      ) : section.none === undefined ? <p className="lab-note">{`${caption}: the report holds no stage.`}</p> : null}
      {section.notes.map((n, i) => <p key={i} className="lab-note">{n}</p>)}
    </div>
  );
}

// @spec DASH-BODY-LAB-053, DASH-BODY-LAB-056
export function Latency() {
  const api = useApi();
  const { now } = useRuntime();
  const ids = { events: useId(), reason: useId() };
  const [events, setEvents] = useState("5000");
  const [pending, setPending] = useState(false);
  const [shown, setShown] = useState<Shown>();
  const [error, setError] = useState<string>();
  // The newest request's number: an answer to an older one, or one that arrives after the lab closed, is dropped.
  const [request] = useState(() => ({ n: 0 }));
  const read = useCallback(async (count: string) => {
    const mine = ++request.n;
    setPending(true);
    const r = await api.get<{ count: number; lines: string[] }>(`/latency?count=${count}`);
    if (mine !== request.n) return;
    setPending(false);
    if (r.ok && Array.isArray(r.data?.lines)) { setShown({ count: r.data.count, lines: r.data.lines, at: now() }); setError(undefined); }
    else setError(r.ok ? "The answer holds no report lines." : `${r.status ? `${r.status}: ` : ""}${r.detail}`);
  }, [api, now, request]);
  // Read once when the lab opens; never on a timer.
  useEffect(() => { void read("5000"); return () => { request.n++; }; }, [read, request]);
  const valid = validCount(events);
  const report = shown ? parseLatency(shown.lines) : undefined;
  return (
    <LabSection title="Latency">
      <p className="lab-note">How long each stage of an answer took, from the end of someone's speech (or the captured frame) to the first audio, over the answers found in the newest bus events.</p>
      <div className="row">
        <div><label className="label" htmlFor={ids.events}>Events</label>
          <input id={ids.events} className="field" type="number" min={1} max={100000} step={1} inputMode="numeric" value={events} onChange={(e) => setEvents(e.target.value)} aria-invalid={!valid || undefined} aria-describedby={valid ? undefined : ids.reason} /></div>
        <Button onClick={() => void read(events)} disabled={!valid} busy={pending} aria-describedby={valid ? undefined : ids.reason}>Refresh</Button>
        {pending ? <span role="status" className="small">Reading the report…</span> : null}
      </div>
      {valid ? null : <p id={ids.reason} className="lab-note">Events must be a whole number from 1 to 100000.</p>}
      {error !== undefined ? (
        <div className="state state-error" role="alert">
          <p>{`The latency report could not be read. ${error}`}</p>
          <Button size="sm" onClick={() => void read(valid ? events : "5000")}>Retry</Button>
        </div>
      ) : null}
      {shown ? (
        <>
          <p className="small">{`Over the last ${shown.count} events, read `}<Since at={shown.at} words />.</p>
          {report ? (
            <>
              <Path path="speech" caption="Speech path" section={report.speech} />
              <Path path="vision" caption="Vision path" section={report.vision} />
            </>
          ) : <pre className="mono small">{shown.lines.join("\n")}</pre>}
        </>
      ) : null}
    </LabSection>
  );
}
