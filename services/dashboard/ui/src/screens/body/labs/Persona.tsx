// The Persona lab (design: Labs, Persona): the personality editor, the Settings screen's own.
import { Personality } from "../../settings/Personality";
import { LabSection, Wiring } from "./common";

// @spec DASH-BODY-LAB-110
export function PersonaLab() {
  return (
    <>
      <LabSection title="Who the co-host is"><Personality /></LabSection>
      <Wiring id="persona" />
    </>
  );
}
