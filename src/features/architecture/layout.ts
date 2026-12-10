/**
 * Automatic compound layout of the visible graph with ELK (layered,
 * orthogonal routing) in a worker, and validation of the result. The input
 * order is sorted so the same graph always gets the same geometry.
 */
import type { ElkExtendedEdge, ElkNode, LayoutOptions } from "elkjs/lib/elk-api";

import { boxGeometry, diagramFonts, type BoxGeometry, type TextMeasure } from "./measure";
import type { VisibleGraph, VisualEdge, VisualGroup, VisualNode } from "./model";
import { t } from "../../i18n/en-US";

export interface Rect {
  x: number;
  y: number;
  width: number;
  height: number;
}

export interface Point {
  x: number;
  y: number;
}

export interface PlacedNode extends Rect {
  visual: VisualNode;
  box: BoxGeometry;
}

export interface PlacedGroup extends Rect {
  group: VisualGroup;
  depth: number;
}

export interface PlacedEdge {
  edge: VisualEdge;
  points: Point[];
  label: (Rect & { text: string }) | null;
}

export interface DiagramLayout {
  nodes: PlacedNode[];
  groups: PlacedGroup[];
  edges: PlacedEdge[];
  width: number;
  height: number;
  /** Geometry checks that failed; empty for a valid layout. */
  problems: string[];
}

const GROUP_LABEL = 30;

export interface Padding {
  top: number;
  left: number;
  bottom: number;
  right: number;
}

/** Space between a group frame and what is drawn in it (below its label). */
export const GROUP_PADDING: Padding = { top: GROUP_LABEL + 8, left: 14, bottom: 14, right: 14 };
/** Space around the whole diagram. */
export const ROOT_PADDING: Padding = { top: 24, left: 24, bottom: 24, right: 24 };

const paddingOption = (p: Padding) => `[top=${p.top},left=${p.left},bottom=${p.bottom},right=${p.right}]`;
const ROOT_ID = "\u0000root";

/**
 * Most boxes laid out in model order. Following the order of the source
 * keeps a diagram readable and stable between updates, but ELK's model-order
 * crossing minimization grows steeply with size (about 20 s for 1,000 boxes
 * against 3 s without it; see docs/PERFORMANCE.md), so larger diagrams leave
 * the order to ELK, still deterministic.
 */
export const MODEL_ORDER_LIMIT = 400;

const ROOT_OPTIONS: LayoutOptions = {
  "elk.algorithm": "layered",
  "elk.direction": "DOWN",
  "elk.hierarchyHandling": "INCLUDE_CHILDREN",
  "elk.edgeRouting": "ORTHOGONAL",
  "elk.layered.spacing.nodeNodeBetweenLayers": "48",
  "elk.layered.spacing.edgeNodeBetweenLayers": "20",
  "elk.spacing.nodeNode": "32",
  "elk.spacing.edgeNode": "16",
  "elk.spacing.edgeEdge": "10",
  "elk.spacing.componentComponent": "48",
  "elk.randomSeed": "1",
  "elk.padding": paddingOption(ROOT_PADDING),
  "elk.json.shapeCoords": "ROOT",
  "elk.json.edgeCoords": "ROOT",
};

function groupOptions(minWidth: number): LayoutOptions {
  return {
    "elk.padding": paddingOption(GROUP_PADDING),
    "elk.nodeSize.constraints": "[MINIMUM_SIZE]",
    "elk.nodeSize.minimum": `(${Math.ceil(minWidth)}, 60)`,
  };
}

/** The group a visual node is drawn in. */
export function groupOf(visual: VisualNode): string | null {
  switch (visual.type) {
    case "symbol":
      return visual.group;
    case "external":
      return visual.group;
    case "aggregate":
      return visual.parentGroup;
  }
}

export interface LayoutInput {
  graph: ElkNode;
  boxes: Map<string, BoxGeometry>;
}

