// The Attention lab (design: Labs, Attention): would the co-host answer this, and barge-in.
import { LabSection, LabSettings, Wiring } from "./common";
import { InjectForm } from "./InjectForm";

// @spec DASH-BODY-LAB-090, DASH-BODY-LAB-091
export function AttentionLab() {
  return (
    <>
      <LabSection title="Would the co-host answer this?"><InjectForm kinds={["text"]} /></LabSection>
      <LabSection title="Barge-in"><LabSettings path="brain.salience" only={(k) => k === "barge_in" || k === "barge_in_min_words"} /></LabSection>
      <Wiring id="attention" />
    </>
  );
}
