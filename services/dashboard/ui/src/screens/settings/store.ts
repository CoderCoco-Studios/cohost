// The Settings screen's state: the schema, each section's loaded values and edits, the restart list, the secret writes and
// the personality text. It lives outside the React tree (one per runtime) so edits and the restart banner survive moving
// between sections and screens, as the design requires (DASH-SET-006, DASH-SET-007), and so `beforeunload` can see them.
import { createStore, useStore, type Store } from "../../state/store";
import type { Api, ApiResult } from "../../state/api";
import { useRuntime } from "../../app/providers";
import { keyPath, parseSchema, matchIssue, type KeyRead, type SchemaModel, type SectionModel } from "./schemaModel";
import { toWire, validateKey } from "./validate";
import { docOf, draftOf, issueField, sameDoc, validateDraft, type ExprDoc, type ExprDraft } from "./expressionsModel";

export interface Issue { path: string; message: string }
export interface EditedKey {
  /** The value the save leaves. For a reset it is the schema default, or `undefined` for a key without one. */
  value: unknown;
  /** A message the control raised itself (text that is not JSON). */
  error?: string;
  /** The key is reset to its default: the save removes its stored value instead of writing one (DASH-SET-042). */
  reset?: true;
}

export interface SectionState {
  status: "loading" | "ready" | "error";
  error?: string;
  etag?: string;
  keys: Record<string, KeyRead>;
  /** Dotted paths of keys the file holds under this section that the schema does not define (`unknown` of the read). */
  unknown: string[];
  edits: Record<string, EditedKey>;
  /** The issues the last Check or Save answered with. */
  issues: Issue[];
  /** The file changed since `etag` was read: a save answered 409, or the re-read after a lost answer showed another etag. */
  conflict: boolean;
  /** The file's etag when `conflict` was found; Discard takes it so the next save is not refused again. */
  currentEtag?: string;
}

export type BarState =
  | { kind: "idle" }
  | { kind: "busy"; what: "check" | "save" }
  | { kind: "ok"; message: string; warnings: string[] }
  | { kind: "error"; message: string };

export interface RestartState {
  units: string[];
  warnings: string[];
  running: boolean;
  /** The result of the last attempt per unit; a unit that restarted leaves the list. */
  results: Record<string, { ok: boolean; detail: string }>;
}

export type PersonalityState =
  | { status: "loading" | "error"; error?: string; loaded: ""; text: ""; saving: false; message?: undefined; failure?: undefined }
  | { status: "ready"; error?: undefined; loaded: string; text: string; saving: boolean; message?: string; failure?: string;
      /** The reflection pass changed the stored personality while this text held unsaved edits, which were kept (DASH-SET-041). */
      changedByReflection?: boolean };

/** The Emotion map card's state (DASH-SET-036 to DASH-SET-040): the `expressions` document as loaded, the card's draft of it and its save. */
export interface ExpressionsState {
  status: "loading" | "ready" | "error";
  error?: string;
  /** The store's revision the map was loaded or last saved at. */
  etag?: string;
  loaded: ExprDoc;
  draft: ExprDraft;
  saving: boolean;
  /** "Saved" after a 2xx answer. */
  message?: string;
  warnings: string[];
  failure?: string;
  /** A save answered 409: the store changed since the map was loaded. */
  conflict: boolean;
  /** The issues the last save answered with. */
  issues: Issue[];
}

export interface SettingsState {
  schema: { status: "loading" | "ready" | "error"; error?: string; model?: SchemaModel };
  sections: Record<string, SectionState>;
  bars: Record<string, BarState>;
  restart: RestartState;
  personality: PersonalityState;
  expressions: ExpressionsState;
}

export const PERSONALITY_CAP = 64 * 1024;
export const personalityBytes = (text: string): number => new TextEncoder().encode(text).length;

const same = (a: unknown, b: unknown): boolean => JSON.stringify(a) === JSON.stringify(b);
/**
 * Whether a key as read holds `value`. "Not set" is written as an empty string, which the file's reader takes for no value at all:
 * it reads back as a literal with no `value` and a raw text of `""`.
 */
const holds = (read: KeyRead | undefined, value: unknown, reset?: boolean): boolean =>
  reset ? read?.source === "default" : same(read?.value, value) || (value === "" && read?.source === "literal" && read.value === undefined && /^(""|'')$/.test(read.raw ?? ""));
