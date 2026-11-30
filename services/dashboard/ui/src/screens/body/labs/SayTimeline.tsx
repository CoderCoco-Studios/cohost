// The Mouth lab's What happened section (design: body leaf, The correlated say timeline): one timeline per line this page
// sent, newest first, built from `/ws` events alone and matched by the line id the page minted (state/say.ts).
import { useRuntime } from "../../../app/providers";
import { useFeed } from "../../../state/hooks";
import { isFallback, lineWaiting, LINE_TIMEOUT_MS, sinkEnded, type SayLine, type SinkSteps } from "../../../state/say";
import { useStore } from "../../../state/store";
import { LabSection } from "./common";

/** The sinks that are not a place the line was heard, named as such (DASH-SAY-013). */
const NOT_HEARD = new Set(["virtual", "mouth", "error"]);

/**
 * A sink's name in words (DASH-SAY-013). `dashboard` is every dashboard page's report under one name: this tab when this page
 * played the line, otherwise another dashboard page or the OBS sink page.
 */
export function sinkName(sink: string, here: boolean): string {
  switch (sink) {
    case "virtual": return "The virtual sink: no sink claimed the line";
    case "mouth": return "Mouth: no selected output was running";
    case "error": return "Synthesis failure";
    case "dashboard": return here ? "This tab" : "Another dashboard page or the OBS sink page";
    default: return sink;
  }
}

/** Where a line was or was not heard, for the verdict: "in this tab", "on discord". */
const heardOn = (sink: string, here: boolean): string =>
  sink === "dashboard" ? (here ? "in this tab" : "on another dashboard page or the OBS sink page") : `on ${sink}`;

const list = (names: string[]): string => (names.length <= 1 ? names.join("") : `${names.slice(0, -1).join(", ")} and ${names.at(-1)}`);

/** Seconds to one decimal. */
const seconds = (ms: number): string => `${(ms / 1000).toFixed(1)} s`;

/**
 * The one sentence above a timeline (DASH-SAY-014, DASH-SAY-017), the first that applies: not sent; spoken where a sink
 * played the line itself (a fallback clip is not the line); an output gave up; synthesis failed; mouth found no selected
 * output running; no sink claimed it; no sink reported the line before the timeout; waiting.
 */
// @spec DASH-SAY-014, DASH-SAY-017, DASH-SAY-025
export function verdict(line: SayLine): string {
  if (line.notSent !== undefined) return `Not sent: ${line.notSent}`;
  const played = line.sinks.filter((s) => s.playing && !NOT_HEARD.has(s.sink) && !isFallback(s));
  if (played.length) {
    const first = Math.min(...played.map((s) => s.playing!.ts));
    const after = line.brain ? `; audio started ${seconds(first - line.brain.ts)} after the brain took the line` : "";
    return `Spoken ${list(played.map((s) => heardOn(s.sink, line.playedHere)))}${after}.`;
  }
  const gaveUp = line.sinks.find((s) => s.failed && s.sink !== "error");
  if (gaveUp) return `Not spoken ${heardOn(gaveUp.sink, line.playedHere)}: the output gave up (${gaveUp.failed!.reason})${isFallback(gaveUp) ? "; the fallback line was said instead" : ""}.`;
  if (line.sinks.some((s) => s.sink === "error")) return "Not spoken: synthesis failed.";
  if (line.sinks.some((s) => s.sink === "mouth")) return "Not spoken by any output: no selected output was running.";
  if (line.sinks.some((s) => s.sink === "virtual")) return "Not spoken: no sink claimed it, so voice released the line.";
  if (line.refusedHere) return "Not spoken: the browser refused to play the preview in this tab.";
  if (line.timedOut) return "Not spoken: no sink reported the line.";
  return "Waiting for the line to be spoken.";
}

interface Step {
  key: string;
  name: string;
  meaning: string;
  /** Milliseconds after the line's `brain.say` (DASH-SAY-015); absent for Sent and for a step not reached. */
  ms?: number;
  /** Sent's time on the page's own clock. */
  clock?: string;
  reached: boolean;
}

/** The steps of a sink that reported (DASH-SAY-012): its playing, any failure and its done, a missing done waiting. */
function sinkSteps(s: SinkSteps, after: (ts: number) => number | undefined): Step[] {
  const steps: Step[] = [];
  const k = `sink-${s.sink}`;
  if (s.playing) {
    steps.push(isFallback(s)
      ? { key: `${k}-playing`, name: "Fallback", meaning: "Started playing the fallback clip in place of the line.", ms: after(s.playing.ts), reached: true }
      : { key: `${k}-playing`, name: "Playing", meaning: "Started playing the line.", ms: after(s.playing.ts), reached: true });
  }
  if (s.failed) {
    const fallback = s.failed.fallback !== undefined ? `; said the fallback line "${s.failed.fallback}" instead` : "";
    steps.push({ key: `${k}-failed`, name: "Failed", meaning: `Gave up: ${s.failed.reason}${fallback}.`, ms: after(s.failed.ts), reached: true });
  }
  if (s.done) {
    const how = s.sink === "error" ? "Synthesis failed: voice made no audio and ended the line."
      : s.done.interrupted ? "Done, interrupted: a stop cut the line."
      : s.done.final ? "Done, final: this sink stopped taking the line."
      : s.failed?.fallback !== undefined ? "Done: finished playing the fallback clip."
      : "Done: finished playing the line.";
    steps.push({ key: `${k}-done`, name: "Done", meaning: how, ms: after(s.done.ts), reached: true });
  } else if (s.playing && !sinkEnded(s)) steps.push({ key: `${k}-done`, name: "Done", meaning: "Finishes playing the line.", reached: false });
  return steps;
}

