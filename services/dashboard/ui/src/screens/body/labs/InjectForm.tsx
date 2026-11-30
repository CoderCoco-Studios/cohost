import { useEffect, useId, useRef, useState } from "react";
import { Button } from "../../../components/Button";
import { Field, TextAreaField, TextField } from "../../../components/Field";
import { FilePicker } from "../../../components/FilePicker";
import { SegmentedGroup } from "../../../components/SegmentedGroup";
import { Select } from "../../../components/Select";
import { Switch } from "../../../components/Switch";
import { useApi } from "../../../state/hooks";
import { DEFAULT_LIMITS, IMAGE_ACCEPT, INJECT_TARGET, PLATFORMS, failureText, formatMiB, parseLimits, tooLarge, type BusAs, type InjectKind, type Limits } from "./inject";
import { BROWSER_TIMERS, useInjectStatus, type Timers } from "./useInjectStatus";

const KINDS: { value: InjectKind; label: string }[] = [{ value: "text", label: "Text" }, { value: "image", label: "Image" }, { value: "audio", label: "Audio" }];
const AS: { value: BusAs; label: string }[] = [{ value: "chat", label: "Chat" }, { value: "speech", label: "Speech" }, { value: "vision", label: "Vision" }];
const ACTION = "Send test input";

/** Whether this browser can record the microphone (`MediaRecorder` and `getUserMedia`). */
const canRecord = (): boolean => typeof MediaRecorder !== "undefined" && typeof navigator !== "undefined" && !!navigator.mediaDevices?.getUserMedia;

/**
 * A lab's test input (DASH-BODY-UI-009, -010, -034): the inputs of the kinds it offers (a kind selector when it offers more than
 * one), a "Store in memory" switch (off by default), one Send button and one status line. Text posts `/inject/text`; an image
 * or audio file is posted raw to `/inject/image` or `/inject/audio` after a check against the size limit read from
 * `GET /config/dashboard`. With text, the Advanced disclosure switches to Bus only (chat, speech or vision, no service result).
 * A service-level injection waits for its `inject.result`; a failure is an alert with the HTTP status and detail. The audio
 * input takes an optional source tag (DASH-SRV-INJ-009) and, where the browser can record, a microphone recording (DASH-BODY-UI-036).
 */
