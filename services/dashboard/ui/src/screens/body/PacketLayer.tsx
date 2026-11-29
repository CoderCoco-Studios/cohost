// The drawing layer of the event flow (design: The Body page, Event flow): it animates what `flowRoute` returned, held in the
// packet queue, and routes nothing itself. A packet travels its route and, on arrival, flashes its target; a pulse in place
// flashes its part at once. Under reduced motion nothing travels or flashes: the model's static highlight and mark are drawn
// instead (DASH-BODY-FLOW-018).
import { useEffect, useRef } from "react";
import { useRuntime } from "../../app/providers";
import { useStore } from "../../state/store";
import { arrival, flowRoute, lineIdOf, type Flow } from "./flow";
import { pointAt, pointsAttr, routePoints, type Point } from "./geometry";
import type { BodyModel } from "./model";
import { reducedMotion } from "./motion";

/** How long a part flashes after a packet arrives, in ms. */
const FLASH_MS = 600;

/** Flashes a part of the figure: marks its element `data-flash` for a moment; never under reduced motion. */
function flash(svg: SVGElement | null, id: string): void {
  if (reducedMotion()) return;
  const el = svg?.querySelector<SVGElement>(`[data-part="${id}"]`);
  if (!el) return;
  el.setAttribute("data-flash", "");
  const t = Number(el.dataset.flashTimer ?? 0);
  if (t) window.clearTimeout(t);
  el.dataset.flashTimer = String(window.setTimeout(() => { el.removeAttribute("data-flash"); delete el.dataset.flashTimer; }, FLASH_MS));
}

const routeOf = (f: Flow): Point[] => (f.kind === "route" ? routePoints(f.path) : []);
const at = (p: Point) => `translate(${p[0].toFixed(1)} ${p[1].toFixed(1)})`;

// @spec DASH-BODY-FLOW-009, DASH-BODY-FLOW-011, DASH-BODY-FLOW-013, DASH-BODY-FLOW-014, DASH-BODY-FLOW-015, DASH-BODY-FLOW-016, DASH-BODY-FLOW-018
export function PacketLayer({ model }: { model: BodyModel }) {
  const { feed } = useRuntime();
  const version = useStore(model.state, (s) => s.packets);
  const highlight = useStore(model.state, (s) => s.highlight);
  const hover = useStore(model.state, (s) => s.hover);
  const lines = useStore(model.state, (s) => s.lines);
  const host = useRef<SVGGElement>(null);
  const packets = model.queue.packets();

  // This layer draws the packets: while it is mounted the model queues them, and it starts with none in flight.
  useEffect(() => model.attach(), [model]);

  // A pulse in place flashes its part at once, a live event only (DASH-BODY-FLOW-007, DASH-BODY-FLOW-017).
  useEffect(() => feed.onEvent((ev, replay) => {
    if (replay) return;
    const f = flowRoute(ev);
    if (f?.kind === "pulse") flash(host.current?.ownerSVGElement ?? null, f.part);
  }), [feed]);

  // The animation runs only while a packet is flying, and one loop at most: an event that arrives while it runs does not
  // restart it, so the time between frames is never lost (DASH-BODY-FLOW-013).
  const raf = useRef(0);
  const last = useRef(0);
  useEffect(() => {
    if (raf.current || !model.queue.flying()) return;
    last.current = performance.now();
    const tick = (t: number) => {
      const dt = Math.max(0, Math.min(50, t - last.current));
      last.current = Math.max(last.current, t);
      const arrived = model.queue.advance(dt);
      for (const p of model.queue.packets()) {
        const el = host.current?.querySelector<SVGGElement>(`[data-seq="${p.seq}"]`);
        if (el) el.setAttribute("transform", at(pointAt(p.points, p.progress)));
      }
      const svg = host.current?.ownerSVGElement ?? null;
      for (const p of arrived) { const a = arrival(p.flow); if (a.flash) flash(svg, a.flash); }
      raf.current = model.queue.flying() ? requestAnimationFrame(tick) : 0;
      if (arrived.length) model.state.set((s) => ({ ...s, packets: s.packets + 1 }));
    };
    raf.current = requestAnimationFrame(tick);
  }, [model, version]);
  useEffect(() => () => { cancelAnimationFrame(raf.current); raf.current = 0; }, []);

  // The routes highlighted while the operator hovers or focuses a row or a packet: every event of the line, or the one event (DASH-BODY-FLOW-011).
  const hovered: Flow[] = hover
    ? (hover.line ? (lines[hover.line] ?? []) : hover.event ? [hover.event] : []).map((e) => flowRoute(e)).filter((f): f is Flow => f?.kind === "route")
    : [];
  const statics = [...hovered, ...(highlight ? [highlight] : [])];
  const target = highlight ? pointAt(routeOf(highlight), Infinity) : undefined;

  return (
    <g ref={host} className="holo-flow">
      {statics.map((f, i) => (
        <polyline key={i} className={`route-hl cat-${f.category}`} points={pointsAttr(routeOf(f))} data-route-highlight="" />
      ))}
      {highlight && target ? <circle className={`route-target cat-${highlight.category}`} cx={target[0]} cy={target[1]} r="10" data-marked="" /> : null}
      {packets.map((p) => {
        const line = lineIdOf(p.event);
        const show = () => model.hover(line ? { line } : { event: p.event });
        return (
          <g key={p.seq} className={`pkt cat-${p.flow.category}${p.state === "waiting" ? " waiting" : ""}`} data-packet="" data-event-id={p.eventId} data-seq={p.seq}
            transform={at(pointAt(p.points, p.progress))} onMouseEnter={show} onMouseLeave={() => model.hover(undefined)}>
            <circle r="9" className="pkt-glow" /><circle r="5" className="pkt-core" />
          </g>
        );
      })}
    </g>
  );
}