const blankExpressions = (): ExpressionsState => ({ status: "loading", loaded: {}, draft: draftOf({}), saving: false, warnings: [], conflict: false, issues: [] });
const blankSection = (): SectionState => ({ status: "loading", keys: {}, unknown: [], edits: {}, issues: [], conflict: false });
const detailOf = (r: Extract<ApiResult<unknown>, { ok: false }>): string => (r.status === 0 ? r.detail : `${r.status} ${r.detail}`);

export interface Settings {
  state: Store<SettingsState>;
  loadSchema(): Promise<void>;
  /** Reads a section. A section that holds edits is not read again (the edits belong to the values they were made on) unless `force`. */
  loadSection(path: string, force?: boolean): Promise<void>;
  edit(section: string, key: string, value: unknown, error?: string): void;
  revert(section: string, key: string): void;
  /** Marks a key as reset to its default in the unsaved edit; the save removes its stored value (DASH-SET-042). */
  reset(section: string, key: string): void;
  discard(paths: string[]): void;
  /** Reload after a 409: reads the section again and drops its edits. */
  reload(path: string): Promise<void>;
  run(paths: string[], dryRun: boolean): Promise<void>;
  /** `offerRestart: false` keeps the units the write names out of the restart offer (a write that is part of a save that later fails). */
  setSecrets(section: string, values: Record<string, string | null>, action: string, options?: { offerRestart?: boolean }): Promise<{ ok: true } | { ok: false; detail: string; paths?: string[] }>;
  /** Adds units to the restart banner: a write outside the Settings screen whose answer names units to restart (DASH-SHELL-ACC-015). */
  offerRestart(units: string[]): void;
  restartUnits(): Promise<void>;
  dismissRestart(): void;
  /** Removes the stored keys the schema does not define from each of `paths` (DASH-SET-033), one section after another. */
  removeUnknown(paths: string[]): Promise<{ ok: true } | { ok: false; detail: string }>;
  loadPersonality(force?: boolean): Promise<void>;
  /**
   * A reflect whose block was applied finished at `finishedAt` (DASH-SET-041). The first time a `finishedAt` is seen, a loaded text with
   * no unsaved edits is read again, and one with unsaved edits is kept and marked as changed by the reflection pass; a text that
   * is not loaded yet is left to its load.
   */
  reflectionApplied(finishedAt: number): void;
  setPersonalityText(text: string): void;
  savePersonality(): Promise<void>;
  /** Reads the emotion map; a map that holds edits keeps them, and the map and etag they were made on, unless `force`. */
  loadExpressions(force?: boolean): Promise<void>;
  /** Replaces the card's draft; `field` names the field edited, whose server issues are dropped. */
  editExpressions(fn: (d: ExprDraft) => ExprDraft, field?: string): void;
  /** Puts back the map as loaded; while a conflict stands, reads the map again instead (DASH-SET-040). */
  discardExpressions(): void;
  saveExpressions(): Promise<void>;
  /** Whether the card's draft differs from the map loaded. */
  expressionsEdited(): boolean;
  /** Edits, personality text or an emotion map not yet saved. */
  dirty(): boolean;
  editCount(paths: string[]): number;
  dispose(): void;
}

/** The values a section's edits send: only the changed keys. */
export function changedValues(s: SectionState, model: SectionModel | undefined): Record<string, unknown> {
  const out: Record<string, unknown> = {};
  for (const [k, e] of Object.entries(s.edits)) if (!e.reset) out[k] = toWire(model?.keys.find((x) => x.key === k) ?? ({} as never), e.value);
  return out;
}

/** The paths a section's edits remove, dotted from the settings root: the keys reset to their default (DASH-SET-042). */
export function removedPaths(s: SectionState, model: SectionModel | undefined, section: string): string[] {
  return Object.entries(s.edits).filter(([, e]) => e.reset).map(([k]) => (model ? keyPath(model, k) : `${section}.${k}`));
}

/** Whether every edit in a section passes validation and raised no error of its own. */
export function sectionValid(s: SectionState, model: SectionModel | undefined): boolean {
  return Object.entries(s.edits).every(([k, e]) => {
    if (e.error) return false;
    if (e.reset) return true;
    const km = model?.keys.find((x) => x.key === k);
    return !km || Object.keys(validateKey(km, e.value)).length === 0;
  });
}

