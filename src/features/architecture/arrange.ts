/**
 * Manual arrangement: positions the user gave components, applied to the
 * automatic layout as preferred positions, never as guarantees.
 *
 * A position is relative to the top-left corner of the group frame the
 * component is drawn in. A component placed past the right or bottom edge
 * of its frame makes the frame grow: space is inserted level by level, so
 * the frame's siblings beyond that edge move as rigid blocks and nothing
 * overlaps. Positions left of or above the frame's content area are clamped
 * to it. A position that would overlap another component moves to the
 * nearest free place. Relationships whose route no longer fits are routed
 * again, and the result is validated like an automatic layout.
 */
import type { SavedPosition } from "../../types/generated/SavedPosition";
import {
  GROUP_PADDING,
  ROOT_PADDING,
  groupOf,
  validateLayout,
  type DiagramLayout,
  type Padding,
  type PlacedEdge,
  type PlacedGroup,
  type PlacedNode,
  type Point,
  type Rect,
} from "./layout";
import type { VisibleGraph, VisualNode } from "./model";
import { intersects } from "./viewport";

/** Saved positions by component identity. */
export type Positions = Readonly<Partial<Record<string, SavedPosition>>>;

/** Space kept between a placed component and its neighbors. */
export const GAP = 16;
/** How far past its frame a component may be placed. */
const MAX_GROWTH = 4000;
/** Obstacles considered when looking for a free place. */
const NEAREST_OBSTACLES = 48;

export interface Arrangement {
  layout: DiagramLayout;
  /** Each component drawn at a saved position, and where it ended up. */
  placed: ReadonlyMap<string, SavedPosition>;
  /** Components moved off a saved position that overlapped others. */
  adjusted: string[];
  /** Components whose saved position no longer applies. */
  rejected: string[];
}

/** Components the user can move: declarations drawn as boxes. */
export function movable(visual: VisualNode): boolean {
  return visual.type === "symbol";
}

type Axis = "x" | "y";
const extent = (axis: Axis) => (axis === "x" ? "width" : "height");

const ROOT: unique symbol = Symbol("root");
/** A frame: a group's ID, or the diagram itself. */
type FrameKey = string | typeof ROOT;

function inside(p: Point, r: Rect, tolerance = 0.5): boolean {
  return (
    p.x >= r.x - tolerance &&
    p.y >= r.y - tolerance &&
    p.x <= r.x + r.width + tolerance &&
    p.y <= r.y + r.height + tolerance
  );
}

function copy(layout: DiagramLayout): DiagramLayout {
  return {
    ...layout,
    nodes: layout.nodes.map((n) => ({ ...n })),
    groups: layout.groups.map((g) => ({ ...g })),
    edges: layout.edges.map((e) => ({
      ...e,
      points: e.points.map((p) => ({ ...p })),
      label: e.label ? { ...e.label } : null,
    })),
    problems: [...layout.problems],
  };
}

/**
 * The nearest place for a `size` box to `desired`, at or past `min`, that
 * keeps `GAP` from every obstacle. Candidates line up with the obstacles'
 * edges; below all of them is always free.
 */
export function freeSpot(
  desired: Point,
  size: { width: number; height: number },
  obstacles: readonly Rect[],
  min: Point,
): Point {
  const fits = (x: number, y: number) => {
    const padded = { x: x - GAP, y: y - GAP, width: size.width + 2 * GAP, height: size.height + 2 * GAP };
    return obstacles.every((o) => !intersects(padded, o));
  };
  if (fits(desired.x, desired.y)) return desired;
  const distance = (o: Rect) =>
    Math.hypot(Math.max(o.x - desired.x, desired.x - (o.x + o.width), 0), Math.max(o.y - desired.y, desired.y - (o.y + o.height), 0));
  const near = [...obstacles].sort((a, b) => distance(a) - distance(b)).slice(0, NEAREST_OBSTACLES);
  const xs = new Set([desired.x]);
  const ys = new Set([desired.y]);
  for (const o of near) {
    xs.add(o.x + o.width + GAP);
    xs.add(o.x - size.width - GAP);
    ys.add(o.y + o.height + GAP);
    ys.add(o.y - size.height - GAP);
  }
  const candidates: (Point & { d: number })[] = [];
  for (const x of xs) {
    if (x < min.x) continue;
    for (const y of ys) {
      if (y < min.y) continue;
      candidates.push({ x, y, d: Math.hypot(x - desired.x, y - desired.y) });
    }
  }
  candidates.sort((a, b) => a.d - b.d || a.y - b.y || a.x - b.x);
  for (const c of candidates) if (fits(c.x, c.y)) return { x: c.x, y: c.y };
  const bottom = Math.max(min.y, ...obstacles.map((o) => o.y + o.height + GAP));
  return { x: Math.max(min.x, desired.x), y: bottom };
}