/** Converts the visible graph into an ELK graph with measured boxes. */
export function toElk(graph: VisibleGraph, measure: TextMeasure): LayoutInput {
  const groups = new Map(graph.groups.map((g) => [g.id, g]));
  const children = new Map<string, ElkNode[]>();
  const add = (parent: string | null, child: ElkNode) => {
    const key = parent !== null && groups.has(parent) ? parent : ROOT_ID;
    children.set(key, [...(children.get(key) ?? []), child]);
  };
  const boxes = new Map<string, BoxGeometry>();
  for (const visual of [...graph.nodes].sort((a, b) => a.id.localeCompare(b.id))) {
    const box = boxGeometry(visual, measure);
    boxes.set(visual.id, box);
    add(groupOf(visual), { id: visual.id, width: box.width, height: box.height });
  }
  const build = (group: VisualGroup): ElkNode => ({
    id: group.id,
    layoutOptions: groupOptions(measure(group.label, "label") + 120),
    children: children.get(group.id) ?? [],
  });
  // Children before parents, so nested groups are complete when added.
  const depth = (g: VisualGroup): number => {
    let d = 0;
    let current = g.parent;
    const seen = new Set<string>();
    while (current && groups.has(current) && !seen.has(current)) {
      seen.add(current);
      d += 1;
      current = groups.get(current)?.parent ?? null;
    }
    return d;
  };
  const ordered = [...graph.groups].sort((a, b) => depth(b) - depth(a) || a.id.localeCompare(b.id));
  for (const group of ordered) {
    const node = build(group);
    if (node.children?.length === 0) {
      node.width = 160;
      node.height = 60;
    }
    add(group.parent, node);
  }
  const edges: ElkExtendedEdge[] = graph.edges.map((edge) => {
    const elkEdge: ElkExtendedEdge = { id: edge.id, sources: [edge.source], targets: [edge.target] };
    if (edge.label) {
      elkEdge.labels = [{ text: edge.label, width: measure(edge.label, "label") + 8, height: 16 }];
    }
    return elkEdge;
  });
  return {
    graph: {
      id: ROOT_ID,
      layoutOptions: {
        ...ROOT_OPTIONS,
        "elk.layered.considerModelOrder.strategy": graph.nodes.length <= MODEL_ORDER_LIMIT ? "NODES_AND_EDGES" : "NONE",
      },
      children: (children.get(ROOT_ID) ?? []).sort((a, b) => a.id.localeCompare(b.id)),
      edges,
    },
    boxes,
  };
}

/** Reads ELK's result (absolute coordinates) back onto the visible graph. */
export function fromElk(result: ElkNode, graph: VisibleGraph, boxes: Map<string, BoxGeometry>): DiagramLayout {
  const visuals = new Map(graph.nodes.map((n) => [n.id, n]));
  const groups = new Map(graph.groups.map((g) => [g.id, g]));
  const edgesById = new Map(graph.edges.map((e) => [e.id, e]));
  const nodes: PlacedNode[] = [];
  const placedGroups: PlacedGroup[] = [];
  const edges: PlacedEdge[] = [];
  const visit = (node: ElkNode, depth: number) => {
    for (const child of node.children ?? []) {
      const rect = { x: child.x ?? 0, y: child.y ?? 0, width: child.width ?? 0, height: child.height ?? 0 };
      const group = groups.get(child.id);
      const visual = visuals.get(child.id);
      if (group) {
        placedGroups.push({ ...rect, group, depth });
        visit(child, depth + 1);
      } else if (visual) {
        const box = boxes.get(child.id);
        if (box) nodes.push({ ...rect, visual, box });
      }
    }
    for (const edge of node.edges ?? []) {
      const visualEdge = edgesById.get(edge.id);
      const section = edge.sections?.[0];
      if (!visualEdge || !section) continue;
      const points = [section.startPoint, ...(section.bendPoints ?? []), section.endPoint];
      const label = edge.labels?.[0];
      edges.push({
        edge: visualEdge,
        points,
        label:
          label && label.text
            ? { x: label.x ?? 0, y: label.y ?? 0, width: label.width ?? 0, height: label.height ?? 0, text: label.text }
            : null,
      });
    }
  };
  visit(result, 0);
  placedGroups.sort((a, b) => a.depth - b.depth || a.group.id.localeCompare(b.group.id));
  const layout: DiagramLayout = {
    nodes,
    groups: placedGroups,
    edges,
    width: result.width ?? 0,
    height: result.height ?? 0,
    problems: [],
  };
  layout.problems = validateLayout(layout, graph);
  return layout;
}

function intersects(a: Rect, b: Rect): boolean {
  return a.x < b.x + b.width && b.x < a.x + a.width && a.y < b.y + b.height && b.y < a.y + a.height;
}

function contains(outer: Rect, inner: Rect, tolerance = 0.5): boolean {
  return (
    inner.x >= outer.x - tolerance &&
    inner.y >= outer.y - tolerance &&
    inner.x + inner.width <= outer.x + outer.width + tolerance &&
    inner.y + inner.height <= outer.y + outer.height + tolerance
  );
}

/**
 * Checks the layout's invariants: every component and group placed, no
 * overlapping boxes or sibling frames, children inside their frames, and
 * every relationship routed between its endpoints' borders.
 */
