import { useLayoutEffect, useMemo, useRef, useState } from "react";
import { useMute } from "../state/hooks";
import { cohostName } from "../state/name";
import { AccessDialog } from "./AccessDialog";
import { ConnectionBanner } from "./connection";
import { RecoveryKeyBanner } from "./RecoveryKeyBanner";
import { Header } from "./Header";
import { LaunchDialogHost, ShellConfirmBars } from "./LaunchDialog";
import { navigate, useRoute } from "./routes";
import { useBodyModel } from "../screens/body";
import { parentOf } from "../screens/body/parts";
import { SCREENS } from "./screens";
import { ShortcutHelp } from "./ShortcutHelp";
import { SinkView } from "./SinkView";
import { useShortcuts } from "./shortcuts";

/**
 * The shell: skip link, header, connection banner, the current screen in `<main>`, and the dialogs host (shortcut list,
 * Access, the launch progress dialog over every operator screen). Wrap it in `AppProviders`. With `sink` set it renders only
 * the sink view (DASH-SAY-UI-011), which never shows the launch progress dialog (DASH-HOST-UI-060).
 */
// @spec DASH-SHELL-NAV-001, DASH-SHELL-NAV-003, DASH-SHELL-A11Y-001, DASH-SHELL-A11Y-005, DASH-SAY-UI-011, DASH-HOST-UI-060
export function App({ sink = false }: { sink?: boolean }) {
  const name = useMemo(() => cohostName(), []);
  if (sink) return <SinkView name={name} />;
  return <Shell name={name} />;
}

function Shell({ name }: { name: string }) {
  const [route, go] = useRoute();
  const mute = useMute();
  const [help, setHelp] = useState(false);
  const mainRef = useRef<HTMLElement>(null);
  const [sayTick, setSayTick] = useState(0);
  const wantSay = useRef(false);
  const shown = useRef<string | null>(null);
  // The Body page's model is built when the shell starts, so its counts and packets see every event the page receives.
  useBodyModel();

  useShortcuts({
    say: () => { wantSay.current = true; go({ view: "body", part: "mouth" }); setSayTick((t) => t + 1); },
    view: (i) => { const s = SCREENS[i]; if (s) go({ view: s.id }); },
    mute: () => void mute.toggle(),
    help: () => setHelp(true),
    up: () => { if (route.view === "body" && route.part) { const parent = parentOf(route.part); go({ view: "body", ...(parent ? { part: parent } : {}) }); } },
  });

  // After a navigation focus moves to the new screen's heading (not on first load). `/` then focuses the Mouth lab's line field.
  const where = `${route.view}/${route.part ?? ""}`;
  useLayoutEffect(() => {
    const main = mainRef.current!;
    if (shown.current !== null && shown.current !== where) (main.querySelector<HTMLElement>("h1") ?? main).focus();
    shown.current = where;
    if (wantSay.current && route.view === "body" && route.part === "mouth") {
      const say = document.querySelector<HTMLElement>("[data-shortcut=say]");
      if (say) { say.focus(); wantSay.current = false; }
    }
  }, [where, route.view, route.part, sayTick]);

  const Screen = SCREENS.find((s) => s.id === route.view)!.Screen;
  return (
    <LaunchDialogHost mute={mute}>
      <a className="skip-link" href="#main" onClick={(e) => { e.preventDefault(); mainRef.current?.focus(); }}>Skip to main content</a>
      <Header name={name} route={route} onNavigate={navigate} mute={mute} />
      <ConnectionBanner />
      <RecoveryKeyBanner />
      <ShellConfirmBars />
      <main id="main" className="page" ref={mainRef} tabIndex={-1}><Screen route={route} /></main>
      <ShortcutHelp open={help} onClose={() => setHelp(false)} />
      <AccessDialog />
    </LaunchDialogHost>
  );
}
