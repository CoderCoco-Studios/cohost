// The Mouth lab (design: Labs, Mouth): pick a voice, give it a line, its outputs and the avatar.
import { useEffect, useId, useMemo, useRef, useState } from "react";
import { ActionStatus } from "../../../components/ActionStatus";
import { Slider } from "../../../components/Slider";
import { Switch } from "../../../components/Switch";
import { useAction, useApi, useFeed } from "../../../state/hooks";
import type { UnitDescriptor } from "../../../state/types";
import { EXISTS, SAY_OVERRIDES, SAY_TIMELINE, WIRING } from "../wiring";
import { AvatarSection } from "./AvatarSection";
import { LabSection, NeedsBackend, Wiring } from "./common";
import { SayLine } from "./SayLine";

const needsBackend = (call: string): boolean => WIRING.mouth.find((e) => e.call === call)?.status !== EXISTS;

/** One running mouth output as mouth's heartbeat detail states it (MOUTH-LIVE-006). */
export interface OutputState { id: string; enabled: boolean; gain_db?: number }

/** The outputs of mouth's heartbeat detail: `[set_routing rejected: <reason>; ]routing {<json>}`; none when it says no routing. */
export function parseRouting(detail: unknown): OutputState[] {
  if (typeof detail !== "string") return [];
  const at = detail.indexOf("routing {");
  if (at < 0) return [];
  try {
    const json = JSON.parse(detail.slice(at + "routing ".length)) as Record<string, { enabled?: unknown; gain_db?: unknown }>;
    return Object.entries(json).map(([id, o]) => ({ id, enabled: o?.enabled === true, ...(typeof o?.gain_db === "number" ? { gain_db: o.gain_db } : {}) }));
  } catch { return []; }
}

/** The voice and speed the voice service is set to, from `GET /config/voice`. */
function useSavedVoice(): { voice: string; speed: number } {
  const api = useApi();
  const [saved, setSaved] = useState({ voice: "", speed: 1 });
  useEffect(() => {
    let live = true;
    void api.get<{ keys?: Record<string, { value?: unknown }> }>("/config/voice").then((r) => {
      if (!live || !r.ok) return;
      const k = r.data?.keys ?? {};
      setSaved({ voice: typeof k.voice?.value === "string" ? k.voice.value : "", speed: typeof k.speed?.value === "number" ? k.speed.value : 1 });
    });
    return () => { live = false; };
  }, [api]);
  return saved;
}

/** Pick a voice: the voice and Speed for the lines this lab sends, disabled while the per-line overrides need a backend; Pitch is deferred. */
// @spec DASH-LAB-003, DASH-LAB-015
function PickVoice() {
  const saved = useSavedVoice();
  const id = useId();
  const disabled = needsBackend(SAY_OVERRIDES);
  return (
    <LabSection title="Pick a voice">
      <div>
        <label className="label" htmlFor={id}>Voice</label>
        <select id={id} className="field" disabled={disabled} value={saved.voice} onChange={() => {}}>
          <option value={saved.voice}>{saved.voice || "the configured voice"}</option>
        </select>
      </div>
      <p className="label">Speed</p>
      <Slider label="Speed" value={saved.speed} onChange={() => {}} min={0.25} max={4} step={0.05} disabled={disabled} />
      {disabled ? <NeedsBackend>the voice and speed apply to one line once the say carries them; they change no setting</NeedsBackend> : null}
      <p className="label">Pitch <span className="lab-note">Deferred: planned, not built</span></p>
      <Slider label="Pitch (Deferred: planned, not built)" value={0} onChange={() => {}} min={-12} max={12} step={1} disabled />
    </LabSection>
  );
}

/** The Discord gain's range in dB (DASH-ROUTE-002). */
const GAIN_MIN = -40, GAIN_MAX = 12;
/** How long after the last move of the gain it is sent, when it is not released first (ms). */
const GAIN_DEBOUNCE_MS = 250;

/**
 * An output's gain: the drag stays local and is sent on release or blur, or 250 ms after the last move; one request at a
 * time, the last value set while one is in flight sent after it; a value that is not a number in range, or that equals the
 * value in flight or the one mouth reports, is not sent; a failed send drops the local value; and the local value gives way
 * to the heartbeat's once the heartbeat reports it (DASH-LAB-020).
 */