export function validateLayout(layout: DiagramLayout, graph: VisibleGraph): string[] {
  const problems: string[] = [];
  if (layout.nodes.length !== graph.nodes.length) {
    problems.push(t.architecture.layoutProblem.componentsNotPlaced(graph.nodes.length - layout.nodes.length));
  }
  if (layout.groups.length !== graph.groups.length) {
    problems.push(t.architecture.layoutProblem.groupsNotPlaced(graph.groups.length - layout.groups.length));
  }
  // Overlaps between boxes, found with a sweep along x.
  const sorted = [...layout.nodes].sort((a, b) => a.x - b.x);
  for (let i = 0; i < sorted.length; i += 1) {
    const a = sorted[i];
    if (!a) continue;
    for (let j = i + 1; j < sorted.length; j += 1) {
      const b = sorted[j];
      if (!b || b.x >= a.x + a.width) break;
      if (intersects(a, b)) problems.push(t.architecture.layoutProblem.componentsOverlap(a.visual.id, b.visual.id));
    }
  }
  const frames = new Map(layout.groups.map((g) => [g.group.id, g]));
  for (const node of layout.nodes) {
    const parent = groupOf(node.visual);
    const frame = parent ? frames.get(parent) : undefined;
    if (frame && !contains(frame, node)) problems.push(t.architecture.layoutProblem.componentOutside(node.visual.id));
  }
  const siblings = new Map<string, PlacedGroup[]>();
  for (const group of layout.groups) {
    const parent = group.group.parent;
    const frame = parent ? frames.get(parent) : undefined;
    if (frame && !contains(frame, group)) problems.push(t.architecture.layoutProblem.groupOutside(group.group.id));
    const key = parent && frames.has(parent) ? parent : "";
    siblings.set(key, [...(siblings.get(key) ?? []), group]);
  }
  for (const list of siblings.values()) {
    for (let i = 0; i < list.length; i += 1) {
      for (let j = i + 1; j < list.length; j += 1) {
        const a = list[i];
        const b = list[j];
        if (a && b && intersects(a, b)) problems.push(t.architecture.layoutProblem.groupsOverlap(a.group.id, b.group.id));
      }
    }
  }
  const placed = new Map(layout.nodes.map((n) => [n.visual.id, n]));
  const onBorder = (point: Point | undefined, rect: Rect | undefined) =>
    !!point &&
    !!rect &&
    contains({ x: rect.x - 2, y: rect.y - 2, width: rect.width + 4, height: rect.height + 4 }, { ...point, width: 0, height: 0 });
  for (const edge of layout.edges) {
    if (edge.points.length < 2) {
      problems.push(t.architecture.layoutProblem.noRoute(edge.edge.id));
      continue;
    }
    if (!onBorder(edge.points[0], placed.get(edge.edge.source)) || !onBorder(edge.points.at(-1), placed.get(edge.edge.target))) {
      problems.push(t.architecture.layoutProblem.offEnds(edge.edge.id));
    }
  }
  if (layout.edges.length !== graph.edges.length) {
    problems.push(t.architecture.layoutProblem.relationshipsNotRouted(graph.edges.length - layout.edges.length));
  }
  return problems;
}

type ElkRunner = (graph: ElkNode) => Promise<ElkNode>;

/** Thrown for a layout replaced by a newer request. */
export class LayoutSuperseded extends Error {
  constructor() {
    super("A newer layout replaced this one.");
  }
}

function inThread(): ElkRunner {
  return async (graph) => {
    const { default: ELK } = await import("elkjs/lib/elk.bundled.js");
    return new ELK().layout(graph);
  };
}

/**
 * Lays out graphs in a worker of its own. A new request supersedes (and
 * stops) the one still running, so separate runners never interrupt each
 * other.
 */
export class LayoutRunner {
  private worker: Worker | null = null;
  private pending: { id: number; resolve: (node: ElkNode) => void; reject: (error: Error) => void } | null = null;
  private sequence = 0;

  run(graph: ElkNode): Promise<ElkNode> {
    if (typeof Worker === "undefined") return inThread()(graph);
    // Stopping the worker is the only way to abandon ELK mid-layout.
    this.stop();
    if (!this.worker) {
      const worker = new Worker(new URL("./layout.worker.ts", import.meta.url), { type: "module" });
      worker.onmessage = (event: MessageEvent<{ id: number; result?: ElkNode; error?: string }>) => {
        const job = this.pending;
        if (!job || job.id !== event.data.id) return;
        this.pending = null;
        if (event.data.result) job.resolve(event.data.result);
        else job.reject(new Error(event.data.error ?? t.architecture.layoutError));
      };
      worker.onerror = (event) => {
        const job = this.pending;
        this.pending = null;
        this.worker?.terminate();
        this.worker = null;
        job?.reject(new Error(event.message || t.architecture.layoutStopped));
      };
      this.worker = worker;
    }
    const id = ++this.sequence;
    const active = this.worker;
    return new Promise<ElkNode>((resolve, reject) => {
      this.pending = { id, resolve, reject };
      active.postMessage({ id, graph });
    });
  }

  /** Stops the layout in progress, if any, rejecting it as superseded. */
  stop(): void {
    if (!this.pending) return;
    this.pending.reject(new LayoutSuperseded());
    this.pending = null;
    this.worker?.terminate();
    this.worker = null;
  }
}

const shared = new LayoutRunner();

/** Lays out a graph in the diagram's layout worker. */
export function runLayout(graph: ElkNode): Promise<ElkNode> {
  return shared.run(graph);
}

/** Measures, lays out and validates a visible graph. */
export async function layoutDiagram(
  graph: VisibleGraph,
  measure: TextMeasure,
  runner: LayoutRunner = shared,
): Promise<DiagramLayout> {
  await diagramFonts();
  const input = toElk(graph, measure);
  const result = await runner.run(input.graph);
  return fromElk(result, graph, input.boxes);
}
