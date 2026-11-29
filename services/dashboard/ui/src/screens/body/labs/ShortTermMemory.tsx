// The Short-term memory lab (design: Labs, Short-term memory): the working-memory window's settings, and Wipe context.
import { LabSection, LabSettings, Wiring } from "./common";
import { WipeContext } from "./WipeContext";

// @spec DASH-BODY-LAB-120
export function ShortTermMemoryLab() {
  return (
    <>
      <LabSection title="What the brain has in view"><LabSettings path="brain" only={(k) => k.startsWith("working_memory_")} /></LabSection>
      <WipeContext />
      <Wiring id="short-term-memory" />
    </>
  );
}
