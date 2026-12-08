/**
 * Heat map: a linear orange tint for visible, matched, changed declarations
 * by the chosen metric. Added, deleted, unknown and external components keep
 * their own state cues and stay out of the scale; unchanged or zero-valued
 * matched ones fade. A value of zero never makes a declaration unchanged.
 */
import type { DiagramNode } from "../../types/generated/DiagramNode";
import type { HeatMetric } from "../../types/generated/HeatMetric";
import type { VisualEdge, VisualNode } from "./model";

export interface Heat {
  metric: HeatMetric;
  /** Measured value of each eligible box with a positive value. */
  values: ReadonlyMap<string, number>;
  /** Position of each value on the scale, in (0, 1]. */
  ratios: ReadonlyMap<string, number>;
  min: number;
  max: number;
  /** Matched boxes without a positive value, drawn faded. */
  faded: ReadonlySet<string>;
  /** Unchanged relationships between faded boxes. */
  fadedEdges: ReadonlySet<string>;
}

/** The metric's value for a declaration, or `null` when it is unknown. */
export function metricValue(node: DiagramNode, metric: HeatMetric): number | null {
  switch (metric) {
    case "changedLines":
      return node.lines ? node.lines.added + node.lines.removed : node.status === "unchanged" ? 0 : null;
    case "changedMembers":
      return node.membersChanged;
    case "changedRelations":
      return node.edgesAdded + node.edgesRemoved;
  }
}

function matched(node: DiagramNode): boolean {
  return node.status === "modified" || node.status === "relocated" || node.status === "unchanged";
}

export function heatOf(nodes: readonly VisualNode[], edges: readonly VisualEdge[], metric: HeatMetric): Heat {
  const values = new Map<string, number>();
  const faded = new Set<string>();
  for (const visual of nodes) {
    if (visual.type !== "symbol" || !matched(visual.node)) continue;
    const value = metricValue(visual.node, metric);
    if (value === null) continue;
    if (value > 0) values.set(visual.id, value);
    else faded.add(visual.id);
  }
  let min = Infinity;
  let max = 0;
  for (const value of values.values()) {
    min = Math.min(min, value);
    max = Math.max(max, value);
  }
  const ratios = new Map<string, number>();
  for (const [id, value] of values) ratios.set(id, value / max);
  const fadedEdges = new Set<string>();
  for (const edge of edges) {
    if (edge.status === "unchanged" && faded.has(edge.source) && faded.has(edge.target)) fadedEdges.add(edge.id);
  }
  return { metric, values, ratios, min: values.size ? min : 0, max, faded, fadedEdges };
}
