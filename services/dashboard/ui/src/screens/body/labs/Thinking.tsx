// The Thinking lab (design: Labs, Thinking): the model, something to react to, and what the brain did.
import { useFeed } from "../../../state/hooks";
import type { FeedEvent } from "../../../state/types";
import { rowText } from "../feedRows";
import { LabSection, LabSettings, Wiring } from "./common";
import { InjectForm } from "./InjectForm";

/** The stages a line's `timing` stamps measure, each from one stamp to another (DASH-BODY-LAB-083). */
const STAGES: [name: string, from: string, to: string][] = [
  ["recall and lookups", "focusedAt", "llmStartedAt"], ["model", "llmStartedAt", "llmEndedAt"], ["critic", "llmEndedAt", "criticEndedAt"], ["tools", "toolStartedAt", "toolEndedAt"],
];

/** The bars of a line: one per stage whose two stamps it carries, with its length in ms. */
export function stageBars(timing: unknown): { name: string; ms: number }[] {
  if (!timing || typeof timing !== "object") return [];
  const t = timing as Record<string, unknown>;
  return STAGES.flatMap(([name, a, b]) => (typeof t[a] === "number" && typeof t[b] === "number" ? [{ name, ms: Math.max(0, (t[b] as number) - (t[a] as number)) }] : []));
}

function Line({ say, text }: { say: FeedEvent; text: string }) {
  const bars = stageBars(say.data.timing);
  const slowest = Math.max(1, ...bars.map((b) => b.ms));
  return (
    <li>
      <p>{text} {typeof say.data.reason === "string" ? <span className="small muted">{`because: ${say.data.reason}`}</span> : null}</p>
      {bars.length ? (
        <ul className="stage-bars">
          {bars.map((b) => (
            <li key={b.name} aria-label={`${b.name} ${b.ms} ms`}>
              <span>{b.name}</span><span className="bar" style={{ width: `${(b.ms / slowest) * 100}%` }} /><span>{`${b.ms} ms`}</span>
            </li>
          ))}
        </ul>
      ) : null}
    </li>
  );
}

// @spec DASH-BODY-LAB-080, DASH-BODY-LAB-081, DASH-BODY-LAB-082, DASH-BODY-LAB-083
export function ThinkingLab() {
  const events = useFeed((f) => f.events);
  const lines = useFeed((f) => f.lines);
  const status = useFeed((f) => f.latest["brain.status"]);
  const says = events.filter((e) => e.type === "brain.say");
  const tools = events.filter((e) => e.type.startsWith("tool."));
  const s = (v: unknown) => (typeof v === "string" ? v : "");
  return (
    <>
      <LabSection title="Model"><LabSettings path="llm" /></LabSection>
      <LabSection title="Give it something to react to"><InjectForm kinds={["text"]} /></LabSection>
      <LabSection title="What the brain did">
        <p>{status ? `Now: ${s(status.data.state)}${s(status.data.detail) ? ` · ${s(status.data.detail)}` : ""}` : <span className="lab-note">No status from the brain yet.</span>}</p>
        <ul className="lab-list">{says.map((e) => <Line key={e.id} say={e} text={lines[s(e.data.id)]?.text ?? s(e.data.text)} />)}</ul>
        {tools.length ? <ul className="lab-list">{tools.map((e) => <li key={e.id}><span className="mono small">{e.type}</span> {rowText(e)}</li>)}</ul> : null}
      </LabSection>
      <Wiring id="thinking" />
    </>
  );
}
