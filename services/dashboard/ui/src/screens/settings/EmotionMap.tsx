// The Emotion map card of the Avatar settings page (design: Emotion map): the settings store's `expressions` document, a group
// per driver block with a box per canonical emotion and the block's gestures as rows, saved whole through `/avatar/expressions`.
import { useEffect, useId, useState } from "react";
import { Button } from "../../components/Button";
import { ErrorState, LoadingState } from "../../components/StateBlocks";
import { useApi } from "../../state/hooks";
import {
  BROWSER_DEFAULTS, EMOTIONS, VRM_PRESETS, blockOf, gestureField, gestureRow, issueField, setValue, validateDraft, valueField, withBlock, type BlockDraft,
} from "./expressionsModel";
import type { SchemaModel } from "./schemaModel";
import { useSettings, useSettingsState, type Issue } from "./store";

/** What each shipped driver's values are; another block's are its driver's own names. */
const ABOUT: Record<string, string> = {
  "vtube-studio": "Hotkey names as VTube Studio shows them, or .exp3.json expression files.",
  vmc: "VRM blendshape names sent to the VMC receiver.",
  browser: "VRM expression names the renderer page shows. An emotion left out takes the built-in default.",
};

/** The drivers of `avatar.driver`'s enum in `GET /config/schema` that read a block: every value but `null`. */
function driversOf(model: SchemaModel | undefined): string[] {
  const values = model?.sections.find((s) => s.path === "avatar")?.keys.find((k) => k.key === "driver")?.schema.enum ?? [];
  return values.filter((v): v is string => typeof v === "string" && v !== "null");
}

function Block({ name, block, inUse, errors, suggest }: {
  name: string; block: BlockDraft; inUse: boolean; errors: Record<string, string>; suggest: string | undefined;
}) {
  const settings = useSettings();
  const id = useId();
  const browser = name === "browser";
  const keys = [...EMOTIONS, ...Object.keys(block.values).filter((k) => !(EMOTIONS as readonly string[]).includes(k))];
  const valueOf = (k: string): string | undefined => (Object.hasOwn(block.values, k) ? block.values[k] : undefined);
  const edit = (field: string, fn: Parameters<typeof settings.editExpressions>[0]): void => settings.editExpressions(fn, field);
  return (
    <fieldset className="stack-y" aria-label={name}>
      <legend><b className="mono">{name}</b>{inUse ? <> <span className="tag">In use</span></> : null}</legend>
      <p className="help">{ABOUT[name] ?? `Names the ${name} driver reads.`}</p>
      {keys.map((key, i) => {
        const fid = `${id}-k${i}`;
        const field = valueField(name, key);
        const err = errors[field];
        const value = valueOf(key);
        const isEmotion = (EMOTIONS as readonly string[]).includes(key);
        const none = browser && isEmotion && value === "";
        const placeholder = browser && isEmotion
          ? (BROWSER_DEFAULTS[key] ? `Left out: built-in default ${BROWSER_DEFAULTS[key]}` : "Left out: no expression")
          : "Left out: no expression";
        return (
          <div key={key}>
            <label className="label" htmlFor={fid}>{key}</label>
            <div className="row">
              <input id={fid} className="field mono" data-emotion-key={key} value={value ?? ""} placeholder={placeholder} disabled={none}
                list={browser ? suggest : undefined} aria-invalid={err ? true : undefined} aria-describedby={err ? `${fid}-err` : undefined}
                onChange={(e) => edit(field, (d) => setValue(d, name, key, e.target.value === "" ? undefined : e.target.value))} />
              {browser && isEmotion ? (
                <label className="small">
                  <input type="checkbox" aria-label={`No expression: ${key}`} checked={none}
                    onChange={(e) => edit(field, (d) => setValue(d, name, key, e.target.checked ? "" : undefined))} />
                  {" No expression"}
                </label>
              ) : null}
            </div>
            {browser && key === "neutral" ? <p className="help">The renderer never shows an expression for neutral, whatever this row holds.</p> : null}
            {err ? <p className="help field-error" id={`${fid}-err`}>{err}</p> : null}
          </div>
        );
      })}
      <div className="stack-y">
        <p className="small"><b>Gestures</b></p>
        {block.gestures.length === 0 ? <p className="help">No gestures.</p> : null}
        {block.gestures.map((g, i) => {
          const field = gestureField(name, g.id);
          const err = errors[field];
          const errId = `${id}-g${g.id}-err`;
          const update = (patch: Partial<typeof g>) => edit(field, (d) => withBlock(d, name, (b) => ({ ...b, gestures: b.gestures.map((x) => (x.id === g.id ? { ...x, ...patch, touched: true } : x)) })));
          return (
            <div key={g.id}>
              <div className="row">
                <input className="field mono" aria-label={`Gesture ${i + 1} name`} value={g.name} aria-invalid={err ? true : undefined} aria-describedby={err ? errId : undefined}
                  onChange={(e) => update({ name: e.target.value })} />
                <input className="field mono" aria-label={`Gesture ${i + 1} value`} value={g.value} onChange={(e) => update({ value: e.target.value })} />
                <Button size="sm" onClick={() => edit(field, (d) => withBlock(d, name, (b) => ({ ...b, gestures: b.gestures.filter((x) => x.id !== g.id) })))}>{`Remove gesture ${i + 1}`}</Button>
              </div>
              {err ? <p className="help field-error" id={errId}>{err}</p> : null}
            </div>
          );
        })}
        <div><Button size="sm" onClick={() => settings.editExpressions((d) => withBlock(d, name, (b) => ({ ...b, gestures: [...b.gestures, gestureRow("", "", true)] })))}>Add gesture</Button></div>
      </div>
    </fieldset>
  );
}

