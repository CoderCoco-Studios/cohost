// The figure (design: The Body page, The figure): the co-host as a Holo Classic hologram bust on its own dark field. Each
// organ and brain lobe is a focusable control that opens its lab; the drawing zooms to the open part, flickers when first
// drawn, glitches on each live line, follows the pointer slightly, and carries the event flow's packets.
import { useEffect, useId, useLayoutEffect, useRef, useState, type KeyboardEvent, type ReactNode } from "react";
import type { StatusInfo } from "../../components/Status";
import { useRuntime } from "../../app/providers";
import { useStore } from "../../state/store";
import type { BodyModel } from "./model";
import { BOOT_MS, VIEW_BOXES, ZOOM_MS, reducedMotion } from "./motion";
import { PacketLayer } from "./PacketLayer";
import { part, type LobeId, type OrganId, type PartId } from "./parts";

const MOTIF: Record<LobeId, string> = {
  thinking: "die", attention: "radar", mood: "waveform", persona: "sigil", "short-term-memory": "ram", "long-term-memory": "platters",
};
/** Each lobe's wedge of the brain, clipped to the brain's outline. */
const WEDGE: Record<LobeId, string> = {
  thinking: "M470 160L470 -140L210 10Z", attention: "M470 160L210 10L210 310Z", mood: "M470 160L210 310L470 460Z",
  persona: "M470 160L470 -140L730 10Z", "short-term-memory": "M470 160L730 10L730 310Z", "long-term-memory": "M470 160L730 310L470 460Z",
};
/** The trace from each lobe's motif to the hub. */
const TRACE: Record<LobeId, string> = {
  thinking: "M452 118L462 128V150L470 160", attention: "M410 160H470", mood: "M452 198L458 186V172L470 160",
  persona: "M488 116L478 126V150L470 160", "short-term-memory": "M524 160H470", "long-term-memory": "M488 204L482 194V172L470 160",
};
/** Each lobe's callout: the leader line, its dot on the lobe, and the label's anchor. */
const LOBE_CALLOUT: Record<LobeId, { lead: string; dot: [number, number]; x: number; y: number; end?: boolean; lines: string[] }> = {
  thinking: { lead: "M234 73L412 96", dot: [412, 96], x: 225, y: 80, end: true, lines: ["Thinking"] },
  attention: { lead: "M234 159L346 160", dot: [346, 160], x: 225, y: 166, end: true, lines: ["Attention"] },
  mood: { lead: "M234 237L404 226", dot: [404, 226], x: 225, y: 244, end: true, lines: ["Mood"] },
  persona: { lead: "M706 73L530 86", dot: [530, 86], x: 715, y: 80, lines: ["Persona"] },
  "short-term-memory": { lead: "M706 143L586 152", dot: [586, 152], x: 715, y: 150, lines: ["Short-term", "memory"] },
  "long-term-memory": { lead: "M706 221L522 221", dot: [522, 221], x: 715, y: 228, lines: ["Long-term", "memory"] },
};

