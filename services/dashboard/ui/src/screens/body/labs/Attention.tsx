// The Attention lab (design: Labs, Attention): would the co-host answer this, and barge-in.
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useRuntime } from "../../../app/providers";
import { LabSection, LabSettings, Wiring } from "./common";
import { InjectForm } from "./InjectForm";
import { RESULT_CACHE, RESULT_TIMEOUT_MS } from "./inject";
import type { Timers } from "./useInjectStatus";

/** The members of an `attention.focus` the lab states. */
interface Focus { reason?: string; score?: number; focus?: { kind?: string; who?: string; text?: string; eventId?: string } }

/** What attention did with the last test input: nothing sent, waiting on its event, the focus that named it, or none in time. */
type Followed = { kind: "idle" } | { kind: "sent" } | { kind: "waiting"; eventId: string } | { kind: "focused"; focus: Focus } | { kind: "none" };

const focusText = (f: Focus): string => {
  const score = typeof f.score === "number" ? `, score ${f.score.toFixed(2)}` : "";
  const what = f.focus ? `${f.focus.kind ?? "event"}${f.focus.who ? ` from ${f.focus.who}` : ""}: ${f.focus.text ?? ""}` : "no event";
  return `Focused (${f.reason ?? "no reason"}${score}) on ${what}`;
};

/**
 * Follows a test input to attention (DASH-BODY-LAB-092): once the bus id of the event the input put on the bus is known, it
 * shows the `attention.focus` whose `focus.eventId` is that id, taken from a cache of the last focuses when it came first, or
 * "none followed" after 10 s. A new send clears it; the timer is cleared on a match, on the next send and on unmount.
 */
// @spec DASH-BODY-LAB-092
function useFollowFocus(timers: Timers) {
  const { feed } = useRuntime();
  const [followed, setFollowed] = useState<Followed>({ kind: "idle" });
  const seen = useRef(new Map<string, Focus>());
  const waiting = useRef<{ eventId: string; timer: number } | null>(null);
  const timersRef = useRef(timers);
  timersRef.current = timers;

  const stop = useCallback(() => {
    if (waiting.current) timersRef.current.clear(waiting.current.timer);
    waiting.current = null;
  }, []);

  useEffect(() => feed.onEvent((ev) => {
    if (ev.type !== "attention.focus") return;
    const f = ev.data as Focus;
    const id = f.focus?.eventId;
    if (typeof id !== "string") return;
    seen.current.set(id, f);
    if (seen.current.size > RESULT_CACHE) seen.current.delete(seen.current.keys().next().value as string);
    if (waiting.current?.eventId === id) { stop(); setFollowed({ kind: "focused", focus: f }); }
  }), [feed, stop]);

  useEffect(() => stop, [stop]);

  return {
    followed,
    sent: useCallback(() => { stop(); setFollowed({ kind: "sent" }); }, [stop]),
    published: useCallback((eventId: string) => {
      stop();
      const early = seen.current.get(eventId);
      if (early) { setFollowed({ kind: "focused", focus: early }); return; }
      setFollowed({ kind: "waiting", eventId });
      const timer = timersRef.current.set(() => { waiting.current = null; setFollowed({ kind: "none" }); }, RESULT_TIMEOUT_MS);
      waiting.current = { eventId, timer };
    }, [stop]),
  };
}

const followedText = (f: Followed): string => {
  switch (f.kind) {
    case "idle": return "Send a test input to see whether attention focuses on it.";
    case "sent": return ""; // the test input's own status line reports the send until the event's id is known
    case "waiting": return `Waiting for a focus on event ${f.eventId}…`;
    case "focused": return focusText(f.focus);
    case "none": return `none followed: no attention.focus named the event within ${RESULT_TIMEOUT_MS / 1000} s`;
  }
};

// @spec DASH-BODY-LAB-090, DASH-BODY-LAB-091, DASH-BODY-LAB-092
export function AttentionLab() {
  const rt = useRuntime();
  const timers = useMemo<Timers>(() => ({ set: rt.setTimeout, clear: rt.clearTimeout }), [rt]);
  const follow = useFollowFocus(timers);
  return (
    <>
      <LabSection title="Would the co-host answer this?">
        <InjectForm kinds={["text"]} timers={timers} onSend={follow.sent} onPublished={follow.published} />
        <p className="lab-note" role="status" aria-label="What attention did">{followedText(follow.followed)}</p>
      </LabSection>
      <LabSection title="Barge-in"><LabSettings path="brain.salience" only={(k) => k === "barge_in" || k === "barge_in_min_words"} /></LabSection>
      <Wiring id="attention" />
    </>
  );
}