/**
 * An orthogonal route between two boxes' borders: vertical with one jog when
 * one is above the other, otherwise horizontal.
 */
export function route(source: Rect, target: Rect): Point[] {
  if (source === target || (source.x === target.x && source.y === target.y)) {
    // A loop on the right side.
    const x = source.x + source.width;
    const y = source.y + source.height / 2;
    return [
      { x, y: y - 8 },
      { x: x + 16, y: y - 8 },
      { x: x + 16, y: y + 8 },
      { x, y: y + 8 },
    ];
  }
  const sx = source.x + source.width / 2;
  const tx = target.x + target.width / 2;
  const sy = source.y + source.height / 2;
  const ty = target.y + target.height / 2;
  const below = target.y >= source.y + source.height;
  const above = target.y + target.height <= source.y;
  if (below || above) {
    const from = below ? source.y + source.height : source.y;
    const to = below ? target.y : target.y + target.height;
    const left = Math.max(source.x, target.x);
    const right = Math.min(source.x + source.width, target.x + target.width);
    if (right - left >= 8) {
      const x = (left + right) / 2;
      return [
        { x, y: from },
        { x, y: to },
      ];
    }
    const mid = (from + to) / 2;
    return [
      { x: sx, y: from },
      { x: sx, y: mid },
      { x: tx, y: mid },
      { x: tx, y: to },
    ];
  }
  const rightward = target.x >= source.x + source.width;
  const from = rightward ? source.x + source.width : source.x;
  const to = rightward ? target.x : target.x + target.width;
  const top = Math.max(source.y, target.y);
  const bottom = Math.min(source.y + source.height, target.y + target.height);
  if (bottom - top >= 8) {
    const y = (top + bottom) / 2;
    return [
      { x: from, y },
      { x: to, y },
    ];
  }
  const mid = (from + to) / 2;
  return [
    { x: from, y: sy },
    { x: mid, y: sy },
    { x: mid, y: ty },
    { x: to, y: ty },
  ];
}

/** Places a relationship's label beside the middle of its route. */
function placeLabel(edge: PlacedEdge): void {
  const label = edge.label;
  const index = Math.floor((edge.points.length - 1) / 2);
  const a = edge.points[index];
  const b = edge.points[index + 1];
  if (!label || !a || !b) return;
  const mid = { x: (a.x + b.x) / 2, y: (a.y + b.y) / 2 };
  if (a.x === b.x) {
    label.x = mid.x + 4;
    label.y = mid.y - label.height / 2;
  } else {
    label.x = mid.x - label.width / 2;
    label.y = mid.y - label.height - 2;
  }
}

function orthogonal(points: readonly Point[]): boolean {
  for (let i = 1; i < points.length; i += 1) {
    const a = points[i - 1];
    const b = points[i];
    if (a && b && Math.abs(a.x - b.x) > 0.5 && Math.abs(a.y - b.y) > 0.5) return false;
  }
  return true;
}

function onBorder(point: Point | undefined, rect: Rect | undefined): boolean {
  return !!point && !!rect && inside(point, rect, 2);
}

