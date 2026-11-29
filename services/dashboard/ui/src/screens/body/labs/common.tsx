// The pieces every lab is built of (design: The Body page, Labs): a section named by its heading, a setting shown as the
// Settings screen's own row with a link to its section, and the Wiring list.
import { useEffect, useId, type ReactNode } from "react";
import { formatHash } from "../../../app/routes";
import { ErrorState, LoadingState } from "../../../components/StateBlocks";
import { RestartBanner } from "../../settings/RestartBanner";
import { SectionPage } from "../../settings/SectionPage";
import { pageOf } from "../../settings/schemaModel";
import { useSettings, useSettingsState } from "../../settings/store";
import type { PartId } from "../parts";
import { EXISTS, NEEDS, WIRING, type WiringStatus } from "../wiring";

/** One section of a lab: a region named by its `<h2>`. */
export function LabSection({ title, children, className }: { title: string; children: ReactNode; className?: string }) {
  const id = useId();
  return (
    <section className={`card lab-section${className ? ` ${className}` : ""}`} aria-labelledby={id}>
      <div className="card-b stack-y">
        <h2 id={id}>{title}</h2>
        {children}
      </div>
    </section>
  );
}

/** The link to a settings section on the Settings screen (DASH-BODY-LAB-002). */
export function SettingsLink({ path, children }: { path: string; children?: ReactNode }) {
  return <a className="lab-settings-link" href={formatHash({ view: "settings", section: path })}>{children ?? `All ${path} settings`}</a>;
}

/**
 * Settings a lab shows: the Settings screen's own rows for the keys `only` accepts in section `path`, with the same
 * validation, save bar, etag and restart banner, then a link to that section on the Settings screen (DASH-BODY-LAB-002).
 */
// @spec DASH-BODY-LAB-002
export function LabSettings({ path, only }: { path: string; only?: (key: string) => boolean }) {
  const settings = useSettings();
  const schema = useSettingsState((s) => s.schema);
  useEffect(() => { if (settings.state.get().schema.status !== "ready") void settings.loadSchema(); }, [settings]);
  const page = schema.model ? pageOf(schema.model, path) : undefined;
  const primary = page ? (page.members.find((m) => m.path === path) ?? page.primary) : undefined;
  return (
    <div className="stack-y">
      <RestartBanner />
      {schema.status === "loading" ? <LoadingState label="Loading settings…" />
        : schema.status === "error" || !schema.model ? <ErrorState message={`Could not load the settings: ${schema.error ?? "no schema"}`} onRetry={() => void settings.loadSchema()} />
        : primary ? <SectionPage primary={primary} members={[primary]} only={only} embedded /> : <p className="lab-note">{`No settings section named ${path}.`}</p>}
      <SettingsLink path={path} />
    </div>
  );
}

/** The marks of a Wiring line: a word and a shape, never colour alone (DASH-BODY-LAB-004). */
const MARK: Record<WiringStatus, React.ReactNode> = {
  [EXISTS]: <svg viewBox="0 0 12 12" width="12" height="12" aria-hidden="true"><path d="M2 6.5 5 9.5 10 3" fill="none" stroke="currentColor" strokeWidth="2" /></svg>,
  [NEEDS]: <svg viewBox="0 0 12 12" width="12" height="12" aria-hidden="true"><circle cx="6" cy="6" r="4.4" fill="none" stroke="currentColor" strokeWidth="1.8" strokeDasharray="2 2" /></svg>,
};

/** A lab's Wiring list, from `wiring.ts` (DASH-BODY-LAB-004, DASH-BODY-LAB-005). */
// @spec DASH-BODY-LAB-004
export function Wiring({ id }: { id: PartId }) {
  return (
    <LabSection title="Wiring">
      <ul className="wiring">
        {WIRING[id].map((e) => (
          <li key={e.call}>
            <span className={`mark ${e.status === EXISTS ? "exists" : "needs"}`}>{MARK[e.status]}{e.status}</span>
            <span className="mono small">{e.call}</span>
          </li>
        ))}
      </ul>
    </LabSection>
  );
}

/** A "Needs backend" note beside a control that waits for one (DASH-BODY-LAB-003). */
export function NeedsBackend({ children }: { children?: ReactNode }) {
  return <p className="lab-note">{MARK[NEEDS]} {NEEDS}{children ? <>: {children}</> : null}</p>;
}
