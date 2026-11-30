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
  /** The unit and the bus event type the Spine lab's raw event form opens with (`#body/spine?unit=<unit>&type=<type>`). */
  unit?: string;
  type?: string;
}

const decode = (s: string): string => { try { return decodeURIComponent(s); } catch { return s; } };

/**
 * Reads a route from a URL hash (DASH-SHELL-NAV-001): `#body` and its part hashes (the Spine's with an optional `?unit=&type=`,
 * DASH-BODY-UI-078), `#services`, `#viewers` with an optional `?q=`,
 * `#settings` with an optional section. An empty or unknown hash, and an unknown part under `#body/`, is the Body overview.
 */
// @spec DASH-SHELL-NAV-001, DASH-BODY-004, DASH-BODY-UI-078
export function parseHash(hash: string): Route {
  const raw = hash.replace(/^#/, "");
  const [path = "", query = ""] = raw.split(/\?(.*)/s);
  const [head = "", ...rest] = path.split("/");
  const view = VIEWS.find((v) => v === head);
  if (!view) return { view: "body" };
  if (view === "body") {
    const p = rest.length ? partByHash(`#${path}`) : undefined;
    if (!p) return { view };
    if (p.id !== "spine") return { view, part: p.id };
    const params = new URLSearchParams(query);
    const unit = params.get("unit"), type = params.get("type");
    return { view, part: p.id, ...(unit ? { unit } : {}), ...(type ? { type } : {}) };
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
  if (route.view === "body") {
    const hash = route.part ? (part(route.part)?.hash ?? "#body") : "#body";
    const pick = route.part === "spine" ? [route.unit ? `unit=${encodeURIComponent(route.unit)}` : "", route.type ? `type=${encodeURIComponent(route.type)}` : ""].filter(Boolean) : [];
    return pick.length ? `${hash}?${pick.join("&")}` : hash;
  }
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
  if (last.view !== next.view || last.section !== next.section || last.part !== next.part || last.q !== next.q || last.unit !== next.unit || last.type !== next.type) last = next;
  return last;
}
