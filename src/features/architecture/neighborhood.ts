/**
 * Dependency neighborhood: the declarations reachable from a chosen one over
 * the current view's known relationships, by direction and depth. A
 * breadth-first search with a visited set, so cycles end it.
 */
import type { ArchitectureDiagram } from "../../types/generated/ArchitectureDiagram";
import { groupsOf, passes, type DiagramFilters } from "./model";

export type FocusDirection = "both" | "incoming" | "outgoing";
export type FocusDepth = 1 | 2 | "all";

export interface DependencyFocus {
  nodeId: string;
  direction: FocusDirection;
  depth: FocusDepth;
}

export interface Neighborhood {
  /** The declarations in the neighborhood, the focused one included. */
  nodes: ReadonlySet<string>;
  /** Distance from the focused declaration. */
  distance: ReadonlyMap<string, number>;
}

export function neighborhood(
  diagram: ArchitectureDiagram,
  filters: DiagramFilters,
  focus: DependencyFocus,
): Neighborhood {
  const groups = groupsOf(diagram);
  const shown = new Set(diagram.nodes.filter((n) => passes(n, filters, groups)).map((n) => n.id));
  const outgoing = new Map<string, string[]>();
  const incoming = new Map<string, string[]>();
  for (const edge of diagram.edges) {
    if (edge.external || filters.hiddenRelations.includes(edge.kind)) continue;
    if (!shown.has(edge.source) || !shown.has(edge.target)) continue;
    outgoing.set(edge.source, [...(outgoing.get(edge.source) ?? []), edge.target]);
    incoming.set(edge.target, [...(incoming.get(edge.target) ?? []), edge.source]);
  }
  const limit = focus.depth === "all" ? Infinity : focus.depth;
  const distance = new Map<string, number>([[focus.nodeId, 0]]);
  let frontier = [focus.nodeId];
  for (let level = 1; level <= limit && frontier.length > 0; level += 1) {
    const next: string[] = [];
    for (const id of frontier) {
      const neighbors = [
        ...(focus.direction === "incoming" ? [] : (outgoing.get(id) ?? [])),
        ...(focus.direction === "outgoing" ? [] : (incoming.get(id) ?? [])),
      ];
      for (const neighbor of neighbors) {
        if (distance.has(neighbor)) continue;
        distance.set(neighbor, level);
        next.push(neighbor);
      }
    }
    frontier = next;
  }
  return { nodes: new Set(distance.keys()), distance };
}
