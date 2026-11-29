// The Brain lab (design: Labs, Brain): what the lobes are, and one tile per lobe that opens its lab.
import { Status, type StatusInfo } from "../../../components/Status";
import { LOBES, part, type PartId } from "../parts";
import { LabSection, Wiring } from "./common";

// @spec DASH-BODY-LAB-070
export function BrainLab({ onOpen, statuses }: { onOpen: (id: PartId) => void; statuses: Partial<Record<PartId, StatusInfo>> }) {
  return (
    <>
      <LabSection title="The lobes">
        <p>The brain is several units that only talk over the bus: Thinking (cortex and its tools) writes the replies, Attention (salience) decides what is worth answering, Mood (affect) keeps the running mood, Persona is the personality every reply starts from, Short-term memory is the window of recent events each region keeps, and Long-term memory (memory) remembers viewers.</p>
        <div className="lab-tiles">
          {LOBES.map((id) => {
            const p = part(id)!, st = statuses[id];
            return (
              <button key={id} type="button" className="tile" aria-label={`${p.name}${st ? `, ${st.word}` : ""}`} onClick={() => onOpen(id)}>
                <span className="tile-name">{p.name}</span>{" "}
                {st ? <Status status={st.status} label={st.word} /> : null}{" "}
                <span className="tile-read small muted">{p.about}</span>
              </button>
            );
          })}
        </div>
      </LabSection>
      <Wiring id="brain" />
    </>
  );
}
