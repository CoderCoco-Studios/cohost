import { Terminal } from "@xterm/xterm";
import type { CreateTerminal } from "../state/build-log";

/**
 * The page's build log terminal adapter over `@xterm/xterm` (DASH-HOST-UI-072): no fit addon, since the terminal keeps the
 * 120 by 20 geometry of the server's headless terminal. Tests give the runtime a fake instead, since happy-dom has no canvas.
 */
export const createXtermTerminal: CreateTerminal = (options) => {
  const t = new Terminal({ ...options });
  return {
    open: (element) => t.open(element),
    write: (data) => t.write(data),
    reset: () => t.reset(),
    setTheme: (theme) => { t.options.theme = theme; },
    dispose: () => t.dispose(),
  };
};
