// The Ears lab (design: Labs, Ears): where to listen, with a test clip or a recording, and what the ears heard.
import { useEffect, useState } from "react";
import { useApi, useFeed } from "../../../state/hooks";
import { LabSection, Wiring } from "./common";
import { InjectForm } from "./InjectForm";

/** The enabled sources from the `ears` settings: `sources`, which is `[discord]` while unset (CFG-SCH-030). */
function useSources(): string[] | null {
  const api = useApi();
  const [sources, setSources] = useState<string[] | null>(null);
  useEffect(() => {
    let live = true;
    void api.get<{ keys?: Record<string, { value?: unknown }> }>("/config/ears").then((r) => {
      if (!live || !r.ok) return;
      const list = r.data?.keys?.sources?.value;
      setSources(Array.isArray(list) ? list.filter((x): x is string => typeof x === "string") : ["discord"]);
    });
    return () => { live = false; };
  }, [api]);
  return sources;
}

// @spec DASH-LAB-030, DASH-LAB-031
export function EarsLab() {
  const sources = useSources();
  const events = useFeed((f) => f.events);
  const partial = useFeed((f) => f.latest["speech.partial"]);
  const heard = events.filter((e) => e.type === "speech.heard");
  const clip = events.filter((e) => e.type === "inject.result" && e.source === "ears").at(-1);
  const d = (v: unknown) => (typeof v === "string" ? v : "");
  return (
    <>
      <LabSection title="Where to listen">
        <p className="lab-note">{sources === null ? "Reading the ears settings…" : sources.length ? `Listening to: ${sources.join(", ")}.` : "No source is enabled in the ears settings."}</p>
        <InjectForm kinds={["audio"]} />
      </LabSection>
      <LabSection title="What the ears heard">
        <p>{partial ? <>Guessing: <i>{d(partial.data.text)}</i></> : <span className="lab-note">No guess yet.</span>}</p>
        <ul className="lab-list">
          {heard.map((e) => <li key={e.id}>{`${d(e.data.speaker) ? `${d(e.data.speaker)}: ` : ""}${d(e.data.text)}`}{d(e.data.source) ? <span className="tag">{d(e.data.source)}</span> : null}</li>)}
        </ul>
        {clip ? <p>{`Test clip: ${clip.data.ok ? "heard" : "failed"}${d(clip.data.detail) ? ` · ${d(clip.data.detail)}` : ""}`}</p> : null}
      </LabSection>
      <Wiring id="ears" />
    </>
  );
}