// @spec DASH-BODY-UI-009, DASH-BODY-UI-010, DASH-SHELL-UI-015, DASH-BODY-UI-034, DASH-BODY-UI-036, DASH-BODY-LAB-030, DASH-BODY-LAB-040, DASH-BODY-LAB-081, DASH-BODY-LAB-090
export function InjectForm({ kinds: offered = ["text"], timers = BROWSER_TIMERS, onSend, onPublished }: {
  /** The kinds of input offered, the first selected. */
  kinds?: InjectKind[];
  /** Replaceable timer functions, for tests. */
  timers?: Timers;
  /** Called as each send starts. */
  onSend?: () => void;
  /**
   * Called with the bus id of the event a send put on the bus, once it is known: the answer's `id` at bus level, the `eventId`
   * of the followed `inject.result` at service level.
   */
  onPublished?: (eventId: string) => void;
}) {
  const api = useApi();
  const track = useInjectStatus(timers, onPublished);
  const [kind, setKind] = useState<InjectKind>(offered[0] ?? "text");
  const [source, setSource] = useState("");
  const [bus, setBus] = useState(false);
  const [as, setAs] = useState<BusAs>("chat");
  const [text, setText] = useState("");
  const [user, setUser] = useState("");
  const [platform, setPlatform] = useState<string>(PLATFORMS[0]);
  const [isMod, setMod] = useState(false);
  const [isSub, setSub] = useState(false);
  const [remember, setRemember] = useState(false);
  const [imageFile, setImageFile] = useState<File | null>(null);
  const [audioFile, setAudioFile] = useState<File | null>(null);
  const [limits, setLimits] = useState<Limits>(DEFAULT_LIMITS);
  const [busy, setBusy] = useState(false);
  const [recording, setRecording] = useState(false);
  const recorder = useRef<{ stop: () => void } | null>(null);
  /** The microphone stream while one is open, and whether a `getUserMedia` request is pending (set before the await). */
  const micStream = useRef<MediaStream | null>(null);
  const starting = useRef(false);
  const mounted = useRef(true);
  const latest = useRef({ user, remember, limits, source });
  latest.current = { user, remember, limits, source };

  // The size limits (DASH-BODY-UI-034): the defaults stand in until the answer arrives and when it fails.
  useEffect(() => {
    let live = true;
    void api.get("/config/dashboard").then((r) => { if (live && r.ok) setLimits(parseLimits(r.data)); });
    return () => { live = false; };
  }, [api]);

  // Leaving the screen in any state (a permission prompt open, recording) releases the microphone and sends nothing.
  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
      recorder.current?.stop();
      micStream.current?.getTracks().forEach((t) => t.stop());
      micStream.current = null;
    };
  }, []);

  const fileError = (f: File | null, limit: number): string | undefined => (f && f.size > limit ? tooLarge(f.name, f.size, limit) : undefined);
  const imageError = fileError(imageFile, limits.image), audioError = fileError(audioFile, limits.audio);

  const pickKind = (k: InjectKind) => { setKind(k); setImageFile(null); setAudioFile(null); track.reset(); };
  const pickBus = (on: boolean) => { setBus(on); if (on) pickKind("text"); };

  /** Reports a request's outcome: a refusal is a failure with its status and detail; a 202 follows the `inject.result` of its id. */
  async function finish(kindSent: InjectKind, level: "service" | "bus", request: Promise<Awaited<ReturnType<typeof api.post>>>) {
    const r = await request;
    if (!mounted.current) return;
    if (!r.ok) { track.fail(failureText(r)); return; }
    const id = (r.data as { id?: unknown } | undefined)?.id;
    if (level === "bus") { track.ok("published at bus level (no service result)"); if (typeof id === "string") onPublished?.(id); }
    else if (typeof id === "string") track.track(id, kindSent);
    else track.info(`sent to ${INJECT_TARGET[kindSent]} (the server returned no id to follow)`);
  }

  async function sendFile(k: "image" | "audio", blob: Blob, type: string) {
    const { user: who, remember: keep, source: tag } = latest.current;
    const q = new URLSearchParams({ level: "service", remember: keep ? "1" : "0" });
    if (k === "audio" && who.trim()) q.set("user", who.trim());
    if (k === "audio" && tag.trim()) q.set("source", tag.trim());
    await finish(k, "service", api.post(`/inject/${k}?${q}`, blob, { auth: "control", action: ACTION, contentType: type || "application/octet-stream" }));
  }

  async function send() {
    if (busy) return;
    track.reset();
    onSend?.();
    if (kind === "text") {
      const line = text.trim();
      if (!line) { track.fail("Type a message first."); return; }
      const who = user.trim();
      const viewer = !bus || as === "chat";
      const body = { level: bus ? "bus" : "service", as: bus ? as : "chat", text: line, remember,
        ...(who && (!bus || as !== "vision") ? { user: who } : {}), ...(viewer ? { platform, isMod, isSub } : {}) };
      setBusy(true);
      try { await finish("text", bus ? "bus" : "service", api.post("/inject/text", body, { auth: "control", action: ACTION })); } finally { if (mounted.current) setBusy(false); }
      return;
    }
    const file = kind === "image" ? imageFile : audioFile;
    if (!file) { track.fail(`Choose ${kind === "image" ? "an image" : "an audio"} file first.`); return; }
    const err = kind === "image" ? imageError : audioError;
    if (err) { track.fail(err); return; }
    setBusy(true);
    try { await sendFile(kind, file, file.type); } finally { if (mounted.current) setBusy(false); }
  }

  async function toggleRecording() {
    if (recorder.current) { recorder.current.stop(); return; }
    if (starting.current) return; // a request for the microphone is already pending; a second press would open a second stream
    starting.current = true;
    try {
      const stream = await navigator.mediaDevices.getUserMedia({ audio: true });
      if (!mounted.current) { stream.getTracks().forEach((t) => t.stop()); return; } // the screen was left while the prompt was open
      micStream.current = stream;
      const chunks: Blob[] = [];
      const rec = new MediaRecorder(stream);
      rec.ondataavailable = (e) => chunks.push(e.data);
      rec.onstop = () => {
        stream.getTracks().forEach((t) => t.stop());
        if (micStream.current === stream) micStream.current = null;
        recorder.current = null;
        if (!mounted.current) return;
        setRecording(false);
        const type = (rec.mimeType || "audio/webm").split(";")[0]!;
        const clip = new Blob(chunks, { type });
        const tooBig = clip.size > latest.current.limits.audio ? tooLarge("The recording", clip.size, latest.current.limits.audio) : undefined;
        if (tooBig) track.fail(tooBig);
        else { onSend?.(); setBusy(true); void sendFile("audio", clip, type).finally(() => { if (mounted.current) setBusy(false); }); }
      };
      recorder.current = rec;
      rec.start();
      setRecording(true);
    } catch (e) {
      recorder.current = null;
      micStream.current?.getTracks().forEach((t) => t.stop());
      micStream.current = null;
      if (mounted.current) track.fail(`Microphone unavailable: ${e instanceof Error ? e.message : String(e)}`);
    } finally {
      starting.current = false;
    }
  }

  const kinds = KINDS.filter((k) => offered.includes(k.value) && (!bus || k.value === "text"));
  const { status } = track;
  const helpId = `${useId()}-remember`;
  return (
    <form className="stack-y" onSubmit={(e) => { e.preventDefault(); void send(); }}>
        {offered.length > 1 ? <SegmentedGroup legend="Kind of input" name="inject-kind" value={kind} onChange={(v) => pickKind(v as InjectKind)} options={kinds} /> : null}

        {kind === "text" ? (
          <>
            <TextAreaField label="Fake viewer message" value={text} onChange={setText} rows={3} placeholder={bus && as !== "chat" ? "The speech or screen line to publish…" : "Type a fake viewer message…"} />
            {!bus || as !== "vision" ? <TextField label="Viewer name" value={user} onChange={setUser} placeholder="injected_viewer" autoComplete="off" /> : null}
            {!bus || as === "chat" ? (
              <>
                <Select label="Platform" value={platform} onChange={setPlatform} options={PLATFORMS.map((p) => ({ value: p, label: p }))} />
                <div className="row"><Switch label="Moderator" checked={isMod} onChange={setMod} /><Switch label="Subscriber" checked={isSub} onChange={setSub} /></div>
              </>
            ) : null}
          </>
        ) : null}

        {kind === "image" ? (
          <Field label="Image file" help={`PNG, JPEG or WebP. Limit: ${formatMiB(limits.image)} MiB.`} error={imageError}>
            {(p) => <FilePicker {...p} accept={IMAGE_ACCEPT} onChange={setImageFile} />}
          </Field>
        ) : null}

        {kind === "audio" ? (
          <>
            <Field label="Audio file" help={`Any audio type. Limit: ${formatMiB(limits.audio)} MiB.`} error={audioError}>
              {(p) => <FilePicker {...p} accept="audio/*" onChange={setAudioFile} />}
            </Field>
            <TextField label="Viewer name" value={user} onChange={setUser} placeholder="injected_viewer" autoComplete="off" />
            <TextField label="Source tag (optional)" value={source} onChange={setSource} placeholder="mic" autoComplete="off"
              help="Stamped on the heard speech as its source: a lower-case name of letters, digits and dashes." />
            {canRecord() ? <div className="row"><Button onClick={() => void toggleRecording()} aria-pressed={recording}>{recording ? "Stop and send" : "Record from microphone"}</Button></div> : null}
          </>
        ) : null}

        <Switch label="Store in memory" checked={remember} onChange={setRemember} describedBy={helpId} />
        <p className="help" id={helpId}>Off: the memory region ignores this input and any reply to it.</p>
        <p className="note">The co-host treats test inputs as real and may answer them aloud.</p>
        {bus ? <p className="note note-warn">Bus only is on: the input skips perception and publishes straight to the bus.</p> : null}

        <div className="row">
          <Button variant="primary" type="submit" busy={busy}>Send</Button>
          <output className={`inject-status${status.tone === "ok" ? " action-ok" : ""}`}>{status.tone === "info" || status.tone === "ok" ? status.text : ""}</output>
        </div>
        {status.tone === "bad" ? (
          <div className="action-error" role="alert">
            <span>{status.text}</span>
            <Button variant="ghost" size="sm" onClick={track.reset}>Dismiss</Button>
          </div>
        ) : null}

        {offered.includes("text") ? <details>
          <summary>Advanced: skip perception and publish straight to the bus</summary>
          <div className="stack-y lab-advanced">
            <SegmentedGroup legend="Pipeline" name="inject-pipeline" value={bus ? "bus" : "real"} onChange={(v) => pickBus(v === "bus")}
              options={[{ value: "real", label: "Real pipeline" }, { value: "bus", label: "Bus only" }]} showLegend />
            {bus ? (
              <>
                <SegmentedGroup legend="Publish as" name="inject-as" value={as} onChange={(v) => setAs(v as BusAs)} options={AS} showLegend />
                <p className="help">Bus only skips the service that perceives the input, so no service result follows. Image and audio need the real pipeline.</p>
              </>
            ) : <p className="help">The real pipeline sends the input to the service that perceives it, as a viewer, microphone or screen would.</p>}
          </div>
        </details> : null}
    </form>
  );
}
