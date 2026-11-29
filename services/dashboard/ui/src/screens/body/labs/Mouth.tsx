// The Mouth lab (design: Labs, Mouth): pick a voice, give it a line, what happened to the lines sent, its outputs and the avatar.
import { useEffect, useId, useMemo, useRef, useState } from "react";
import { ActionStatus } from "../../../components/ActionStatus";
import { Slider } from "../../../components/Slider";
import { Switch } from "../../../components/Switch";
import { VoicePicker } from "../../../components/VoicePicker";
import { useAction, useApi, useFeed } from "../../../state/hooks";
import type { UnitDescriptor } from "../../../state/types";
import { AvatarSection } from "./AvatarSection";
import { LabSection, Wiring } from "./common";
import { SayLine } from "./SayLine";
import { WhatHappened } from "./SayTimeline";
import { parseRouting } from "./routing";

/** The voice settings the lab starts from, from `GET /config/voice`; `engine` names the voice server in notes. */
interface SavedVoice { voice: string; speed: number; engine: string }

function useSavedVoice(): SavedVoice {
  const api = useApi();
  const [saved, setSaved] = useState<SavedVoice>({ voice: "", speed: 1, engine: "kokoro" });
  useEffect(() => {
    let live = true;
    void api.get<{ keys?: Record<string, { value?: unknown }> }>("/config/voice").then((r) => {
      if (!live || !r.ok) return;
      const k = r.data?.keys ?? {};
      setSaved({
        voice: typeof k.voice?.value === "string" ? k.voice.value : "",
        speed: typeof k.speed?.value === "number" ? k.speed.value : 1,
        engine: typeof k.engine?.value === "string" && k.engine.value ? k.engine.value : "kokoro",
      });
    });
    return () => { live = false; };
  }, [api]);
  return saved;
}

/** The voice list of `GET /options/voices`: undefined while it loads, null when the route failed. */
function useVoices(): string[] | null | undefined {
  const api = useApi();
  const [voices, setVoices] = useState<string[] | null | undefined>(undefined);
  useEffect(() => {
    let live = true;
    void api.get<{ voices?: unknown }>("/options/voices").then((r) => {
      if (live) setVoices(r.ok && Array.isArray(r.data?.voices) ? r.data.voices.filter((v): v is string => typeof v === "string") : null);
    });
    return () => { live = false; };
  }, [api]);
  return voices;
}

/** What the operator picked in Pick a voice; undefined means the saved setting. */
interface Pick { voice?: string; speed?: number }

/**
 * The per-line overrides a line carries: the picked voice when it is non-blank and not the saved one, the picked speed when
 * it is not the saved one, and no speed under pocket (DASH-BODY-LAB-011, DASH-BODY-LAB-013, DASH-BODY-LAB-014).
 */
function overridesOf(pick: Pick, saved: SavedVoice): { voice?: string; speed?: number } {
  const voice = pick.voice?.trim();
  return {
    ...(voice && voice !== saved.voice ? { voice } : {}),
    ...(saved.engine !== "pocket" && pick.speed !== undefined && pick.speed !== saved.speed ? { speed: pick.speed } : {}),
  };
}

/**
 * Pick a voice: the voice select (the Settings voice widget with its Custom mix, or only the configured voice when the list
 * fails) and Speed, both starting at the saved settings and applied to the lines this lab sends, changing no setting; Speed is
 * disabled under pocket, which ignores it; Pitch is deferred.
 */
// @spec DASH-BODY-LAB-003, DASH-BODY-LAB-011, DASH-BODY-LAB-012, DASH-BODY-LAB-013, DASH-BODY-LAB-014, DASH-BODY-LAB-015
function PickVoice({ saved, pick, onPick }: { saved: SavedVoice; pick: Pick; onPick: (p: Pick) => void }) {
  const voices = useVoices();
  const id = useId();
  const pocket = saved.engine === "pocket";
  const voice = pick.voice ?? saved.voice;
  return (
    <LabSection title="Pick a voice">
      {voices === null ? (
        <div>
          <label className="label" htmlFor={id}>Voice</label>
          <select id={id} className="field" value={saved.voice} onChange={() => {}}>
            <option value={saved.voice}>{saved.voice || "the configured voice"}</option>
          </select>
          <p className="help">Voice list unavailable for {saved.engine}</p>
        </div>
      ) : (
        <VoicePicker key={saved.voice} label="Voice" value={voice} voices={voices ?? []} onChange={(v) => onPick({ ...pick, voice: v })} />
      )}
      <p className="label">Speed</p>
      <Slider label="Speed" value={pick.speed ?? saved.speed} onChange={(v) => onPick({ ...pick, speed: v })} min={0.25} max={4} step={0.05} disabled={pocket} />
      {pocket ? <p className="lab-note">The pocket engine ignores speed.</p> : null}
      <p className="help">The voice and speed apply to the lines you send from here; they change no setting.</p>
      <p className="label">Pitch <span className="lab-note">Deferred: planned, not built</span></p>
      <Slider label="Pitch (Deferred: planned, not built)" value={0} onChange={() => {}} min={-12} max={12} step={1} disabled />
    </LabSection>
  );
}

/** The Discord gain's range in dB (DASH-SRV-ROUTE-002). */
const GAIN_MIN = -40, GAIN_MAX = 12;
/** How long after the last move of the gain it is sent, when it is not released first (ms). */
const GAIN_DEBOUNCE_MS = 250;

/**
 * An output's gain: the drag stays local and is sent on release or blur, or 250 ms after the last move; one request at a
 * time, the last value set while one is in flight sent after it; a value that is not a number in range, or that equals the
 * value in flight or the one mouth reports, is not sent; a failed send drops the local value; and the local value gives way
 * to the heartbeat's once the heartbeat reports it (DASH-BODY-LAB-020).
 */
// @spec DASH-BODY-LAB-020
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

/** Outputs: each running mouth output with its live switch and, for Discord, its gain (DASH-BODY-LAB-020). */
// @spec DASH-BODY-LAB-020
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

// @spec DASH-BODY-LAB-010, DASH-BODY-LAB-003
export function MouthLab() {
  const paused = usePaused();
  const saved = useSavedVoice();
  const [pick, setPick] = useState<Pick>({});
  return (
    <>
      <PickVoice saved={saved} pick={pick} onPick={setPick} />
      <SayLine paused={paused} overrides={overridesOf(pick, saved)} />
      <WhatHappened />
      <Outputs />
      <AvatarSection />
      <Wiring id="mouth" />
    </>
  );
}
