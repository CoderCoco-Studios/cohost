// The drawing layer of the event flow (design: The Body page, Event flow): it animates what `flowRoute` returned, held in the
// packet queue, and routes nothing itself. A packet travels its route's polyline and, on arrival, flashes its target; a pulse
// in place flashes its part at once; under reduced motion each route is a static highlight instead (DASH-FLOW-018).
import { useEffect, useRef } from "react";
import { useRuntime } from "../../app/providers";
import { useStore } from "../../state/store";
import { arrival, flowRoute, lineIdOf, type Flow } from "./flow";
import { lengthOf, pointAt, pointsAttr, routePoints, type Point } from "./geometry";
import type { BodyModel } from "./model";
import type { Packet } from "./packets";

/** A packet's speed at normal speed, in drawing units per ms. */
const SPEED = 0.42;
/** How long a part flashes after a packet arrives, in ms. */
const FLASH_MS = 600;

/** Flashes a part of the figure: marks its element `data-flash` for a moment. */
function flash(svg: SVGElement | null, id: string): void {
  const el = svg?.querySelector<SVGElement>(`[data-part="${id}"]`);
  if (!el) return;
  el.setAttribute("data-flash", "");
  const t = Number(el.dataset.flashTimer ?? 0);
  if (t) window.clearTimeout(t);
  el.dataset.flashTimer = String(window.setTimeout(() => { el.removeAttribute("data-flash"); delete el.dataset.flashTimer; }, FLASH_MS));
}

const routeOf = (f: Flow): Point[] => (f.kind === "route" ? routePoints(f.path) : []);

// @spec DASH-FLOW-009, DASH-FLOW-011, DASH-FLOW-013, DASH-FLOW-014, DASH-FLOW-015, DASH-FLOW-016, DASH-FLOW-018
export function PacketLayer({ model }: { model: BodyModel }) {
  const { feed } = useRuntime();
  useStore(model.state, (s) => s.packets);
  const highlight = useStore(model.state, (s) => s.highlight);
  const hover = useStore(model.state, (s) => s.hover);
  const lines = useStore(model.state, (s) => s.lines);
  const host = useRef<SVGGElement>(null);
  const progress = useRef(new Map<number, number>());
  const packets = model.queue.packets();

  // A pulse in place flashes its part at once, a live event only (DASH-FLOW-007, DASH-FLOW-017).
  useEffect(() => feed.onEvent((ev, replay) => {
    if (replay) return;
    const f = flowRoute(ev);
    if (f?.kind === "pulse") flash(host.current?.ownerSVGElement ?? null, f.part);
  }), [feed]);

  // The animation: each flying packet moves along its route at the current speed; a frozen queue holds every packet in place.
  useEffect(() => {
    let raf = 0, last = performance.now();
    const tick = (t: number) => {
      const dt = Math.min(50, t - last);
      last = t;
      const svg = host.current?.ownerSVGElement ?? null;
      if (!model.queue.frozen()) {
        for (const p of model.queue.packets()) {
          if (p.state !== "flying") continue;
          const pts = routeOf(p.flow);
          const d = (progress.current.get(p.seq) ?? 0) + dt * SPEED * model.queue.speed();
          progress.current.set(p.seq, d);
          const el = host.current?.querySelector<SVGGElement>(`[data-seq="${p.seq}"]`);
          if (el) { const [x, y] = pointAt(pts, d); el.setAttribute("transform", `translate(${x.toFixed(1)} ${y.toFixed(1)})`); }
          if (d >= lengthOf(pts)) {
            const a = arrival(p.flow);
            if (a.flash) flash(svg, a.flash);
            progress.current.delete(p.seq);
            model.queue.finish(p.seq);
            model.state.set((s) => ({ ...s, packets: s.packets + 1 }));
          }
        }
      }
      raf = requestAnimationFrame(tick);
    };
    raf = requestAnimationFrame(tick);
    return () => cancelAnimationFrame(raf);
  }, [model]);

  // The routes highlighted while the operator hovers a row or a packet: every event of the line, or the one event (DASH-FLOW-011).
  const hovered: Flow[] = hover
    ? (hover.line ? (lines[hover.line] ?? []) : hover.event ? [hover.event] : []).map((e) => flowRoute(e)).filter((f): f is Flow => f?.kind === "route")
    : [];
  const statics = [...hovered, ...(highlight ? [highlight] : [])];

  return (
    <g ref={host} className="holo-flow">
      {statics.map((f, i) => (
        <polyline key={i} className={`route-hl cat-${f.category}`} points={pointsAttr(routeOf(f))} data-route-highlight="" />
      ))}
      {highlight ? <circle className={`route-target cat-${highlight.category}`} cx={pointAt(routeOf(highlight), Infinity)[0]} cy={pointAt(routeOf(highlight), Infinity)[1]} r="10" data-marked="" /> : null}
      {packets.map((p: Packet) => {
        const [x, y] = pointAt(routeOf(p.flow), progress.current.get(p.seq) ?? 0);
        const line = lineIdOf(p.event);
        return (
          <g key={p.seq} className={`pkt cat-${p.flow.category}${p.state === "waiting" ? " waiting" : ""}`} data-packet="" data-event-id={p.eventId} data-seq={p.seq}
            transform={`translate(${x.toFixed(1)} ${y.toFixed(1)})`}
            onMouseEnter={() => model.hover(line ? { line } : { event: p.event })}
            onMouseLeave={() => model.hover(undefined)}>
            <circle r="9" className="pkt-glow" /><circle r="5" className="pkt-core" />
          </g>
        );
      })}
    </g>
  );
}