function Motif({ id }: { id: LobeId }) {
  switch (id) {
    case "thinking": return (
      <g>
        <rect className="m" x="412" y="84" width="40" height="40" rx="2" />
        {[88, 100, 112].flatMap((y) => [416, 428, 440].map((x) => <rect key={`${x}-${y}`} className="mf core" x={x} y={y} width="9" height="9" />))}
        <path className="m" d="M406 90h6M406 100h6M406 110h6M406 118h6M418 78v6M428 78v6M438 78v6M446 78v6M452 92h6M452 104h6M452 116h6" />
        <path className="mt" d="M384 104h22M406 90h-8l-8 8M390 112l8 8h14M428 78v-6M438 78l6 -6M458 104h6v14" />
      </g>
    );
    case "attention": return (
      <g>
        <circle className="m" cx="378" cy="160" r="10" /><circle className="m" cx="378" cy="160" r="21" /><circle className="m" cx="378" cy="160" r="32" />
        <path className="mt" d="M336 160H420M378 120V200M352 134l52 52M352 186l52 -52" />
        <g className="sweep"><circle cx="378" cy="160" r="36" fill="none" /><path className="m" d="M378 160V125" /></g>
        <circle className="mf blip" cx="394" cy="147" r="3.2" />
      </g>
    );
    case "mood": return (
      <g>
        <path className="m wave" d="M340 196 q6 -9 12 0 t12 0 t12 0 t12 0 t12 0 t12 0 t12 0 t12 0 t12 0 t12 0 t12 0 t12 0" />
        <path className="m wave" d="M340 209 q9 -13 18 0 t18 0 t18 0 t18 0 t18 0 t18 0 t18 0 t18 0 t18 0" />
        <path className="m wave" d="M340 221 q5 -6 10 0 t10 0 t10 0 t10 0 t10 0 t10 0 t10 0 t10 0 t10 0 t10 0 t10 0 t10 0 t10 0 t10 0 t10 0" />
        <path className="m wave" d="M340 233 q8 -10 16 0 t16 0 t16 0 t16 0 t16 0 t16 0 t16 0 t16 0 t16 0 t16 0" />
      </g>
    );
    case "persona": return (
      <g>
        <rect className="m" x="488" y="80" width="42" height="42" rx="5" /><rect className="mt" x="492" y="84" width="34" height="34" rx="3" />
        <path className="m" d="M500 112V91h10a6.5 6.5 0 0 1 0 13h-10M510 104l8 8" />
        <path className="mf" d="M519 88l3.5 3.5l-3.5 3.5l-3.5 -3.5Z" />
        <path className="m" d="M482 88h6M482 98h6M482 108h6M482 116h6" />
      </g>
    );
    case "short-term-memory": return (
      // A RAM stick: an aligned 4 by 6 bank of cells in a chip outline with an edge connector, centred in the wedge.
      <g>
        <rect className="m" x="524" y="138" width="62" height="42" rx="3" />
        {[0, 1, 2, 3].flatMap((r) => [0, 1, 2, 3, 4, 5].map((c) => (
          <rect key={`${r}-${c}`} className="mf cell" x={528 + c * 9.5} y={142 + r * 9} width="7" height="6" />
        )))}
        <path className="mt" d="M530 180v5M538 180v5M546 180v5M554 180v5M562 180v5M570 180v5M578 180v5" />
      </g>
    );
    case "long-term-memory": return (
      <g>
        {[203, 212, 221, 230].map((y) => <ellipse key={y} className="m platter" cx="500" cy={y} rx="22" ry="5.5" />)}
        <path className="m" d="M478 203v27M522 203v27M478 230a22 5.5 0 0 0 44 0" />
        <path className="mt" d="M478 216h-6v20" />
      </g>
    );
  }
}

/** The props every organ and lobe shares: what makes it a control that opens its lab. */
function useControl(id: PartId, onOpen: (id: PartId) => void, status: StatusInfo | undefined, descId: string, marked: boolean) {
  return {
    "data-part": id, ...(marked ? { "data-marked": "" } : {}), tabIndex: 0, role: "button", "aria-label": part(id)!.name, "aria-describedby": descId,
    onClick: () => onOpen(id),
    onKeyDown: (e: KeyboardEvent) => { if (e.key === "Enter" || e.key === " ") { e.preventDefault(); onOpen(id); } },
    "data-status": status?.status,
  };
}

function Organ({ id, onOpen, status, open, marked, children, callout }: {
  id: OrganId; onOpen: (id: PartId) => void; status?: StatusInfo; open: boolean; marked: boolean; children: ReactNode;
  callout: { lead: string; dot: [number, number]; x: number; y: number; end?: boolean };
}) {
  const desc = useId();
  return (
    <g className={`organ${open ? " sel" : ""}`} {...useControl(id, onOpen, status, desc, marked)}>
      {children}
      <path className="lead" d={callout.lead} />
      <circle className={`sdot st-${status?.status ?? "stopped"}`} cx={callout.dot[0]} cy={callout.dot[1]} r="6" />
      <text className="holo-callout lbl" x={callout.x} y={callout.y} textAnchor={callout.end ? "end" : undefined}>{part(id)!.name}</text>
      <desc id={desc}>{status ? `Status: ${status.word}` : "No status"}</desc>
    </g>
  );
}

function Lobe({ id, onOpen, status, open, marked }: { id: LobeId; onOpen: (id: PartId) => void; status?: StatusInfo; open: boolean; marked: boolean }) {
  const desc = useId();
  return (
    <g className={`region${open ? " on" : ""}`} data-motif={MOTIF[id]} data-lobe={id} {...useControl(id, onOpen, status, desc, marked)}>
      <path className="r-fill" d={WEDGE[id]} />
      <g clipPath={`url(#holo-cw-${id})`}><Motif id={id} /></g>
      <desc id={desc}>{status ? `Status: ${status.word}` : "No status"}</desc>
    </g>
  );
}