/** Where a component at `at` sits relative to its frame in `layout`. */
export function savedPosition(layout: DiagramLayout, visual: VisualNode, at: Point): SavedPosition {
  const frames = new Map(layout.groups.map((g) => [g.group.id, g]));
  const id = groupOf(visual);
  const frame = id !== null ? frames.get(id) : undefined;
  const origin = frame ?? { x: 0, y: 0 };
  const padding = frame ? GROUP_PADDING : ROOT_PADDING;
  return {
    frame: frame ? frame.group.id : null,
    dx: Math.round(Math.max(padding.left, at.x - origin.x)),
    dy: Math.round(Math.max(padding.top, at.y - origin.y)),
  };
}

/**
 * Applies saved positions to an automatic layout. Positions of components
 * not drawn as boxes in this view are ignored; the rest are placed in ID
 * order, so the same input always gives the same geometry.
 */
export function applyArrangement(base: DiagramLayout, positions: Positions, graph: VisibleGraph): Arrangement {
  const wanted = base.nodes
    .filter((n) => movable(n.visual) && positions[n.visual.id])
    .map((n) => n.visual.id)
    .sort();
  const unchanged: Arrangement = { layout: base, placed: new Map(), adjusted: [], rejected: [] };
  if (wanted.length === 0) return unchanged;

  const layout = copy(base);
  const frames = new Map<string, PlacedGroup>(layout.groups.map((g) => [g.group.id, g]));
  const keyOf = (id: string | null): FrameKey => (id !== null && frames.has(id) ? id : ROOT);
  const parentOf = (group: PlacedGroup): FrameKey => keyOf(group.group.parent);
  const nodeFrame = new Map<PlacedNode, FrameKey>(layout.nodes.map((n) => [n, keyOf(groupOf(n.visual))]));
  const childNodes = new Map<FrameKey, PlacedNode[]>();
  for (const [node, key] of nodeFrame) childNodes.set(key, [...(childNodes.get(key) ?? []), node]);
  const childGroups = new Map<FrameKey, PlacedGroup[]>();
  for (const group of layout.groups) {
    const key = parentOf(group);
    childGroups.set(key, [...(childGroups.get(key) ?? []), group]);
  }
  const rectOf = (key: FrameKey): Rect =>
    key === ROOT ? { x: 0, y: 0, width: layout.width, height: layout.height } : (frames.get(key) ?? { x: 0, y: 0, width: 0, height: 0 });
  const paddingOf = (key: FrameKey): Padding => (key === ROOT ? ROOT_PADDING : GROUP_PADDING);

  // Every route point and label, each claimed by the innermost level that
  // inserts space around it.
  const points: Point[] = layout.edges.flatMap((e) => (e.label ? [...e.points, e.label] : e.points));

  const shiftGroup = (group: PlacedGroup, axis: Axis, amount: number) => {
    group[axis] += amount;
    for (const node of childNodes.get(group.group.id) ?? []) node[axis] += amount;
    for (const child of childGroups.get(group.group.id) ?? []) shiftGroup(child, axis, amount);
  };

  /**
   * Inserts `amount` of space at `at` along `axis` inside a frame: its
   * children starting past `at` move as blocks, and so do free route points.
   */
  const insert = (
    key: FrameKey,
    axis: Axis,
    at: number,
    amount: number,
    grown: Rect | null,
    floating: PlacedNode,
    claimed: Set<Point>,
  ) => {
    const region = rectOf(key);
    const children: { rect: Rect; shift: boolean; apply: () => void }[] = [];
    for (const node of childNodes.get(key) ?? []) {
      if (node === floating) continue;
      const shift = node[axis] >= at;
      children.push({ rect: { ...node }, shift, apply: () => (node[axis] += amount) });
    }
    for (const group of childGroups.get(key) ?? []) {
      if (group === grown) continue;
      const shift = group[axis] >= at;
      children.push({ rect: { ...group }, shift, apply: () => shiftGroup(group, axis, amount) });
    }
    const moves: Point[] = [];
    for (const point of points) {
      if (claimed.has(point) || !inside(point, region)) continue;
      claimed.add(point);
      const owner = children.find((c) => inside(point, c.rect));
      if (owner ? owner.shift : point[axis] >= at) moves.push(point);
    }
    for (const child of children) if (child.shift) child.apply();
    for (const point of moves) point[axis] += amount;
  };

  /** Grows a frame (and its ancestors) by `amount` along `axis`. */
  const grow = (key: FrameKey, axis: Axis, amount: number, floating: PlacedNode) => {
    const claimed = new Set<Point>();
    const size = extent(axis);
    const padding = paddingOf(key);
    const far = (r: Rect) => r[axis] + r[size];
    insert(key, axis, far(rectOf(key)) - (axis === "x" ? padding.right : padding.bottom), amount, null, floating, claimed);
    let current = key;
    while (current !== ROOT) {
      const frame = frames.get(current);
      if (!frame) break;
      const edge = far(frame);
      frame[size] += amount;
      const parent = parentOf(frame);
      insert(parent, axis, edge, amount, frame, floating, claimed);
      current = parent;
    }
    if (axis === "x") layout.width += amount;
    else layout.height += amount;
  };

  const placed = new Map<string, SavedPosition>();
  const adjusted: string[] = [];
  const rejected: string[] = [];
  const moved = new Set<string>();
  const byId = new Map(layout.nodes.map((n) => [n.visual.id, n]));
  for (const id of wanted) {
    const node = byId.get(id);
    const saved = positions[id];
    if (!node || !saved) continue;
    const key = nodeFrame.get(node) ?? ROOT;
    if ((saved.frame ?? null) !== (key === ROOT ? null : key)) {
      rejected.push(id);
      continue;
    }
    const frame = rectOf(key);
    const padding = paddingOf(key);
    const dx = Math.min(Math.max(padding.left, saved.dx), frame.width + MAX_GROWTH);
    const dy = Math.min(Math.max(padding.top, saved.dy), frame.height + MAX_GROWTH);
    const obstacles: Rect[] = [
      ...(childNodes.get(key) ?? []).filter((n) => n !== node),
      ...(childGroups.get(key) ?? []),
    ];
    const spot = freeSpot(
      { x: frame.x + dx, y: frame.y + dy },
      node,
      obstacles,
      { x: frame.x + padding.left, y: frame.y + padding.top },
    );
    const offset = { dx: spot.x - frame.x, dy: spot.y - frame.y };
    if (Math.hypot(offset.dx - dx, offset.dy - dy) > 0.5) adjusted.push(id);
    // Make room first, with the component lifted out of the frame.
    const needX = frame.x + offset.dx + node.width + padding.right - (frame.x + frame.width);
    if (needX > 0) grow(key, "x", needX, node);
    const needY = rectOf(key).y + offset.dy + node.height + padding.bottom - (rectOf(key).y + rectOf(key).height);
    if (needY > 0) grow(key, "y", needY, node);
    const origin = rectOf(key);
    node.x = origin.x + offset.dx;
    node.y = origin.y + offset.dy;
    moved.add(id);
    placed.set(id, { frame: saved.frame ?? null, dx: offset.dx, dy: offset.dy });
  }
  if (moved.size === 0) return { ...unchanged, rejected };

  for (const edge of layout.edges) {
    const source = byId.get(edge.edge.source);
    const target = byId.get(edge.edge.target);
    if (!source || !target) continue;
    const stale =
      moved.has(edge.edge.source) ||
      moved.has(edge.edge.target) ||
      !onBorder(edge.points[0], source) ||
      !onBorder(edge.points.at(-1), target) ||
      !orthogonal(edge.points);
    if (!stale) continue;
    edge.points = route(source, target);
    placeLabel(edge);
  }

  const problems = validateLayout(layout, graph);
  if (problems.length > base.problems.length) {
    // Never trade a valid automatic layout for a broken manual one.
    return { ...unchanged, rejected: [...rejected, ...moved].sort() };
  }
  layout.problems = problems;
  return { layout, placed, adjusted, rejected };
}
