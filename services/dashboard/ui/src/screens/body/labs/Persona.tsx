// The Persona lab (design: Labs, Persona): the personality editor, the Settings screen's own, and the reflection pass.
import { MaintenanceAction } from "../../services/MaintenanceAction";
import { Personality } from "../../settings/Personality";
import { LabSection, Wiring } from "./common";

// @spec DASH-BODY-LAB-110, DASH-BODY-LAB-111
export function PersonaLab() {
  return (
    <>
      <LabSection title="Who the co-host is"><Personality /></LabSection>
      <LabSection title="Reflection"><MaintenanceAction kind="reflect" /></LabSection>
      <Wiring id="persona" />
    </>
  );
}
