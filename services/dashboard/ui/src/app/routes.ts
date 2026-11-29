import { useCallback, useSyncExternalStore } from "react";
import { part, partByHash, type PartId } from "../screens/body/parts";

export type ViewId = "body" | "services" | "viewers" | "settings";
const VIEWS: readonly ViewId[] = ["body", "services", "viewers", "settings"];

/** The current view; `section` is the settings section path (`#settings/brain.salience`, `#settings/personality`). */
export interface Route {
  view: ViewId;
  section?: string;
  /** The open lab on the Body page (`#body/eyes`, `#body/brain/mood`); absent for the overview. */
  part?: PartId;
  /** The Viewers screen's search text (`#viewers?q=<text>`). */
  q?: string;
}

const decode = (s: string): string => { try { return decodeURIComponent(s); } catch { return s; } };

/**
 * Reads a route from a URL hash (DASH-SHELL-NAV-001): `#body` and its part hashes, `#services`, `#viewers` with an optional `?q=`,
 * `#settings` with an optional section. An empty or unknown hash, and an unknown part under `#body/`, is the Body overview.
 */
// @spec DASH-SHELL-NAV-001, DASH-BODY-004
export function parseHash(hash: string): Route {
  const raw = hash.replace(/^#/, "");
  const [path = "", query = ""] = raw.split(/\?(.*)/s);
  const [head = "", ...rest] = path.split("/");
  const view = VIEWS.find((v) => v === head);
  if (!view) return { view: "body" };
  if (view === "body") {
    const p = rest.length ? partByHash(`#${path}`) : undefined;
    return p ? { view, part: p.id } : { view };
  }
  if (view === "viewers") {
    const q = new URLSearchParams(query).get("q");
    return q ? { view, q } : { view };
  }
  if (view !== "settings" || rest.length === 0) return { view };
  const section = decode(rest.join("/"));
  return section ? { view, section } : { view };
}

export function formatHash(route: Route): string {
  if (route.view === "body") return route.part ? (part(route.part)?.hash ?? "#body") : "#body";
  if (route.view === "viewers") return route.q ? `#viewers?q=${encodeURIComponent(route.q)}` : "#viewers";
  return `#${route.view}${route.view === "settings" && route.section ? `/${encodeURIComponent(route.section)}` : ""}`;
}

const listeners = new Set<() => void>();
const subscribe = (l: () => void) => {
  listeners.add(l);
  window.addEventListener("hashchange", l);
  return () => { listeners.delete(l); window.removeEventListener("hashchange", l); };
};

/** Moves to a route by setting the hash and telling subscribers at once (the browser's `hashchange` arrives later). */
export function navigate(route: Route): void {
  const hash = formatHash(route);
  if (location.hash !== hash) location.hash = hash;
  for (const l of [...listeners]) l();
}

/**
 * The current route, following the URL hash: back and forward arrive as `hashchange`. Returns `[route, navigate]`.
 * Screens link with `<a href={formatHash({view:"settings", section})}>`; the shell handles the click.
 */
export function useRoute(): [Route, (route: Route) => void] {
  const hash = useSyncExternalStore(subscribe, () => location.hash, () => "");
  const route = parseHash(hash);
  return [useStableRoute(route), useCallback(navigate, [])];
}

// A parsed route is a new object each render; keep one per distinct route so effects keyed on it stay quiet.
let last: Route = { view: "body" };
function useStableRoute(next: Route): Route {
  if (last.view !== next.view || last.section !== next.section || last.part !== next.part || last.q !== next.q) last = next;
  return last;
}