// @spec DASH-LAB-020
function GainControl({ id, reported, send }: { id: string; reported: number; send: (gain: number) => Promise<{ ok: boolean }> }) {
  const [draft, setDraft] = useState<number | null>(null);
  const timer = useRef<number | undefined>(undefined);
  /** The value of the request in flight, or null. */
  const inFlight = useRef<number | null>(null);
  const queued = useRef<number | null>(null);
  /** The value last sent and accepted, until the heartbeat reports it (only to know when to follow the heartbeat again). */
  const lastSent = useRef<number | null>(null);
  const reportedRef = useRef(reported);
  reportedRef.current = reported;
  useEffect(() => () => window.clearTimeout(timer.current), []);
  // The heartbeat caught up with what was sent: follow it again.
  useEffect(() => {
    if (draft !== null && reported === draft && lastSent.current === draft) { lastSent.current = null; setDraft(null); }
  }, [reported, draft]);
  const valid = (v: number | null): v is number => v !== null && Number.isFinite(v) && v >= GAIN_MIN && v <= GAIN_MAX;
  const commit = (v: number | null): void => {
    window.clearTimeout(timer.current);
    timer.current = undefined;
    if (!valid(v)) return;
    if (inFlight.current !== null) { queued.current = v === inFlight.current ? null : v; return; }
    // The reported value is the one to dedupe against only while nothing sent is waiting to be reported.
    if (v === reportedRef.current && lastSent.current === null) { setDraft((d) => (d === v ? null : d)); return; }
    inFlight.current = v;
    const dropped = () => { lastSent.current = null; setDraft((d) => (d === v ? null : d)); };
    void send(v).then((r) => {
      if (!r.ok) dropped();
      // The heartbeat may already report it: then follow the heartbeat at once.
      else if (reportedRef.current === v) dropped();
      else lastSent.current = v;
    }, dropped).finally(() => {
      inFlight.current = null;
      const next = queued.current;
      queued.current = null;
      if (next !== null) commit(next);
    });
  };
  const latest = useRef<number | null>(null);
  latest.current = draft;
  const change = (v: number): void => {
    setDraft(v);
    latest.current = v;
    window.clearTimeout(timer.current);
    timer.current = window.setTimeout(() => commit(latest.current), GAIN_DEBOUNCE_MS);
  };
  return (
    <div onPointerUp={() => commit(latest.current)} onBlur={() => commit(latest.current)} onKeyUp={(e) => { if (e.key === "Enter") commit(latest.current); }}>
      <Slider label={`${id} gain`} unit="dB" min={GAIN_MIN} max={GAIN_MAX} step={1} value={draft ?? reported} onChange={change} />
    </div>
  );
}

/** Outputs: each running mouth output with its live switch and, for Discord, its gain (DASH-LAB-020). */
// @spec DASH-LAB-020
function Outputs() {
  const api = useApi();
  const action = useAction();
  const detail = useFeed((f) => f.services?.find((s) => s.service === "mouth")?.heartbeat?.detail);
  const outputs = useMemo(() => parseRouting(detail), [detail]);
  const send = (id: string, patch: { enabled?: boolean; gain_db?: number }) =>
    action.run(() => api.post("/mouth/routing", { outputs: { [id]: patch } }, { auth: "control", action: `Change the ${id} output` }), `${id} updated`);
  return (
    <LabSection title="Outputs">
      {outputs.length === 0 ? <p className="lab-note">No running output reported yet: mouth states its outputs in its heartbeat.</p> : (
        <ul className="lab-list">
          {outputs.map((o) => (
            <li key={o.id} className="stack-y">
              <Switch label={o.id} checked={o.enabled} onChange={(on) => void send(o.id, { enabled: on })} />
              {o.gain_db !== undefined ? <GainControl id={o.id} reported={o.gain_db} send={(g) => send(o.id, { gain_db: g })} /> : null}
            </li>
          ))}
        </ul>
      )}
      <ActionStatus state={action.state} onDismiss={action.dismiss} />
    </LabSection>
  );
}

/** Whether a unit whose manifest `pause` is true reports `paused` in its heartbeat detail (MOD-PAUSE-003). */
function usePaused(): boolean {
  const api = useApi();
  const services = useFeed((f) => f.services);
  const [pausable, setPausable] = useState<string[]>([]);
  useEffect(() => {
    let live = true;
    void api.manifest().then((r) => { if (live && r.ok) setPausable((r.data?.units ?? []).filter((u: UnitDescriptor) => u.pause).map((u: UnitDescriptor) => u.id)); });
    return () => { live = false; };
  }, [api]);
  return (services ?? []).some((s) => pausable.includes(s.service) && typeof s.heartbeat?.detail === "string" && /\bpaused\b/.test(s.heartbeat.detail));
}

// @spec DASH-LAB-010, DASH-LAB-003
export function MouthLab() {
  const paused = usePaused();
  return (
    <>
      <PickVoice />
      <SayLine paused={paused} />
      {!needsBackend(SAY_TIMELINE) ? <LabSection title="What happened"><p className="lab-note">Each line you send is followed here.</p></LabSection> : null}
      <Outputs />
      <AvatarSection />
      <Wiring id="mouth" />
    </>
  );
}
