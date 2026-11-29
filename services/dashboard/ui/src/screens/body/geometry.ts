// Where things are on the figure's drawing (a 940 by 710 viewBox): the point each flow node sits at, and the polyline a
// route's packet follows through them (design: The Body page, Event flow; the drawing is the Holo Classic bust).
import type { FlowNode } from "./flow";
import { part } from "./parts";

export type Point = readonly [x: number, y: number];

/** The point of each part and of the Dashboard entry point outside the figure. */
export const NODE_POINTS: Readonly<Record<FlowNode, Point>> = {
  dashboard: [30, 690],
  nerves: [318, 668],
  spine: [470, 560],
  eyes: [410, 320],
  ears: [284, 320],
  mouth: [470, 415],
  brain: [470, 160],
  thinking: [430, 104],
  attention: [378, 160],
  mood: [384, 222],
  persona: [510, 100],
  "short-term-memory": [562, 140],
  "long-term-memory": [500, 216],
};
const HUB: Point = [470, 160];
const NECK: Point = [470, 252];
const isLobe = (n: FlowNode): boolean => n !== "dashboard" && part(n)?.lobe === true;

/**
 * The points a packet passes along a route's path: between a lobe and anything else it goes up the neck and through the
 * brain's hub, between two lobes through the hub. A path of one part circles that part.
 */
export function routePoints(path: readonly FlowNode[]): Point[] {
  if (path.length === 1) {
    const [x, y] = NODE_POINTS[path[0]!];
    return [[x - 18, y], [x, y - 18], [x + 18, y], [x, y + 18], [x - 18, y]];
  }
  const out: Point[] = [NODE_POINTS[path[0]!]];
  for (let i = 1; i < path.length; i++) {
    const a = path[i - 1]!, b = path[i]!;
    if (isLobe(a) && isLobe(b)) out.push(HUB);
    else if (isLobe(a) !== isLobe(b)) out.push(...(isLobe(a) ? [HUB, NECK] : [NECK, HUB]));
    out.push(NODE_POINTS[b]);
  }
  return out;
}

/** A polyline's total length. */
export function lengthOf(points: readonly Point[]): number {
  let l = 0;
  for (let i = 1; i < points.length; i++) l += Math.hypot(points[i]![0] - points[i - 1]![0], points[i]![1] - points[i - 1]![1]);
  return l;
}

/** The point at distance `d` along a polyline; the origin for an empty one. */
export function pointAt(points: readonly Point[], d: number): Point {
  if (points.length === 0) return [0, 0];
  let left = Math.max(0, d);
  for (let i = 1; i < points.length; i++) {
    const [ax, ay] = points[i - 1]!, [bx, by] = points[i]!;
    const seg = Math.hypot(bx - ax, by - ay);
    if (left <= seg) { const t = seg === 0 ? 0 : left / seg; return [ax + (bx - ax) * t, ay + (by - ay) * t]; }
    left -= seg;
  }
  return points[points.length - 1]!;
}

export const pointsAttr = (points: readonly Point[]): string => points.map(([x, y]) => `${x},${y}`).join(" ");
