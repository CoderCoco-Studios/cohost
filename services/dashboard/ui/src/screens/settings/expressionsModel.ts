// The emotion map editor's model (design: Emotion map): the settings store's `expressions` document as the card edits it, a
// block per driver with its emotion values and its gestures as rows, and the pure functions that turn it back into the
// document, compare it with the one loaded, validate it as typed and place a server issue on its field.

/** The `expressions` document as `GET /avatar/expressions` answers it: a block per driver name. */
export type ExprDoc = Record<string, Record<string, unknown>>;

export interface GestureRow {
  id: number; name: string; value: string;
  /** The owner added or changed the row: its name is saved trimmed. A row loaded and left alone keeps its stored name exactly. */
  touched?: boolean;
}

/** The name a row is saved under (DASH-SET-039). */
export const savedName = (g: GestureRow): string => (g.touched ? g.name.trim() : g.name);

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
export const gestureRow = (name = "", value = "", touched = false): GestureRow => ({ id: nextRow++, name, value, ...(touched ? { touched } : {}) });

const isObject = (v: unknown): v is Record<string, unknown> => typeof v === "object" && v !== null && !Array.isArray(v);

/**
 * A record with no prototype, filled from `src`: a block or key named `__proto__` (which `JSON.parse` makes an own property) is
 * then an ordinary entry, kept and assigned like any other, never the object's prototype.
 */
function dict<T>(src: Record<string, T> = {}): Record<string, T> {
  const out = Object.create(null) as Record<string, T>;
  for (const [k, v] of Object.entries(src)) out[k] = v;
  return out;
}
const own = (o: object, k: string): boolean => Object.hasOwn(o, k);

/** The card's draft of a loaded document. */
export function draftOf(doc: ExprDoc): ExprDraft {
  const blocks = dict<BlockDraft>();
  for (const [name, block] of Object.entries(doc)) {
    const values = dict<string>();
    const gestures: GestureRow[] = [];
    for (const [k, v] of Object.entries(isObject(block) ? block : {})) {
      if (k === "gestures") { for (const [g, gv] of Object.entries(isObject(v) ? v : {})) gestures.push(gestureRow(g, String(gv))); }
      else values[k] = String(v);
    }
    blocks[name] = { values, gestures, hasGestures: isObject(block) && own(block, "gestures") };
  }
  return { order: Object.keys(doc), blocks, loaded: Object.keys(doc) };
}

const emptyBlock = (): BlockDraft => ({ values: dict<string>(), gestures: [], hasGestures: false });
export const blockOf = (d: ExprDraft, name: string): BlockDraft => (own(d.blocks, name) ? d.blocks[name]! : emptyBlock());

/** `d` with block `name` replaced by `fn` of it; a block the document did not hold joins the order. */
export function withBlock(d: ExprDraft, name: string, fn: (b: BlockDraft) => BlockDraft): ExprDraft {
  const blocks = dict(d.blocks);
  blocks[name] = fn(blockOf(d, name));
  return { ...d, order: d.order.includes(name) ? d.order : [...d.order, name], blocks };
}

/** Sets a key of a block, or leaves it out with `undefined`. */
export function setValue(d: ExprDraft, name: string, key: string, value: string | undefined): ExprDraft {
  return withBlock(d, name, (b) => {
    const values = dict(b.values);
    if (value === undefined) delete values[key];
    else values[key] = value;
    return { ...b, values };
  });
}

/** The document the draft saves: every block the loaded document held, and every other block that holds a row. */
export function docOf(d: ExprDraft): ExprDoc {
  const out = dict<Record<string, unknown>>();
  for (const name of d.order) {
    const b = blockOf(d, name);
    const keep = d.loaded.includes(name) || Object.keys(b.values).length > 0 || b.gestures.length > 0;
    if (!keep) continue;
    const block = dict<unknown>(b.values);
    // A row the owner touched is saved with its name trimmed; any other keeps its stored name (DASH-SET-039).
    if (b.hasGestures || b.gestures.length > 0) block.gestures = dict(Object.fromEntries(b.gestures.map((g) => [savedName(g), g.value])));
    out[name] = block;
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
    // Names are compared as they would be saved, and only a row the owner touched must have one: a stored row the schema
    // accepts (an empty name, two names that differ by spaces) is never flagged until it is edited (DASH-SET-039).
    for (const g of b.gestures) {
      const gname = savedName(g);
      if (g.touched && gname === "") out[gestureField(name, g.id)] = "Name the gesture, or remove it.";
      else if (seen.has(gname)) out[gestureField(name, g.id)] = "This name is already used by another gesture in this block.";
      seen.add(gname);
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
    const row = b.gestures.find((g) => savedName(g) === key.slice("gestures.".length));
    return row ? gestureField(name, row.id) : undefined;
  }
  return (EMOTIONS as readonly string[]).includes(key) || own(b.values, key) ? valueField(name, key) : undefined;
}