function StepItem({ step, waiting, slowest }: { step: Step; waiting: boolean; slowest: number }) {
  const time = step.clock ?? (step.ms !== undefined ? `+${step.ms} ms` : step.reached ? "" : waiting ? "waiting" : "not reached");
  return (
    <li className={step.reached ? "say-step" : "say-step say-step-pending"} aria-label={`${step.name}: ${time}`}>
      <span className="say-step-name">{step.name}</span>
      <span className="say-step-meaning">{step.meaning}</span>
      <span className="bar" aria-hidden="true" style={{ width: step.ms !== undefined ? `${(step.ms / slowest) * 100}%` : "0%" }} />
      <span className="say-step-time">{time}</span>
    </li>
  );
}

/** One line's timeline: its verdict, the connection and timeout notes, then its steps in order (DASH-SAY-012 to DASH-SAY-019). */
// @spec DASH-SAY-012, DASH-SAY-013, DASH-SAY-015, DASH-SAY-016, DASH-SAY-018, DASH-SAY-019
function Timeline({ line, connected }: { line: SayLine; connected: boolean }) {
  const waiting = lineWaiting(line);
  const after = (ts: number) => (line.brain ? Math.max(0, ts - line.brain.ts) : undefined);
  const head: Step[] = [
    line.sent
      ? { key: "sent", name: "Sent", meaning: "The dashboard accepted the line.", clock: new Date(line.sent.at).toLocaleTimeString(), reached: true }
      : line.answerLost
      ? { key: "sent", name: "Sent", meaning: "The dashboard accepted the line; the answer was lost.", reached: true }
      : { key: "sent", name: "Sent", meaning: line.notSent !== undefined ? `Not sent: ${line.notSent}` : "The dashboard accepts the line.", reached: false },
    line.brain
      ? { key: "brain", name: "Brain", meaning: `The brain took the line (reason ${line.brain.reason || "not given"}).`, ms: 0, reached: true }
      : { key: "brain", name: "Brain", meaning: "The brain takes the line.", reached: false },
    line.audio
      ? { key: "audio", name: "Audio", meaning: `Voice made ${seconds(line.audio.durationMs)} of audio.`, ms: after(line.audio.ts), reached: true }
      : { key: "audio", name: "Audio", meaning: "Voice makes the audio.", reached: false },
  ];
  const groups = line.sinks.map((s) => ({ sink: s.sink, steps: sinkSteps(s, after) }));
  const slowest = Math.max(1, ...[...head, ...groups.flatMap((g) => g.steps)].map((s) => s.ms ?? 0));
  return (
    <li>
      <article className="say-timeline stack-y" aria-label={`Line "${line.text}"`}>
        <p className="say-line"><q>{line.text}</q></p>
        <p className="say-verdict">{verdict(line)}</p>
        {waiting && !connected ? <p className="note note-warn">Connection lost</p> : null}
        {line.timedOut ? <p className="note note-warn">{`The line ended without a report: nothing was heard of it for ${LINE_TIMEOUT_MS / 60_000} minutes.`}</p> : null}
        <ol className="say-steps stage-bars">
          {head.map((s) => <StepItem key={s.key} step={s} waiting={waiting} slowest={slowest} />)}
          {groups.length === 0 ? <StepItem step={{ key: "playback", name: "Playback", meaning: "A sink plays the line.", reached: false }} waiting={waiting} slowest={slowest} /> : null}
        </ol>
        {groups.map((g) => (
          <div key={g.sink} className="say-sink" role="group" aria-label={sinkName(g.sink, line.playedHere)}>
            <p className="say-sink-name">{sinkName(g.sink, line.playedHere)}</p>
            <ol className="say-steps stage-bars">
              {g.steps.map((s) => <StepItem key={s.key} step={s} waiting={waiting} slowest={slowest} />)}
            </ol>
          </div>
        ))}
      </article>
    </li>
  );
}

/** What happened: the lines this page sent from the Mouth lab, newest first, the last 10 kept (DASH-SAY-011). */
// @spec DASH-SAY-011
export function WhatHappened() {
  const { say } = useRuntime();
  const lines = useStore(say.state, (s) => s.lines);
  const connected = useFeed((f) => f.status === "open");
  return (
    <LabSection title="What happened">
      {lines.length === 0 ? <p className="lab-note">Each line you send is followed here, from the brain to every sink that plays it.</p> : (
        <ol className="lab-list say-timelines" aria-label="Lines sent">
          {lines.map((l) => <Timeline key={l.id} line={l} connected={connected} />)}
        </ol>
      )}
    </LabSection>
  );
}