/** Animates the drawing's `viewBox` to `target` (DASH-BODY-013); under reduced motion it jumps there (DASH-BODY-017). */
function useZoom(svg: React.RefObject<SVGSVGElement | null>, target: string): void {
  const current = useRef(target);
  useLayoutEffect(() => {
    const el = svg.current;
    if (!el) return;
    const to = target.split(" ").map(Number);
    if (reducedMotion() || current.current === target) { el.setAttribute("viewBox", target); current.current = target; return; }
    const from = current.current.split(" ").map(Number);
    const t0 = performance.now();
    let raf = 0;
    const step = () => {
      const p = Math.min(1, (performance.now() - t0) / ZOOM_MS);
      const e = p < 0.5 ? 4 * p * p * p : 1 - Math.pow(-2 * p + 2, 3) / 2;
      const box = from.map((v, i) => v + (to[i]! - v) * e);
      el.setAttribute("viewBox", box.map((v) => Number(v.toFixed(1))).join(" "));
      current.current = box.join(" ");
      if (p < 1) raf = requestAnimationFrame(step);
    };
    raf = requestAnimationFrame(step);
    // The last frame can be skipped (a hidden tab): land on the box after the zoom's length either way.
    const end = window.setTimeout(() => { cancelAnimationFrame(raf); el.setAttribute("viewBox", target); current.current = target; }, ZOOM_MS + 80);
    return () => { cancelAnimationFrame(raf); window.clearTimeout(end); };
  }, [svg, target]);
}

/**
 * The figure. `open` is the open lab's part (the overview when undefined): the drawing zooms to its box and marks it.
 * `statuses` gives each part's status for its description and its status dot.
 */
