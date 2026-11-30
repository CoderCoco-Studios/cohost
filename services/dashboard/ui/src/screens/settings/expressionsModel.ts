// The emotion map editor's model (design: Emotion map): the settings store's `expressions` document as the card edits it, a
// block per driver with its emotion values and its gestures as rows, and the pure functions that turn it back into the
// document, compare it with the one loaded, validate it as typed and place a server issue on its field.

/** The `expressions` document as `GET /avatar/expressions` answers it: a block per driver name. */
export type ExprDoc = Record<string, Record<string, unknown>>;

export interface GestureRow { id: number; name: string; value: string }

export interface BlockDraft {
  /** Every key of the block but `gestures`, in the block's order: the canonical emotions it maps and any other name. */
  values: Record<string, string>;
  gestures: GestureRow[];
  /** The loaded block held a `gestures` map, so the saved block keeps one even when it is emptied. */
  hasGestures: boolean;
}

export interface ExprDraft {
  /** Block names in the loaded document's order, then each block first edited on the card. */
  order: string[];
  blocks: Record<string, BlockDraft>;
  /** The blocks the loaded document held: such a block is saved even when every row is emptied. */
  loaded: string[];
}

/** The canonical emotions, in the order the card shows them (config `Emotion`). */
export const EMOTIONS = ["neutral", "happy", "laugh", "surprised", "smug", "sad", "angry", "confused", "think"] as const;

/** The browser driver's built-in expression for an emotion its block leaves out (avatar AVATAR-BRW-007); "" is none. */
export const BROWSER_DEFAULTS: Record<string, string> = {
  neutral: "", happy: "happy", laugh: "happy", surprised: "surprised", smug: "relaxed", sad: "sad", angry: "angry", confused: "sad", think: "",
};

/** The VRM 1.0 emotion presets the `browser` rows suggest after the model's own names. */
export const VRM_PRESETS = ["happy", "angry", "sad", "relaxed", "surprised"] as const;

/** The longest value of the `browser` block (config CFG-SCH-101). */
export const BROWSER_MAX = 64;

let nextRow = 1;
export const gestureRow = (name = "", value = ""): GestureRow => ({ id: nextRow++, name, value });

const isObject = (v: unknown): v is Record<string, unknown> => typeof v === "object" && v !== null && !Array.isArray(v);

/** The card's draft of a loaded document. */
export function draftOf(doc: ExprDoc): ExprDraft {
  const blocks: Record<string, BlockDraft> = {};
  for (const [name, block] of Object.entries(doc)) {
    const values: Record<string, string> = {};
    const gestures: GestureRow[] = [];
    for (const [k, v] of Object.entries(isObject(block) ? block : {})) {
      if (k === "gestures") { for (const [g, gv] of Object.entries(isObject(v) ? v : {})) gestures.push(gestureRow(g, String(gv))); }
      else values[k] = String(v);
    }
    blocks[name] = { values, gestures, hasGestures: isObject(block) && "gestures" in block };
  }
  return { order: Object.keys(doc), blocks, loaded: Object.keys(doc) };
}

const emptyBlock = (): BlockDraft => ({ values: {}, gestures: [], hasGestures: false });
export const blockOf = (d: ExprDraft, name: string): BlockDraft => d.blocks[name] ?? emptyBlock();

/** `d` with block `name` replaced by `fn` of it; a block the document did not hold joins the order. */
export function withBlock(d: ExprDraft, name: string, fn: (b: BlockDraft) => BlockDraft): ExprDraft {
  return { ...d, order: d.order.includes(name) ? d.order : [...d.order, name], blocks: { ...d.blocks, [name]: fn(blockOf(d, name)) } };
}

/** Sets a key of a block, or leaves it out with `undefined`. */
export function setValue(d: ExprDraft, name: string, key: string, value: string | undefined): ExprDraft {
  return withBlock(d, name, (b) => {
    const values = { ...b.values };
    if (value === undefined) delete values[key];
    else values[key] = value;
    return { ...b, values };
  });
}

/** The document the draft saves: every block the loaded document held, and every other block that holds a row. */
export function docOf(d: ExprDraft): ExprDoc {
  const out: ExprDoc = {};
  for (const name of d.order) {
    const b = blockOf(d, name);
    const keep = d.loaded.includes(name) || Object.keys(b.values).length > 0 || b.gestures.length > 0;
    if (!keep) continue;
    out[name] = { ...b.values, ...(b.hasGestures || b.gestures.length > 0 ? { gestures: Object.fromEntries(b.gestures.map((g) => [g.name, g.value])) } : {}) };
  }
  return out;
}

/** JSON with every object's keys sorted, so two documents that differ only in key order compare equal. */
function canonical(v: unknown): string {
  if (Array.isArray(v)) return `[${v.map(canonical).join(",")}]`;
  if (isObject(v)) return `{${Object.keys(v).toSorted().map((k) => `${JSON.stringify(k)}:${canonical(v[k])}`).join(",")}}`;
  return JSON.stringify(v);
}
export const sameDoc = (a: ExprDoc, b: ExprDoc): boolean => canonical(a) === canonical(b);

/** The field id of a block's key, and of a gesture row's name. */
export const valueField = (block: string, key: string): string => `${block}\u0000${key}`;
export const gestureField = (block: string, id: number): string => `${block}\u0000#${id}`;

/** The problems the card finds as the owner types, by field id. */
export function validateDraft(d: ExprDraft): Record<string, string> {
  const out: Record<string, string> = {};
  for (const name of d.order) {
    const b = blockOf(d, name);
    if (name === "browser") {
      for (const [k, v] of Object.entries(b.values)) if (v.length > BROWSER_MAX) out[valueField(name, k)] = `Must be at most ${BROWSER_MAX} characters.`;
    }
    const seen = new Set<string>();
    for (const g of b.gestures) {
      if (g.name.trim() === "") out[gestureField(name, g.id)] = "Name the gesture, or remove it.";
      else if (seen.has(g.name)) out[gestureField(name, g.id)] = "This name is already used by another gesture in this block.";
      seen.add(g.name);
    }
  }
  return out;
}

/**
 * The field a server issue belongs to: its path without `expressions.` names a block the card shows and then a key of it
 * (`<block>.<key>`) or a gesture (`<block>.gestures.<name>`). Undefined when no field matches.
 */
export function issueField(d: ExprDraft, blocks: readonly string[], path: string): string | undefined {
  if (!path.startsWith("expressions.")) return undefined;
  const rest = path.slice("expressions.".length);
  const name = [...blocks].toSorted((a, b) => b.length - a.length).find((n) => rest.startsWith(`${n}.`));
  if (name === undefined) return undefined;
  const key = rest.slice(name.length + 1);
  const b = blockOf(d, name);
  if (key.startsWith("gestures.")) {
    const row = b.gestures.find((g) => g.name === key.slice("gestures.".length));
    return row ? gestureField(name, row.id) : undefined;
  }
  return (EMOTIONS as readonly string[]).includes(key) || key in b.values ? valueField(name, key) : undefined;
}