/**
 * The Emotion map card (DASH-SET-036 to DASH-SET-040). It reads `GET /avatar/expressions` when the page opens and, until that
 * succeeds, shows no field and no Save, so an empty map can never be saved over the stored one.
 */
// @spec DASH-SET-036, DASH-SET-037, DASH-SET-038, DASH-SET-039, DASH-SET-040
export function EmotionMap() {
  const settings = useSettings();
  const api = useApi();
  const id = useId();
  const ex = useSettingsState((s) => s.expressions);
  const model = useSettingsState((s) => s.schema.model);
  const savedDriver = useSettingsState((s) => s.sections.avatar?.keys.driver?.value);
  const [modelNames, setModelNames] = useState<string[]>([]);
  useEffect(() => { void settings.loadExpressions(); }, [settings]);
  useEffect(() => {
    let live = true;
    void api.get<{ models?: unknown }>("/avatar/models").then((r) => {
      if (!live || !r.ok || !r.data || !Array.isArray(r.data.models)) return;
      const active = (r.data.models as { active?: unknown; expressions?: unknown }[]).find((m) => m && m.active === true);
      setModelNames(Array.isArray(active?.expressions) ? active.expressions.filter((x): x is string => typeof x === "string") : []);
    });
    return () => { live = false; };
  }, [api]);

  const ready = ex.status === "ready";
  const drivers = driversOf(model);
  const names = ready ? [...drivers, ...ex.draft.order.filter((n) => !drivers.includes(n))] : [];
  const typed = ready ? validateDraft(ex.draft) : {};
  const errors: Record<string, string> = { ...typed };
  const loose: Issue[] = [];
  for (const issue of ready ? ex.issues : []) {
    const field = issueField(ex.draft, names, issue.path);
    if (field && !errors[field]) errors[field] = issue.message;
    else if (!field) loose.push(issue);
  }
  const edited = ready && settings.expressionsEdited();
  const valid = Object.keys(typed).length === 0;
  const suggestions = [...new Set([...modelNames, ...VRM_PRESETS])];
  const listId = `${id}-browser-names`;
  return (
    <section className="card" aria-label="Emotion map">
      <div className="card-h block">
        <p><b>Emotion map</b></p>
        <p className="small muted">
          The names each avatar driver shows for the co-host's emotions, stored in the settings as the <code className="mono">expressions</code> document.
          A save applies when avatar restarts.
        </p>
      </div>
      <div className="card-b stack-y">
        {ex.status === "loading" ? <LoadingState label="Loading the emotion map…" /> : null}
        {ex.status === "error" ? <ErrorState message={`Could not read the emotion map: ${ex.error}`} onRetry={() => void settings.loadExpressions(true)} /> : null}
        {ready ? (
          <>
            <datalist id={listId}>{suggestions.map((s) => <option key={s} value={s} />)}</datalist>
            {names.map((n) => <Block key={n} name={n} block={blockOf(ex.draft, n)} inUse={savedDriver === n} errors={errors} suggest={listId} />)}
          </>
        ) : null}
      </div>
      {ready ? (
        <div className="savebar" role="group" aria-label="Save emotion map">
          <div className="grow">
            {edited ? <span className="tag">edited</span> : null}
            {edited && !valid ? <p className="small muted save-hint">A field needs a fix before the emotion map can be saved.</p> : null}
            <output className={`save-status small ${ex.message ? "action-ok" : "muted"}`}>{ex.saving ? "Saving…" : ex.message ?? ""}</output>
            {ex.message && ex.warnings.length > 0 ? <ul className="plain small">{ex.warnings.map((w) => <li key={w}>{w}</li>)}</ul> : null}
            {ex.failure || loose.length > 0 ? (
              <div className="action-error" role="alert">
                <div>
                  {ex.failure ? <span>{ex.failure}</span> : null}
                  {loose.length > 0 ? <ul className="plain">{loose.map((i, n) => <li key={n}>{i.path ? `${i.path}: ${i.message}` : i.message}</li>)}</ul> : null}
                </div>
                {ex.conflict ? <Button size="sm" onClick={() => void settings.loadExpressions(true)}>Reload</Button> : null}
              </div>
            ) : null}
          </div>
          <Button variant="ghost" disabled={!edited || ex.saving} onClick={() => settings.discardExpressions()}>Discard</Button>
          <Button variant="primary" disabled={!edited || !valid || ex.saving} busy={ex.saving} onClick={() => void settings.saveExpressions()}>Save</Button>
        </div>
      ) : null}
    </section>
  );
}
