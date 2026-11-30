// The labs, one per part (design: The Body page, Labs).
import type { ReactNode } from "react";
import type { StatusInfo } from "../../../components/Status";
import type { BodyModel } from "../model";
import type { PartId } from "../parts";
import { AttentionLab } from "./Attention";
import { BrainLab } from "./Brain";
import { EarsLab } from "./Ears";
import { EyesLab } from "./Eyes";
import { LongTermMemoryLab } from "./LongTermMemory";
import { MoodLab } from "./Mood";
import { MouthLab } from "./Mouth";
import { NervesLab } from "./Nerves";
import { PersonaLab } from "./Persona";
import { ShortTermMemoryLab } from "./ShortTermMemory";
import { SpineLab } from "./Spine";
import { ThinkingLab } from "./Thinking";

export interface LabProps {
  model: BodyModel;
  onOpen: (id: PartId) => void;
  statuses: Partial<Record<PartId, StatusInfo>>;
  /** The unit and bus event type the Spine lab's raw event form opens with, from `#body/spine?unit=&type=` (DASH-BODY-UI-078). */
  pick?: { unit?: string; type?: string } | undefined;
}

/**
 * Each part's lab content: its sections, ending with its Wiring list. Every action goes through an existing dashboard route
 * with the api client, so a 401 opens the Access dialog, and reports its outcome beside itself (DASH-BODY-LAB-001).
 */
// @spec DASH-BODY-LAB-001
export const LABS: Record<PartId, (p: LabProps) => ReactNode> = {
  eyes: () => <EyesLab />,
  ears: () => <EarsLab />,
  mouth: () => <MouthLab />,
  spine: ({ model, pick }) => <SpineLab model={model} pick={pick} />,
  nerves: () => <NervesLab />,
  brain: ({ onOpen, statuses }) => <BrainLab onOpen={onOpen} statuses={statuses} />,
  thinking: () => <ThinkingLab />,
  attention: () => <AttentionLab />,
  mood: () => <MoodLab />,
  persona: () => <PersonaLab />,
  "short-term-memory": () => <ShortTermMemoryLab />,
  "long-term-memory": () => <LongTermMemoryLab />,
};
