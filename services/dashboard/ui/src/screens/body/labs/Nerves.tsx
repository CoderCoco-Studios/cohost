// The Nerves lab (design: Labs, Nerves): the connections to the outside, and pretending to be a viewer.
import { useEffect, useState } from "react";
import { ActionStatus } from "../../../components/ActionStatus";
import { Button } from "../../../components/Button";
import { Field } from "../../../components/Field";
import { FilePicker } from "../../../components/FilePicker";
import { Status, serviceStatus } from "../../../components/Status";
import { useAction, useApi, useFeed } from "../../../state/hooks";
import { DEFAULT_LIMITS, formatMiB, parseLimits, tooLarge, type Limits } from "./inject";
import { LabSection, Wiring } from "./common";
import { InjectForm } from "./InjectForm";

const CONNECTIONS = [{ id: "chat", name: "Chat" }, { id: "connector-discord", name: "Discord connector" }];

/** Chat and the Discord connector, each with its status and heartbeat detail (DASH-BODY-LAB-060). */
// @spec DASH-BODY-LAB-060
function Connections() {
  const services = useFeed((f) => f.services);
  return (
    <LabSection title="Connections to the outside">
      <ul className="lab-list">
        {CONNECTIONS.map((c) => {
          const s = services?.find((x) => x.service === c.id);
          const st = s ? serviceStatus(s) : { status: "stopped" as const, word: "Unknown" };
          const detail = typeof s?.heartbeat?.detail === "string" ? s.heartbeat.detail : "";
          return <li key={c.id}>{c.name} <span className="mono small">({c.id})</span> <Status status={st.status} label={st.word} plain />{detail ? <span className="small muted"> · {detail}</span> : null}</li>;
        })}
      </ul>
    </LabSection>
  );
}

/** A clip played as if spoken in the Discord channel: `POST /inject/audio?target=connector-discord` (DASH-BODY-LAB-061). */
// @spec DASH-BODY-LAB-061
function DiscordClip() {
  const api = useApi();
  const action = useAction();
  const [file, setFile] = useState<File | null>(null);
  const [limits, setLimits] = useState<Limits>(DEFAULT_LIMITS);
  useEffect(() => {
    let live = true;
    void api.get("/config/dashboard").then((r) => { if (live && r.ok) setLimits(parseLimits(r.data)); });
    return () => { live = false; };
  }, [api]);
  const error = file && file.size > limits.audio ? tooLarge(file.name, file.size, limits.audio) : undefined;
  const send = () => {
    if (!file || error) return;
    void action.run(() => api.post("/inject/audio?target=connector-discord", file, { auth: "control", action: "Send a clip to Discord", contentType: file.type || "application/octet-stream" }), "Sent to the Discord connector");
  };
  return (
    <form className="stack-y" onSubmit={(e) => { e.preventDefault(); send(); }}>
      <Field label="A clip, as if spoken in the Discord channel" help={`Any audio type. Limit: ${formatMiB(limits.audio)} MiB.`} error={error}>
        {(p) => <FilePicker {...p} accept="audio/*" onChange={setFile} />}
      </Field>
      <div className="row"><Button type="submit" busy={action.state.kind === "pending"}>Send</Button><ActionStatus state={action.state} onDismiss={action.dismiss} /></div>
    </form>
  );
}

// @spec DASH-BODY-LAB-060, DASH-BODY-LAB-061, DASH-BODY-UI-009
export function NervesLab() {
  return (
    <>
      <Connections />
      <LabSection title="Pretend to be a viewer">
        <InjectForm kinds={["text"]} />
        <DiscordClip />
      </LabSection>
      <Wiring id="nerves" />
    </>
  );
}
