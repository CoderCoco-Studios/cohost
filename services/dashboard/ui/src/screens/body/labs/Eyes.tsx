// The Eyes lab (design: Labs, Eyes): show it a frame, and what the eyes saw.
import { useFeed } from "../../../state/hooks";
import { LabSection, LabSettings, Wiring } from "./common";
import { InjectForm } from "./InjectForm";

// @spec DASH-BODY-LAB-040, DASH-BODY-LAB-041
export function EyesLab() {
  const events = useFeed((f) => f.events);
  const seen = events.filter((e) => e.type === "vision.summary");
  const frame = events.filter((e) => e.type === "inject.result" && e.source === "eyes").at(-1);
  const d = (v: unknown) => (typeof v === "string" ? v : "");
  return (
    <>
      <LabSection title="Show it a frame"><InjectForm kinds={["image"]} /></LabSection>
      <LabSection title="What the eyes saw">
        <ul className="lab-list">
          {seen.map((e) => (
            <li key={e.id}>{d(e.data.text)} <span className="tag">{e.data.changed === true ? "screen changed" : e.data.changed === false ? "no change" : "change not judged"}</span></li>
          ))}
        </ul>
        {seen.length === 0 ? <p className="lab-note">Nothing seen yet.</p> : null}
        {frame ? <p>{`Test frame: ${frame.data.ok ? "captioned" : "failed"}${d(frame.data.detail) ? ` · ${d(frame.data.detail)}` : ""}`}</p> : null}
        <LabSettings path="vision" only={(k) => /prompt|model/.test(k)} />
      </LabSection>
      <Wiring id="eyes" />
    </>
  );
}
