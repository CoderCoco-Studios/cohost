import { createAccess, type Access } from "./access";
import { createApi, type Api } from "./api";
import { createAudio, type Audio } from "./audio";
import { createBuildLog, type BuildLog, type CreateTerminal } from "./build-log";
import { createFeed, feedUrl, type Feed } from "./feed";
import { createSayTimeline, type SayTimeline } from "./say";
import { createTheme, type Theme } from "./theme";

/** Everything the UI's stores need from the browser, injectable so a test can supply fakes. Every field has a browser default. */
export interface RuntimeDeps {
  fetch?: typeof fetch;
  local?: Storage;
  session?: Storage;
  events?: EventTarget;
  themeRoot?: HTMLElement;
  createSocket?: (url: string) => WebSocket;
  setTimeout?: (fn: () => void, ms: number) => number;
  clearTimeout?: (id: number) => void;
  now?: () => number;
  wsUrl?: string;
  createAudio?: (src: string) => HTMLAudioElement;
  /** The sink page (`?sink`): audio starts on without a click (DASH-SAY-UI-011). */
  sink?: boolean;
  /**
   * Makes the build log terminal (DASH-HOST-UI-072): the page passes its `@xterm/xterm` adapter, a test a fake. Without it, or on
   * the sink page, the page keeps no build log terminal.
   */
  createTerminal?: CreateTerminal;
  matchMedia?: (query: string) => MediaQueryList;
}

/** The app's stores, built once at start and shared through `AppProviders`; screens read them with the hooks in `state/hooks`. */
export interface Runtime {
  access: Access;
  api: Api;
  feed: Feed;
  theme: Theme;
  audio: Audio;
  /** The Mouth lab's say timeline: the lines this page sent, matched to their events by the id it minted (DASH-SAY-010). */
  say: SayTimeline;
  /** The page clock, for "last seen" ages and elapsed times. */
  now: () => number;
  /** The page's timers, the ones the feed runs on (a test's fake clock), for a screen's own schedule. */
  setTimeout: (fn: () => void, ms: number) => number;
  clearTimeout: (id: number) => void;
  /** The browser's local storage for the page's per-browser conveniences (a remembered choice); undefined when the browser refuses it. */
  local?: Storage;
  /** The page's build log terminal, fed by the feed's `stack-log` messages (DASH-HOST-UI-072); none on the sink page. */
  buildLog?: BuildLog;
}

const safe = <T,>(get: () => T): T | undefined => { try { return get(); } catch { return undefined; } };

export function createRuntime(deps: RuntimeDeps = {}): Runtime {
  const local = deps.local ?? safe(() => window.localStorage);
  const session = deps.session ?? safe(() => window.sessionStorage);
  const access = createAccess({ local, session, events: deps.events ?? window });
  const api = createApi({ fetch: deps.fetch, access });
  const now = deps.now ?? Date.now;
  const feed = createFeed({ url: deps.wsUrl ?? feedUrl(), createSocket: deps.createSocket, setTimeout: deps.setTimeout, clearTimeout: deps.clearTimeout, now });
  const theme = createTheme({ storage: local, root: deps.themeRoot });
  const setT = deps.setTimeout ?? ((fn: () => void, ms: number) => window.setTimeout(fn, ms));
  const clearT = deps.clearTimeout ?? ((id: number) => window.clearTimeout(id));
  const say = createSayTimeline({ feed, now, setTimeout: setT, clearTimeout: clearT });
  // The say timeline learns which lines this tab played from the reports the tab posts (DASH-SAY-013).
  // Only a page that mints lines plays a preview, and only its own; the sink view mints none (DASH-SAY-021).
  const audio = createAudio({ feed, sink: (report, opts) => { if (report.event === "playing") say.playedHere(report.id); return api.sink(report, opts); }, createAudio: deps.createAudio, enabled: deps.sink, ...(deps.sink ? {} : { minted: (id: string) => say.has(id), onRefused: (id: string) => say.refusedHere(id) }), setTimeout: deps.setTimeout, clearTimeout: deps.clearTimeout });
  let buildLog: BuildLog | undefined;
  if (deps.createTerminal && !deps.sink) {
    const log = createBuildLog({ createTerminal: deps.createTerminal, root: deps.themeRoot ?? document.documentElement, matchMedia: deps.matchMedia });
    feed.onStackLog((msg) => log.receive(msg));
    buildLog = log;
  }
  return { access, api, feed, theme, audio, say, now, local, buildLog, setTimeout: setT, clearTimeout: clearT };
}
