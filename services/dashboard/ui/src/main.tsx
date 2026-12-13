import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
// The build log terminal's own layout stylesheet, bundled as it is; its colours come from the tokens (DASH-SHELL-THEME-001, -008).
import "@xterm/xterm/css/xterm.css";
import "./styles/tokens.css";
import "./styles/base.css";
import "./styles/components.css";
import "./styles/services.css";
import "./styles/labs.css";
import "./styles/body.css";
import "./styles/access.css";
import "./styles/viewers.css";
import "./styles/settings.css";
import "./styles/tools.css";
import "./styles/recovery.css";
import "./styles/narrow.css";
import { App } from "./app/App";
import { RecoveryScreen } from "./app/RecoveryScreen";
import { SetupScreen } from "./app/SetupScreen";
import { firstMode } from "./app/firstMode";
import { isSinkLocation } from "./app/SinkView";
import { AppProviders } from "./app/providers";
import { createXtermTerminal } from "./app/xterm";
import { createRuntime } from "./state/runtime";

// Any `sink` query parameter, whatever its value, makes this page the audio sink view (DASH-SAY-UI-011).
const sink = isSinkLocation(location.search);
const runtime = createRuntime({ sink, createTerminal: createXtermTerminal });
const root = createRoot(document.getElementById("root")!);

// The page asks which mode the dashboard is in before the feed socket opens (DASH-HOST-SETUP-006, DASH-HOST-RCV-013): the
// screen of setup mode or of config recovery mode takes the place of the shell and opens no socket.
void firstMode(runtime.api, sink).then((first) => {
  root.render(
    <StrictMode>
      <AppProviders runtime={runtime} startFeed={!first}>
        {first?.mode === "setup" ? <SetupScreen initial={first.state} /> : first?.mode === "recovery" ? <RecoveryScreen initial={first.state} /> : <App sink={sink} />}
      </AppProviders>
    </StrictMode>,
  );
});