// @spec DASH-BODY-011, DASH-BODY-012, DASH-BODY-013, DASH-BODY-014, DASH-BODY-015, DASH-BODY-016, DASH-BODY-017, DASH-BODY-043, DASH-BODY-044, DASH-BODY-FLOW-010, DASH-SHELL-THEME-010, DASH-SHELL-THEME-011
export function Figure({ model, open, onOpen, statuses }: { model: BodyModel; open?: PartId; onOpen: (id: PartId) => void; statuses: Partial<Record<PartId, StatusInfo>> }) {
  const svg = useRef<SVGSVGElement>(null);
  const root = useRef<HTMLDivElement>(null);
  const [booting, setBooting] = useState(() => !reducedMotion());
  const glitch = useStore(model.state, (s) => s.glitch);
  const speaking = useStore(model.state, (s) => s.speaking);
  // Under reduced motion the latest pulse's part, and the target of the route highlighted, are marked without a pulse (DASH-BODY-FLOW-018).
  const pulsed = useStore(model.state, (s) => s.marked);
  const target = useStore(model.state, (s) => s.highlight?.target);
  const isMarked = (id: PartId) => id === pulsed || id === target;
  const openPart = open ? part(open) : undefined;
  const box = VIEW_BOXES[open ?? "overview"];
  const [initialBox] = useState(box);
  useZoom(svg, box);

  // The boot flicker's flashes count toward the flash budget the glitch keeps (DASH-BODY-016).
  const { now } = useRuntime();
  const bootNoted = useRef(false);
  useEffect(() => { if (booting && !bootNoted.current) { bootNoted.current = true; model.booted(now()); } }, [booting, model, now]);
  useEffect(() => {
    if (!booting) return;
    const t = window.setTimeout(() => setBooting(false), BOOT_MS);
    return () => window.clearTimeout(t);
  }, [booting]);

  // Parallax: the layers follow the pointer's position relative to the figure's centre (DASH-BODY-044); none under reduced motion.
  useEffect(() => {
    const el = root.current;
    if (!el || reducedMotion()) return;
    let raf = 0;
    const move = (e: PointerEvent) => {
      if (raf) return;
      raf = requestAnimationFrame(() => {
        raf = 0;
        const r = el.getBoundingClientRect();
        if (!r.width || !r.height) return;
        el.style.setProperty("--px", ((e.clientX - r.left) / r.width * 2 - 1).toFixed(3));
        el.style.setProperty("--py", ((e.clientY - r.top) / r.height * 2 - 1).toFixed(3));
      });
    };
    const leave = () => { el.style.setProperty("--px", "0"); el.style.setProperty("--py", "0"); };
    el.addEventListener("pointermove", move);
    el.addEventListener("pointerleave", leave);
    return () => { el.removeEventListener("pointermove", move); el.removeEventListener("pointerleave", leave); cancelAnimationFrame(raf); };
  }, []);

  const lobeOpen = (id: LobeId) => open === id;
  const inBrain = open === "brain" || openPart?.lobe === true;
  return (
    <div ref={root} className={`holo-figure${open ? " in-lab" : ""}${inBrain ? " in-brain" : ""}`} data-region="figure"
      {...(booting ? { "data-booting": "" } : {})} {...(glitch !== undefined ? { "data-glitch": "" } : {})}>
      <div className="holo-scan" aria-hidden="true" />
      <svg ref={svg} viewBox={initialBox} role="group" aria-label="The co-host's body. Each part opens its lab." preserveAspectRatio="xMidYMid meet">
        <defs>
          <radialGradient id="holo-halo"><stop className="halo-stop" offset=".55" stopOpacity=".5" /><stop className="halo-stop" offset="1" stopOpacity="0" /></radialGradient>
          <linearGradient id="holo-beam" gradientUnits="userSpaceOnUse" x1="0" y1="708" x2="0" y2="300"><stop className="beam-stop" offset="0" stopOpacity=".3" /><stop className="beam-stop" offset="1" stopOpacity="0" /></linearGradient>
          <clipPath id="holo-brainclip"><ellipse cx="470" cy="160" rx="140" ry="92" /></clipPath>
          <clipPath id="holo-floorclip"><rect x="-900" y="598" width="2740" height="120" /></clipPath>
          {(Object.keys(WEDGE) as LobeId[]).map((id) => <clipPath key={id} id={`holo-cw-${id}`}><path d={WEDGE[id]} /></clipPath>)}
        </defs>

        <g className="holo-layer holo-bg" aria-hidden="true">
          <g clipPath="url(#holo-floorclip)">
            {[604, 616, 634, 660, 698].map((y, i) => <path key={y} className="hg" d={`M-900 ${y}H1840`} opacity={0.1 + i * 0.05} />)}
            {Array.from({ length: 44 }, (_, i) => { const x = -102 + i * 26; return <path key={x} className="hg" d={`M${x} 600L${470 + (x - 470) * 4.54} 710`} opacity=".14" />; })}
          </g>
          <path d="M392 708L120 300H820L548 708Z" fill="url(#holo-beam)" />
          <ellipse className="hg" cx="470" cy="705" rx="300" ry="15" opacity=".8" strokeWidth="2" />
          <ellipse className="hg" cx="470" cy="705" rx="345" ry="19" opacity=".35" strokeDasharray="4 8" />
          <path className="hg" d="M14 40V14H40M900 14h26v26M926 670v26h-26M40 696H14v-26" opacity=".5" strokeWidth="2" />
        </g>

        <g className="holo-layer holo-fig">
          <g className="breath" aria-hidden="true">
            <path className="shell" d="M210 710V640Q210 562 320 546L420 526h100L620 546Q730 562 730 640V710Z" />
            <path className="hl-a" d="M210 710V640Q210 562 320 546L420 526h100L620 546Q730 562 730 640V710Z" />
            <path className="hg" d="M252 652Q470 606 688 652M232 688Q470 642 708 688" opacity=".35" />
          </g>
          <rect className="shell" x="420" y="450" width="100" height="90" aria-hidden="true" />

          <Organ id="nerves" onOpen={onOpen} status={statuses.nerves} open={open === "nerves"} marked={isMarked("nerves")} callout={{ lead: "M206 669H298", dot: [196, 669], x: 183, y: 676, end: true }}>
            <path className="o-line" d="M448 592C390 600 330 620 318 652M492 592C550 600 610 620 622 652" />
            <rect className="o-fill" x="298" y="652" width="40" height="34" rx="8" /><rect className="o-fill" x="602" y="652" width="40" height="34" rx="8" />
            <path className="o-line" d="M311 686v11M325 686v11M615 686v11M629 686v11" />
          </Organ>
          <Organ id="spine" onOpen={onOpen} status={statuses.spine} open={open === "spine"} marked={isMarked("spine")} callout={{ lead: "M494 553H692", dot: [702, 553], x: 715, y: 560 }}>
            {Array.from({ length: 10 }, (_, i) => <rect key={i} className="o-fill" x="448" y={474 + i * 20} width="44" height="13" rx="5" />)}
          </Organ>

          <ellipse className="hg ring" cx="470" cy="255" rx="222" ry="252" strokeDasharray="2 14" strokeWidth="2" opacity=".55" aria-hidden="true" />
          <g aria-hidden="true">
            <path className="o-line antenna" d="M470 40V19" /><circle className="ant-light" cx="470" cy="13" r="6" />
            <path className="shell" d="M470 40C590 40 640 120 640 250C640 380 570 470 470 470C370 470 300 380 300 250C300 120 350 40 470 40Z" />
            <path className="hl-b" d="M470 40C590 40 640 120 640 250C640 380 570 470 470 470C370 470 300 380 300 250C300 120 350 40 470 40Z" />
            <ellipse className="halo" cx="470" cy="160" rx="188" ry="136" fill="url(#holo-halo)" />
          </g>

          <Organ id="brain" onOpen={onOpen} status={statuses.brain} open={open === "brain"} marked={isMarked("brain")} callout={{ lead: "M692 29L500 70", dot: [702, 29], x: 715, y: 36 }}>
            <ellipse className="o-fill brain-fill" cx="470" cy="160" rx="140" ry="92" />
          </Organ>
          <g clipPath="url(#holo-brainclip)">
            {(Object.keys(WEDGE) as LobeId[]).map((id) => <Lobe key={id} id={id} onOpen={onOpen} status={statuses[id]} open={lobeOpen(id)} marked={isMarked(id)} />)}
            <g aria-hidden="true">
              {(Object.keys(TRACE) as LobeId[]).map((id) => <path key={id} className={`trace${lobeOpen(id) ? " live" : ""}`} d={TRACE[id]} />)}
              <path className="trace" d="M470 252V160" />
              <circle className="hub" cx="470" cy="160" r="7" />
            </g>
          </g>
          <ellipse className="o-line brain-rim" cx="470" cy="160" rx="140" ry="92" aria-hidden="true" />
          <g className="lobe-callouts" aria-hidden="true">
            {(Object.keys(LOBE_CALLOUT) as LobeId[]).map((id) => {
              const c = LOBE_CALLOUT[id];
              return (
                <g key={id} className={`lc${lobeOpen(id) ? " on" : ""}`} data-callout={id} onClick={() => onOpen(id)}>
                  <path className="llead" d={c.lead} /><circle className="ldot" cx={c.dot[0]} cy={c.dot[1]} r="4" />
                  <text className="holo-callout llbl" x={c.x} y={c.y} textAnchor={c.end ? "end" : undefined}>
                    {c.lines.map((l, i) => <tspan key={l} x={c.x} dy={i ? "1.15em" : undefined}>{l}</tspan>)}
                  </text>
                </g>
              );
            })}
          </g>

          <Organ id="ears" onOpen={onOpen} status={statuses.ears} open={open === "ears"} marked={isMarked("ears")} callout={{ lead: "M196 320H218", dot: [186, 320], x: 173, y: 327, end: true }}>
            <rect className="o-fill" x="262" y="272" width="44" height="96" rx="20" /><rect className="o-fill" x="634" y="272" width="44" height="96" rx="20" />
            <path className="o-line ear-wave" d="M248 296q-16 24 0 48M234 284q-26 36 0 72M692 296q16 24 0 48M706 284q26 36 0 72" />
            <circle className="o-dot" cx="284" cy="320" r="6" /><circle className="o-dot" cx="656" cy="320" r="6" />
          </Organ>
          <Organ id="eyes" onOpen={onOpen} status={statuses.eyes} open={open === "eyes"} marked={isMarked("eyes")} callout={{ lead: "M552 348L692 430", dot: [702, 430], x: 715, y: 437 }}>
            <circle className="o-fill" cx="410" cy="320" r="36" /><circle className="o-fill" cx="530" cy="320" r="36" />
            <g className="eye-in"><circle className="o-line iris" cx="410" cy="320" r="23" /><circle className="o-dot" cx="410" cy="320" r="9" /></g>
            <g className="eye-in"><circle className="o-line iris" cx="530" cy="320" r="23" /><circle className="o-dot" cx="530" cy="320" r="9" /></g>
          </Organ>
          <Organ id="mouth" onOpen={onOpen} status={statuses.mouth} open={open === "mouth"} marked={isMarked("mouth")} callout={{ lead: "M248 415H410", dot: [238, 415], x: 225, y: 422, end: true }}>
            <g className={speaking ? "talk" : undefined} {...(speaking ? { "data-speaking": "" } : {})}>
              <rect className="o-fill" x="410" y="392" width="120" height="46" rx="23" />
              {[[434, 409, 12], [446, 404, 22], [458, 408, 14], [470, 402, 26], [482, 408, 14], [494, 404, 22], [506, 409, 12]].map(([x, y, h]) => <path key={x} className="bar" d={`M${x} ${y}v${h}`} />)}
            </g>
          </Organ>

          <PacketLayer model={model} />
          <rect className="scanbar" x="120" y="0" width="700" height="3" aria-hidden="true" />
        </g>
      </svg>
    </div>
  );
}