// @spec DASH-SET-006, DASH-SET-011, DASH-SET-012, DASH-SET-031, DASH-SET-032, DASH-SET-033
export function createSettings(api: Api, win: Pick<Window, "addEventListener" | "removeEventListener"> = window): Settings {
  const state = createStore<SettingsState>({
    schema: { status: "loading" }, sections: {}, bars: {}, restart: { units: [], warnings: [], running: false, results: {} },
    personality: { status: "loading", loaded: "", text: "", saving: false },
    expressions: blankExpressions(),
  });
  const patchExpressions = (fn: (e: ExpressionsState) => ExpressionsState): void => state.set((st) => ({ ...st, expressions: fn(st.expressions) }));
  /** `GET /avatar/expressions`, checked for its shape. */
  const readExpressions = async (): Promise<{ ok: true; etag: string; doc: ExprDoc } | { ok: false; error: string }> => {
    const r = await api.get<{ etag?: unknown; expressions?: unknown }>("/avatar/expressions");
    const doc = r.ok && r.data && typeof r.data === "object" ? r.data.expressions : undefined;
    if (!r.ok || typeof r.data?.etag !== "string" || typeof doc !== "object" || doc === null || Array.isArray(doc)) {
      return { ok: false, error: r.ok ? "The answer had an unexpected shape." : detailOf(r) };
    }
    return { ok: true, etag: r.data.etag, doc: doc as ExprDoc };
  };
  /** Bumped by every edit, save and discard of the map: a re-read begun before one is stale (DASH-SET-036). */
  let exprGen = 0;
  /** Bumped by every save of the map: a read begun before one, forced or not, never puts back the map from before it. */
  let exprSaves = 0;
  const expressionsEdited = (): boolean => { const e = state.get().expressions; return e.status === "ready" && !sameDoc(docOf(e.draft), e.loaded); };
  const patchSection = (path: string, fn: (s: SectionState) => SectionState): void =>
    state.set((st) => ({ ...st, sections: { ...st.sections, [path]: fn(st.sections[path] ?? blankSection()) } }));
  const setBar = (path: string, bar: BarState): void => state.set((st) => ({ ...st, bars: { ...st.bars, [path]: bar } }));
  const addRestart = (units: string[], warnings: string[]): void => state.set((st) => ({
    ...st, restart: { ...st.restart, units: [...new Set([...st.restart.units, ...units])], warnings: [...new Set([...st.restart.warnings, ...warnings])] },
  }));
  const model = (): SchemaModel | undefined => state.get().schema.model;
  const sectionModel = (path: string): SectionModel | undefined => model()?.sections.find((s) => s.path === path);

  // Leaving the page with unsaved edits asks first (DASH-SHELL-NAV-004). The listener exists only while something is unsaved.
  let guarding = false;
  const guard = (e: Event): void => { e.preventDefault(); (e as BeforeUnloadEvent).returnValue = ""; };
  const dirty = (): boolean => {
    const st = state.get();
    return Object.values(st.sections).some((s) => Object.keys(s.edits).length > 0) || (st.personality.status === "ready" && st.personality.text !== st.personality.loaded) || expressionsEdited();
  };
  const syncGuard = (): void => {
    const d = dirty();
    if (d && !guarding) { win.addEventListener("beforeunload", guard); guarding = true; }
    else if (!d && guarding) { win.removeEventListener("beforeunload", guard); guarding = false; }
  };
  const unsubscribe = state.subscribe(syncGuard);

  /** Reads a section into the state; true when it answered. A failed read leaves earlier values on screen. */
  async function readSection(path: string, keepEdits = false): Promise<boolean> {
    const r = await api.get<{ etag: string; keys: Record<string, KeyRead>; unknown?: unknown }>(`/config/${encodeURIComponent(path)}`);
    if (r.ok && r.data && typeof r.data === "object" && r.data.keys) {
      patchSection(path, (s) => ({ ...s, status: "ready", error: undefined, etag: r.data.etag, keys: r.data.keys, unknown: Array.isArray(r.data.unknown) ? r.data.unknown.filter((u): u is string => typeof u === "string") : [], edits: keepEdits ? s.edits : {}, issues: [], conflict: false, currentEtag: undefined }));
      return true;
    }
    const error = r.ok ? "The answer had an unexpected shape." : detailOf(r);
    patchSection(path, (s) => (s.status === "ready" ? s : { ...s, status: "error", error }));
    return false;
  }

  /**
   * The etag belongs to the file, not to a section: a write changes it for every section. After `from` was replaced by `to`, a
   * loaded section that was consistent with `from` (it was read, or last written, at that file state) is consistent with `to` for
   * every key the write did not touch, so it takes `to`. A section whose etag is something else is stale and keeps it, so its own
   * save still answers 409. `to` must come from a write response: the etag of a re-read can include a write by someone else, which
   * a section holding the older etag has not seen.
   */
  function propagateEtag(from: string | undefined, to: string | undefined): void {
    if (!from || !to) return;
    state.set((st) => ({
      ...st,
      sections: Object.fromEntries(Object.entries(st.sections).map(([p, sec]) => [p, sec.etag === from ? { ...sec, etag: to } : sec])),
      // The emotion map is a document of the same store: it holds the same etag (DASH-SET-040).
      expressions: st.expressions.etag === from ? { ...st.expressions, etag: to } : st.expressions,
    }));
  }

  /**
   * A write of `sent` (the edits the request carried) to `path` succeeded. The saved values come from what was sent. An edit is
   * cleared only while it still holds what was sent; a field changed while the request ran stays an unsaved edit, and one put back
   * to the old value (which `edit` had already dropped) becomes an edit again, because the file now holds the sent value.
   */
  function applySaved(path: string, sent: Record<string, EditedKey>, from: string | undefined, to: string | undefined): void {
    patchSection(path, (cur) => {
      const keys = { ...cur.keys };
      const edits = { ...cur.edits };
      for (const [k, e] of Object.entries(sent)) {
        const old = keys[k];
        if (e.reset) {
          // The store holds no value for the key now: it reads as its default (DASH-SET-042).
          const { raw: _raw, value: _value, ...rest } = old ?? {};
          keys[k] = { ...rest, source: "default", ...(e.value === undefined ? {} : { value: e.value }) };
          if (edits[k]?.reset) delete edits[k];
          continue;
        }
        keys[k] = { ...old, source: "literal", value: e.value };
        const now = edits[k];
        if (now === undefined) { if (old && "value" in old && !same(old.value, e.value)) edits[k] = { value: old.value }; }
        else if (!now.error && !now.reset && same(now.value, e.value)) delete edits[k];
      }
      return { ...cur, keys, edits, issues: [], conflict: false };
    });
    propagateEtag(from, to);
  }

  /** The `finishedAt` of the last applied reflect the personality editor acted on (DASH-SET-041). */
  let reflectionActedOn: number | undefined;
  const self: Settings = {
    state,
    async loadSchema() {
      state.set((st) => ({ ...st, schema: { status: "loading" } }));
      const r = await api.get("/config/schema");
      if (!r.ok) { state.set((st) => ({ ...st, schema: { status: "error", error: detailOf(r) } })); return; }
      try { const m = parseSchema(r.data); state.set((st) => ({ ...st, schema: { status: "ready", model: m } })); }
      catch (e) { state.set((st) => ({ ...st, schema: { status: "error", error: (e as Error).message } })); }
    },
    async loadSection(path, force) {
      const cur = state.get().sections[path];
      if (!force && cur && Object.keys(cur.edits).length > 0) return;
      if (!cur) patchSection(path, (s) => s);
      else if (cur.status === "error") patchSection(path, (s) => ({ ...s, status: "loading", error: undefined }));
      await readSection(path);
    },
    edit(section, key, value, error) {
      patchSection(section, (s) => {
        const loaded = s.keys[key];
        const edits = { ...s.edits };
        if (!error && loaded && "value" in loaded && same(loaded.value, value)) delete edits[key];
        else edits[key] = error ? { value, error } : { value };
        return { ...s, edits, issues: s.issues.filter((i) => matchIssue(section, Object.keys(s.keys), i.path)?.key !== key), conflict: s.conflict };
      });
    },
    // @spec DASH-SET-042
    reset(section, key) {
      const km = sectionModel(section)?.keys.find((x) => x.key === key);
      patchSection(section, (s) => ({
        ...s, edits: { ...s.edits, [key]: { value: km?.schema.default, reset: true } },
        issues: s.issues.filter((i) => matchIssue(section, Object.keys(s.keys), i.path)?.key !== key),
      }));
    },
    revert(section, key) { patchSection(section, (s) => { const edits = { ...s.edits }; delete edits[key]; return { ...s, edits }; }); },
    discard(paths) {
      for (const p of paths) {
        const conflicted = state.get().sections[p]?.conflict === true;
        // After a conflict the section's etag is the one the file has moved past: take the current one now, and read the values again.
        patchSection(p, (s) => ({ ...s, edits: {}, issues: [], ...(conflicted ? { conflict: false, etag: s.currentEtag ?? s.etag, currentEtag: undefined } : {}) }));
        setBar(p, { kind: "idle" });
        if (conflicted) void readSection(p);
      }
    },
    async reload(path) {
      setBar(path, { kind: "idle" });
      if (!(await readSection(path))) setBar(path, { kind: "error", message: `${sectionModel(path)?.title ?? path} could not be read again; your edits are kept.` });
    },
    async run(paths, dryRun) {
      const primary = paths[0]!;
      const todo = paths.filter((p) => Object.keys(state.get().sections[p]?.edits ?? {}).length > 0);
      if (todo.length === 0) return;
      setBar(primary, { kind: "busy", what: dryRun ? "check" : "save" });
      const warnings: string[] = [];
      const restart: string[] = [];
      const titleOf = (p: string): string => sectionModel(p)?.title ?? p;
      const saved: string[] = [];
      /** Ends the run on a failure: units of the sections already written still need their restart, and the bar names what was and was not saved. */
      const stop = (at: string, why: string, alone: string): void => {
        if (!dryRun && restart.length > 0) addRestart(restart, warnings);
        const unsaved = todo.slice(todo.indexOf(at));
        const parts = unsaved.map((p) => (p === at ? `${titleOf(p)} (${why})` : `${titleOf(p)} (not attempted)`));
        setBar(primary, { kind: "error", message: saved.length === 0 ? alone : `Saved: ${saved.map(titleOf).join(", ")}. Not saved: ${parts.join(", ")}. Your edits to ${unsaved.map(titleOf).join(", ")} are kept.` });
      };
      for (const path of todo) {
        const s = state.get().sections[path]!;
        const m = sectionModel(path);
        const sent = s.edits; // what this request carries; edits made while it is in flight are not part of it
        const values = changedValues(s, m);
        const remove = removedPaths(s, m, path);
        // A save is gated like every write, a sensitive key included; Check, a dry run, is never gated (DASH-SET-028).
        const r = await api.put<{ etag?: string; restart?: string[]; warnings?: string[] }>(
          `/config/${encodeURIComponent(path)}${dryRun ? "?dryRun=1" : ""}`, { etag: s.etag, values, ...(remove.length > 0 ? { remove } : {}) },
          dryRun ? {} : { auth: "control", action: `Save ${m?.title ?? path} settings` },
        );
        if (r.ok) {
          warnings.push(...(r.data?.warnings ?? []));
          if (dryRun) continue;
          restart.push(...(r.data?.restart ?? []));
          applySaved(path, sent, s.etag, r.data?.etag);
          saved.push(path);
          continue;
        }
        if (r.status === 409) {
          const current = r.data && typeof r.data === "object" && typeof (r.data as { etag?: unknown }).etag === "string" ? (r.data as { etag: string }).etag : undefined;
          patchSection(path, (cur) => ({ ...cur, conflict: true, currentEtag: current }));
          stop(path, `the settings changed since ${titleOf(path)} was loaded; Reload re-reads it and discards your edits to ${titleOf(path)}`,
            `${titleOf(path)}: the settings changed since this section was loaded. Your edits are kept; reload to read the saved settings (this discards them).`);
          return;
        }
        if (r.status === 400 && r.data && typeof r.data === "object" && Array.isArray((r.data as { issues?: unknown }).issues)) {
          const issues = ((r.data as { issues: Issue[] }).issues).filter((i) => i && typeof i.message === "string").map((i) => ({ path: i.path ?? "", message: i.message }));
          patchSection(path, (cur) => ({ ...cur, issues }));
          const found = `${issues.length} ${issues.length === 1 ? "problem" : "problems"}`;
          stop(path, `${dryRun ? "check" : "save"} found ${found}`, `${dryRun ? "Check" : "Save"} found ${found}; ${titleOf(path)} was not changed.`);
          return;
        }
        if (r.status === 0 && !dryRun) {
          // The answer was lost: read the section again and see whether the save happened (DASH-SET-012).
          const ok = await readSection(path, true);
          const after = state.get().sections[path]!;
          if (ok && Object.entries(sent).every(([k, e]) => holds(after.keys[k], e.value, e.reset))) {
            patchSection(path, (cur) => ({ ...cur, edits: Object.fromEntries(Object.entries(cur.edits).filter(([k, e]) => !holds(after.keys[k], e.value, e.reset))) }));
            saved.push(path); // the section now holds the file's etag and values; no other section's etag is derived from a read
            continue; // nothing to restart is known; the read shows the saved values
          }
          // Not confirmed. The edits were made against the values and etag read before, so that etag stays: if the file has since
          // been changed by someone else, the next save is refused (409) instead of overwriting that change.
          const changed = ok && after.etag !== undefined && after.etag !== s.etag;
          patchSection(path, (cur) => ({ ...cur, etag: s.etag, ...(changed ? { conflict: true, currentEtag: after.etag } : {}) }));
          const held = ok
            ? `The file now holds ${Object.keys(sent).map((k) => `${m?.keys.find((x) => x.key === k)?.label ?? k}: ${after.keys[k] && "value" in after.keys[k]! ? JSON.stringify(after.keys[k]!.value) : "not set"}`).join("; ")}${changed ? ", and it changed since this section was loaded, so Save will be refused until you Reload (which discards your edits)" : ""}.`
            : "The file could not be read again to check.";
          stop(path, `the dashboard did not answer: ${r.detail}; whether it was written is unknown`,
            `The outcome of the save is unknown: the dashboard did not answer (${r.detail}). ${held} Your edits are kept.`);
          return;
        }
        stop(path, r.locked ? r.detail : detailOf(r), r.locked ? r.detail : detailOf(r));
        return;
      }
      if (!dryRun && restart.length > 0) addRestart(restart, warnings);
      setBar(primary, dryRun
        ? { kind: "ok", message: warnings.length ? "Check passed with warnings." : "Check passed: these edits are valid.", warnings }
        : { kind: "ok", message: "Saved.", warnings: restart.length > 0 ? [] : warnings });
    },
    async setSecrets(section, values, action, options) {
      const paths = Object.keys(values).map((k) => `${section}.${k}`);
      const body = Object.fromEntries(Object.entries(values).map(([k, v]) => [`${section}.${k}`, v]));
      const r = paths.length === 1
        ? await api.put<{ set: boolean; restart: string[] }>(`/secrets/${encodeURIComponent(paths[0]!)}`, { value: Object.values(values)[0] }, { auth: "control", action })
        : await api.put<{ set: Record<string, boolean>; restart: string[] }>("/secrets", { values: body }, { auth: "control", action });
      if (!r.ok) {
        const named = r.data && typeof r.data === "object" && Array.isArray((r.data as { paths?: unknown }).paths) ? (r.data as { paths: string[] }).paths : undefined;
        return { ok: false, detail: r.locked ? r.detail : detailOf(r), ...(named ? { paths: named } : {}) };
      }
      const setMap: Record<string, boolean> = typeof r.data.set === "boolean" ? { [paths[0]!]: r.data.set } : (r.data.set as Record<string, boolean>);
      patchSection(section, (cur) => {
        const keys = { ...cur.keys };
        for (const p of paths) { const k = p.slice(section.length + 1); keys[k] = { ...keys[k], secret: true, set: !!setMap[p] }; }
        return { ...cur, keys };
      });
      if (options?.offerRestart !== false) addRestart(r.data.restart ?? [], []);
      return { ok: true };
    },
    async restartUnits() {
      const units = [...state.get().restart.units];
      state.set((st) => ({ ...st, restart: { ...st.restart, running: true } }));
      for (const id of units) {
        const r = await api.lifecycle(id, "restart", undefined, `Restart ${id}`);
        const result = r.ok ? { ok: true, detail: "restarted" } : { ok: false, detail: r.locked ? r.detail : (r.data && typeof r.data === "object" && typeof (r.data as { detail?: unknown }).detail === "string" ? `${r.status} ${(r.data as { detail: string }).detail}` : detailOf(r)) };
        state.set((st) => ({ ...st, restart: { ...st.restart, results: { ...st.restart.results, [id]: result }, units: result.ok ? st.restart.units.filter((u) => u !== id) : st.restart.units } }));
      }
      state.set((st) => ({ ...st, restart: { ...st.restart, running: false, warnings: st.restart.units.length === 0 ? [] : st.restart.warnings } }));
    },
    offerRestart(units) { if (units.length > 0) addRestart(units, []); },
    dismissRestart() { state.set((st) => ({ ...st, restart: { units: [], warnings: [], running: false, results: {} } })); },
    async loadPersonality(force) {
      const cur = state.get().personality;
      if (cur.status === "ready" && !force) return; // a loaded text, saved or not, is not replaced by a re-read
      state.set((st) => ({ ...st, personality: { status: "loading", loaded: "", text: "", saving: false } }));
      const r = await api.get<string>("/personality");
      if (!r.ok) { state.set((st) => ({ ...st, personality: { status: "error", error: detailOf(r), loaded: "", text: "", saving: false } })); return; }
      const text = typeof r.data === "string" ? r.data : "";
      state.set((st) => ({ ...st, personality: { status: "ready", loaded: text, text, saving: false } }));
    },
    // @spec DASH-SET-041
    reflectionApplied(finishedAt) {
      if (reflectionActedOn === finishedAt) return;
      reflectionActedOn = finishedAt;
      const cur = state.get().personality;
      if (cur.status !== "ready") return;
      if (cur.text === cur.loaded) void self.loadPersonality(true);
      else state.set((st) => st.personality.status === "ready" ? { ...st, personality: { ...st.personality, changedByReflection: true } } : st);
    },
    setPersonalityText(text) {
      state.set((st) => st.personality.status === "ready" ? { ...st, personality: { ...st.personality, text, message: undefined, failure: undefined } } : st);
    },
    async savePersonality() {
      const p = state.get().personality;
      if (p.status !== "ready" || p.saving || personalityBytes(p.text) > PERSONALITY_CAP) return;
      const text = p.text;
      state.set((st) => st.personality.status === "ready" ? { ...st, personality: { ...st.personality, saving: true, message: undefined, failure: undefined } } : st);
      const r = await api.put("/personality", text, { auth: "control", action: "Save personality" });
      state.set((st) => {
        if (st.personality.status !== "ready") return st;
        return r.ok
          ? { ...st, personality: { ...st.personality, saving: false, loaded: text, message: "saved · brain reloaded" } }
          : { ...st, personality: { ...st.personality, saving: false, failure: r.locked ? r.detail : detailOf(r) } };
      });
    },
    // @spec DASH-SET-036, DASH-SET-040
    async loadExpressions(force) {
      // A map with edits keeps them and the map and etag they were made on, as a section with edits is not read again; an
      // unedited one is read on every open, so a write by another tab, an import or the personality outbox is seen (DASH-SET-036).
      if (!force && expressionsEdited()) return;
      if (state.get().expressions.status !== "ready") patchExpressions(() => blankExpressions());
      const gen = exprGen;
      const saves = exprSaves;
      const read = await readExpressions();
      // An answer that arrives after the owner began an edit or a save is dropped: it never replaces what the owner typed or
      // undoes a save. A read the owner asked for (force) replaces the map, but leaves a save in flight to finish (DASH-SET-036).
      const cur = state.get().expressions;
      if (!force && cur.status === "ready" && (gen !== exprGen || cur.saving || expressionsEdited())) return;
      // A read the owner asked for still yields to a save: one in flight or begun meanwhile has the newer map (DASH-SET-036).
      if (force && cur.status === "ready" && (cur.saving || saves !== exprSaves)) return;
      if (!read.ok) {
        // A failed re-read of a map on screen leaves it there, with its etag; a first read shows the reason with Retry.
        patchExpressions((e) => (e.status === "ready" && !force ? e : { ...blankExpressions(), status: "error", error: read.error, saving: e.saving }));
        return;
      }
      patchExpressions((e) => ({ ...blankExpressions(), status: "ready", etag: read.etag, loaded: read.doc, draft: draftOf(read.doc), saving: e.saving }));
    },
    editExpressions(fn, field) {
      exprGen++;
      patchExpressions((e) => {
        if (e.status !== "ready") return e;
        const draft = fn(e.draft);
        const blocks = draft.order;
        const issues = field === undefined ? e.issues : e.issues.filter((i) => issueField(e.draft, blocks, i.path) !== field);
        return { ...e, draft, issues, message: undefined };
      });
    },
    discardExpressions() {
      // After a conflict the loaded map is stale: read the newer one, as Reload does, rather than keep the stale map with a new etag.
      exprGen++;
      if (state.get().expressions.conflict) { void self.loadExpressions(true); return; }
      patchExpressions((e) => (e.status === "ready" ? { ...e, draft: draftOf(e.loaded), issues: [], failure: undefined, message: undefined, warnings: [] } : e));
    },
    expressionsEdited,
    // @spec DASH-SET-040, DASH-SET-007, DASH-SET-031
    async saveExpressions() {
      const e = state.get().expressions;
      if (e.status !== "ready" || e.saving || !expressionsEdited() || Object.keys(validateDraft(e.draft)).length > 0) return;
      exprGen++;
      exprSaves++;
      const doc = docOf(e.draft);
      const from = e.etag;
      patchExpressions((x) => ({ ...x, saving: true, message: undefined, failure: undefined, warnings: [] }));
      const put = (etag: string | undefined) => api.put<{ etag?: string; restart?: string[]; warnings?: string[] }>("/avatar/expressions", { etag, expressions: doc }, { auth: "control", action: "Save emotion map" });
      let r = await put(from);
      let sentWith = from;
      if (r.status === 409) {
        // The etag is the whole store's: an unrelated write (a section, a credential, the personality) also moves it. When the
        // stored map is still the one loaded, the edits were made on the current map, so the save is sent once more.
        const read = await readExpressions();
        if (read.ok && sameDoc(read.doc, e.loaded)) {
          sentWith = read.etag;
          r = await put(read.etag);
        }
      }
      if (r.ok) {
        const warnings = Array.isArray(r.data?.warnings) ? r.data.warnings : [];
        const to = typeof r.data?.etag === "string" ? r.data.etag : undefined;
        // The saved map is the one sent; edits made while the request ran stay edits against it.
        patchExpressions((x) => ({ ...x, saving: false, loaded: doc, etag: to ?? x.etag, conflict: false, issues: [], message: "Saved", warnings }));
        propagateEtag(sentWith, to);
        const restart = Array.isArray(r.data?.restart) ? r.data.restart : [];
        if (restart.length > 0) addRestart(restart, warnings);
        return;
      }
      if (r.status === 409) {
        patchExpressions((x) => ({ ...x, saving: false, conflict: true, failure: "The settings or the emotion map changed since it was loaded. Your edits are kept; Reload reads the map again and discards them." }));
        return;
      }
      if (r.status === 400 && r.data && typeof r.data === "object" && Array.isArray((r.data as { issues?: unknown }).issues)) {
        const issues = ((r.data as { issues: Issue[] }).issues).filter((i) => i && typeof i.message === "string").map((i) => ({ path: i.path ?? "", message: i.message }));
        patchExpressions((x) => ({ ...x, saving: false, issues, failure: `Save found ${issues.length} ${issues.length === 1 ? "problem" : "problems"}; the emotion map was not changed.` }));
        return;
      }
      const failure = r.locked ? r.detail : r.status === 0 ? `The dashboard did not answer (${r.detail}); whether the map was saved is unknown. Your edits are kept.` : detailOf(r);
      patchExpressions((x) => ({ ...x, saving: false, failure }));
    },
    // @spec DASH-SET-033
    async removeUnknown(paths) {
      for (const path of paths) {
        const s = state.get().sections[path];
        if (!s || s.unknown.length === 0) continue;
        const r = await api.put<{ etag?: string }>(`/config/${encodeURIComponent(path)}`, { etag: s.etag, values: {}, remove: s.unknown }, { auth: "control", action: "Remove unrecognised keys" });
        if (!r.ok) return { ok: false, detail: r.locked ? r.detail : detailOf(r) };
        propagateEtag(s.etag, r.data?.etag);
        await self.loadSection(path, true);
      }
      return { ok: true };
    },
    dirty,
    editCount(paths) { const st = state.get(); return paths.reduce((n, p) => n + Object.keys(st.sections[p]?.edits ?? {}).length, 0); },
    dispose() { unsubscribe(); if (guarding) { win.removeEventListener("beforeunload", guard); guarding = false; } },
  };
  return self;
}

const stores = new WeakMap<object, Settings>();

/** The one Settings store of this runtime. */
export function settingsFor(rt: { api: Api }): Settings {
  let s = stores.get(rt);
  if (!s) { s = createSettings(rt.api); stores.set(rt, s); }
  return s;
}

/** Releases the store of a runtime (its `beforeunload` listener included); a test calls it. */
export function disposeSettings(rt: object): void { stores.get(rt)?.dispose(); stores.delete(rt); }

export function useSettings(): Settings { return settingsFor(useRuntime()); }

/** Reads a slice of the settings state. */
export function useSettingsState<S>(select: (s: SettingsState) => S): S {
  const { state } = useSettings();
  return useStore(state, select);
}
