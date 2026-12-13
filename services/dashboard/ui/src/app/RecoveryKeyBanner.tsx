import { useEffect, useState } from "react";
import { Banner } from "../components/Banner";
import { Button, ButtonLink } from "../components/Button";
import { useApi } from "../state/hooks";
import { askForRecoveryKey, recoveryKeyConfirmed, recoveryKeySignals } from "../state/recoveryKey";
import { useStore } from "../state/store";
import { formatHash } from "./routes";

/**
 * The banner above every screen while a recovery key was created and not yet confirmed as saved (DASH-HOST-RCV-029, settings-store
 * STORE-KEY-010): the owner's page has "Show the recovery key", which opens the key on the Store screen (DASH-SET-STORE-009), a
 * page that is not the owner's is told that the key is shown in the cohost app's window, and "I have saved it" clears the flag
 * through the gate. The key itself never reaches this banner.
 */
// @spec DASH-HOST-RCV-029
export function RecoveryKeyBanner() {
  const api = useApi();
  const [show, setShow] = useState(false);
  // Whether this page is the owner's (DASH-SHELL-OWN-006): asked once the banner shows.
  const [owner, setOwner] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    let live = true;
    void api.get<{ active: boolean; recoveryKeyUnconfirmed?: boolean }>("/recovery").then((r) => {
      if (!live || !r.ok || r.data.active || !r.data.recoveryKeyUnconfirmed) return;
      setShow(true);
      void api.controlInfo().then((c) => { if (live && c.ok) setOwner(c.data.owner); });
    });
    return () => { live = false; };
  }, [api]);
  // Confirmed on the Store screen: the banner goes as if its own button had been pressed.
  const confirmed = useStore(recoveryKeySignals, (s) => s.confirmed);
  const [seen] = useState(confirmed);
  if (!show || confirmed !== seen) return null;
  const markSaved = async (): Promise<void> => {
    setBusy(true);
    const r = await api.post("/recovery/key-confirmed", undefined, { auth: "control", action: "Confirm the recovery key is saved" });
    setBusy(false);
    if (r.ok) { setShow(false); recoveryKeyConfirmed(); return; }
    setError(r.detail || `Failed (${r.status}).`);
  };
  return (
    <Banner tone="warn" title="A recovery key was created and has not been saved"
      actions={<>
        {owner ? <ButtonLink href={formatHash({ view: "settings", section: "store" })} onClick={() => askForRecoveryKey()}>Show the recovery key</ButtonLink> : null}
        <Button busy={busy} disabled={busy} onClick={() => void markSaved()}>I have saved it</Button>
      </>}>
      <p>The settings store made a new master key. Keep its recovery key in your password manager: it is the only way to read the stored credentials if the key file is lost.{owner ? "" : " The key is shown in the cohost app's window, on the machine cohost runs on."}</p>
      {error ? <p role="alert">{error}</p> : null}
    </Banner>
  );
}
