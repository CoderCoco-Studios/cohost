// The part map (design: The Body page, Parts): the one place a part of the co-host's body is defined. The figure, the status
// strip, the feed's scoping and the event flow's targets all read it.

export type OrganId = "eyes" | "ears" | "mouth" | "spine" | "nerves" | "brain";
export type LobeId = "thinking" | "attention" | "mood" | "persona" | "short-term-memory" | "long-term-memory";
export type PartId = OrganId | LobeId;

export interface Part {
  id: PartId;
  /** The part's name as the page shows it ("Short-term memory"). */
  name: string;
  /** Its hash, `#body/<organ>` or `#body/brain/<lobe>`. */
  hash: string;
  /** One line on what the part is, for its lab's heading. */
  about: string;
  /** The units whose heartbeats give its status (empty for the Spine, whose status is the bus reachability). */
  units: readonly string[];
  /** The bus event types it owns; a `control` it owns is written `control:<cmd>`. */
  types: readonly string[];
  /** True for a brain lobe. */
  lobe: boolean;
}

/** The organs, in the order of DASH-BODY-004. */
export const ORGANS: readonly OrganId[] = ["eyes", "ears", "mouth", "spine", "nerves", "brain"];
/** The lobes, in the order of DASH-BODY-004. */
export const LOBES: readonly LobeId[] = ["thinking", "attention", "mood", "persona", "short-term-memory", "long-term-memory"];

type Def = Omit<Part, "id" | "hash" | "lobe">;
const LOBE_DEFS: Record<LobeId, Def> = {
  thinking: {
    name: "Thinking", about: "cortex and the language model, and the tools it calls", units: ["cortex", "tools"],
    types: ["brain.say", "brain.clause", "brain.status", "tool.request", "tool.confirm", "tool.answer", "tool.result", "tool.timer", "control:say"],
  },
  attention: { name: "Attention", about: "salience: what is worth answering, and barge-in", units: ["salience"], types: ["attention.focus", "attention.resolve"] },
  mood: { name: "Mood", about: "affect: the running mood", units: ["affect"], types: ["affect.state"] },
  persona: { name: "Persona", about: "the personality document every reply starts from, read by cortex", units: ["cortex"], types: ["control:reload_personality"] },
  "short-term-memory": {
    name: "Short-term memory", about: "the working-memory window each region keeps, kept by cortex", units: ["cortex"], types: ["control:forget_context"],
  },
  "long-term-memory": { name: "Long-term memory", about: "viewer memory, recall and consolidation", units: ["memory"], types: ["memory.recall.request", "memory.recall.reply"] },
};
const union = (lists: readonly (readonly string[])[]): string[] => [...new Set(lists.flat())];
const ORGAN_DEFS: Record<OrganId, Def> = {
  eyes: { name: "Eyes", about: "screen vision", units: ["eyes"], types: ["vision.summary"] },
  ears: { name: "Ears", about: "listening and transcription", units: ["ears"], types: ["speech.partial", "speech.early", "speech.retracted", "speech.heard"] },
  mouth: {
    name: "Mouth", about: "the body outputs: synthesis, playback and the avatar", units: ["voice", "mouth", "avatar"],
    types: ["voice.utterance", "voice.playing", "voice.done", "voice.failed", "voice.stop", "avatar.state"],
  },
  spine: { name: "Spine", about: "the bus every part talks over", units: [], types: ["inject.request", "inject.result", "service.lifecycle", "control"] },
  nerves: { name: "Nerves", about: "the connections to the outside: chat and the Discord connector", units: ["chat", "connector-discord"], types: ["chat.message", "chat.removed"] },
  brain: {
    name: "Brain", about: "the six lobes: thinking, attention, mood, persona and the two memories",
    units: union(LOBES.map((l) => LOBE_DEFS[l].units)), types: union(LOBES.map((l) => LOBE_DEFS[l].types)),
  },
};

/** Every part: the organs, then the lobes. */
// @spec DASH-BODY-002, DASH-BODY-004, DASH-BODY-027, DASH-BODY-028, DASH-BODY-029, DASH-BODY-030, DASH-BODY-031, DASH-BODY-032, DASH-BODY-033, DASH-BODY-034, DASH-BODY-035, DASH-BODY-036, DASH-BODY-037, DASH-BODY-038
export const PARTS: readonly Part[] = [
  ...ORGANS.map((id) => ({ id, hash: `#body/${id}`, lobe: false, ...ORGAN_DEFS[id] })),
  ...LOBES.map((id) => ({ id, hash: `#body/brain/${id}`, lobe: true, ...LOBE_DEFS[id] })),
];

const BY_ID = new Map<PartId, Part>(PARTS.map((p) => [p.id, p]));
const BY_HASH = new Map<string, Part>(PARTS.map((p) => [p.hash, p]));

/** The part with this id. */
export function part(id: PartId): Part | undefined {
  return BY_ID.get(id);
}

/** The part a hash names (`#body/eyes`, `#body/brain/mood`), or undefined. */
export function partByHash(hash: string): Part | undefined {
  return BY_HASH.get(hash);
}

/** Whether a string is a part id. */
export const isPartId = (s: string): s is PartId => BY_ID.has(s as PartId);

// Owner of each type (and of `control:<cmd>`), the lobes before the Brain so a type is a lobe's, never the Brain's.
const OWNER = new Map<string, PartId>();
for (const p of PARTS) if (p.id !== "brain" && p.id !== "spine") for (const t of p.types) OWNER.set(t, p.id);

/** The part the map gives an event to: the Spine for every type no other part owns (DASH-BODY-003). */
// @spec DASH-BODY-003
export function ownerOf(ev: { type: string; data?: unknown }): PartId {
  if (ev.type === "control") {
    const cmd = ev.data && typeof ev.data === "object" ? (ev.data as { cmd?: unknown }).cmd : undefined;
    return (typeof cmd === "string" ? OWNER.get(`control:${cmd}`) : undefined) ?? "spine";
  }
  return OWNER.get(ev.type) ?? "spine";
}

/** The lab a part's Back control opens: the Brain's from a lobe, the overview (undefined) from any other (DASH-BODY-010). */
export const parentOf = (id: PartId): PartId | undefined => (part(id)?.lobe ? "brain" : undefined);
