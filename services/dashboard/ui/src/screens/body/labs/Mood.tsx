// The Mood lab (design: Labs, Mood): the mood right now, and what moved it.
import { useFeed } from "../../../state/hooks";
import { LabSection, LabSettings, Wiring } from "./common";

const num = (v: unknown): string => (typeof v === "number" ? v.toFixed(2) : "—");
const str = (v: unknown): string => (typeof v === "string" ? v : "");

// @spec DASH-BODY-LAB-100, DASH-BODY-LAB-101
export function MoodLab() {
  const latest = useFeed((f) => f.latest["affect.state"]);
  const events = useFeed((f) => f.events);
  const moves = events.filter((e) => e.type === "affect.state").toReversed();
  return (
    <>
      <LabSection title="Mood right now">
        {latest ? (
          <dl className="lab-list">
            <div><dt>Valence</dt><dd>{num(latest.data.valence)}</dd></div>
            <div><dt>Arousal</dt><dd>{num(latest.data.arousal)}</dd></div>
            <div><dt>Mood</dt><dd>{str(latest.data.mood)}</dd></div>
          </dl>
        ) : <p className="lab-note">No mood reported yet.</p>}
      </LabSection>
      <LabSection title="What moved it">
        <ul className="lab-list">
          {moves.map((e) => <li key={e.id}>{`${num(e.data.valence)} ${str(e.data.mood)}`}{str(e.data.cause) ? <span className="small muted">{` · ${str(e.data.cause)}`}</span> : null}</li>)}
        </ul>
        {moves.length === 0 ? <p className="lab-note">Nothing has moved it since this page opened.</p> : null}
        <LabSettings path="brain.affect" />
      </LabSection>
      <Wiring id="mood" />
    </>
  );
}
