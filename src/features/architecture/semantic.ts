/**
 * Semantic zoom: below about 0.4× the diagram shows its first splitting
 * level of groups as aggregates. Switching levels lays the diagram out again,
 * so the element under the center of the view is found before the switch
 * and located after it, keeping the user's place.
 */
import type { ArchitectureDiagram } from "../../types/generated/ArchitectureDiagram";
import type { DiagramLayout, Point, Rect } from "./layout";
import { chain } from "./model";

export const AGGREGATE_THRESHOLD = 0.4;
const HYSTERESIS = 0.05;

/** Whether the zoom shows the aggregated overview, with hysteresis around the threshold. */
export function zoomedOut(k: number, previous: boolean): boolean {
  return previous ? k < AGGREGATE_THRESHOLD * (1 + HYSTERESIS) : k < AGGREGATE_THRESHOLD * (1 - HYSTERESIS);
}

/** The highest zoom that still shows the overview, for fitting it without leaving it. */
export const OVERVIEW_MAX_ZOOM = AGGREGATE_THRESHOLD * (1 + HYSTERESIS) * 0.98;

/** A drawn element by identity: a box (declaration or aggregate) or a group frame. */
export interface Anchor {
  kind: "node" | "group";
  id: string;
}

function inside(rect: Rect, p: Point): boolean {
  return p.x >= rect.x && p.y >= rect.y && p.x <= rect.x + rect.width && p.y <= rect.y + rect.height;
}

function area(rect: Rect): number {
  return rect.width * rect.height;
}

/** The innermost box or frame at a world point, or else the nearest box. */
export function anchorAt(layout: DiagramLayout, point: Point): Anchor | null {
  const box = layout.nodes.filter((n) => inside(n, point)).sort((a, b) => area(a) - area(b))[0];
  if (box) return { kind: "node", id: box.visual.id };
  const frame = layout.groups.filter((g) => inside(g, point)).sort((a, b) => area(a) - area(b))[0];
  if (frame) return { kind: "group", id: frame.group.id };
  let nearest: Anchor | null = null;
  let best = Infinity;
  for (const node of layout.nodes) {
    const distance = Math.hypot(node.x + node.width / 2 - point.x, node.y + node.height / 2 - point.y);
    if (distance < best) {
      best = distance;
      nearest = { kind: "node", id: node.visual.id };
    }
  }
  return nearest;
}

/**
 * Where an anchor from another layout of the same diagram is drawn now: the
 * same box or frame, the aggregate that now holds it, or the frame of an
 * aggregate that was expanded.
 */
export function locate(layout: DiagramLayout, anchor: Anchor, diagram: ArchitectureDiagram): Rect | null {
  const box = layout.nodes.find((n) => n.visual.id === anchor.id);
  if (box) return box;
  const frame = layout.groups.find((g) => g.group.id === anchor.id);
  if (frame) return frame;
  // The anchor's own group, then its ancestors, as an aggregate or a frame.
  const groups = new Map(diagram.groups.map((g) => [g.id, g]));
  const start = anchor.kind === "group" ? anchor.id : (diagram.nodes.find((n) => n.id === anchor.id)?.group ?? null);
  for (const id of chain(groups, start)) {
    const aggregate = layout.nodes.find((n) => n.visual.id === id);
    if (aggregate) return aggregate;
    const enclosing = layout.groups.find((g) => g.group.id === id);
    if (enclosing) return enclosing;
  }
  return null;
}
