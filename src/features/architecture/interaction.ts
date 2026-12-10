/**
 * What the pointer or keyboard is on in the diagram, the highlight it
 * causes, and the text of its tooltip. Pure functions over the layout, so
 * hover and pin never trigger a layout.
 */
import { t } from "../../i18n/en-US";
import type { ArchitectureDiagram } from "../../types/generated/ArchitectureDiagram";
import type { ChangeStatus } from "../../types/generated/ChangeStatus";
import type { DiagramNode } from "../../types/generated/DiagramNode";
import type { LineCounts } from "../../types/generated/LineCounts";
import type { DiagramLayout, PlacedNode } from "./layout";
import { nameLabel, rowLabel, stereotypeLabel } from "./measure";

/** A thing in the diagram that can be hovered, focused or clicked. */
export type DiagramTarget =
  | { type: "node"; id: string }
  | { type: "row"; node: string; row: string }
  | { type: "edge"; id: string }
  | { type: "group"; id: string }
  | { type: "toggle"; id: string };

/** Elements and relationships kept at full opacity; everything else fades. */
export interface Highlight {
  nodes: ReadonlySet<string>;
  edges: ReadonlySet<string>;
  /** A highlighted row; row identifiers are unique only within their box. */
  row: { node: string; row: string } | null;
}

/** Reads the target from the `data-target` attributes of the drawing. */
export function targetOf(element: EventTarget | null): DiagramTarget | null {
  if (!(element instanceof Element)) return null;
  const hit = element.closest<SVGElement | HTMLElement>("[data-target]");
  if (!hit) return null;
  const id = hit.dataset.id ?? "";
  switch (hit.dataset.target) {
    case "node":
      return { type: "node", id };
    case "row":
      return { type: "row", node: hit.dataset.node ?? "", row: id };
    case "edge":
      return { type: "edge", id };
    case "group":
      return { type: "group", id };
    case "toggle":
      return { type: "toggle", id };
    default:
      return null;
  }
}

export function sameTarget(a: DiagramTarget | null, b: DiagramTarget | null): boolean {
  return JSON.stringify(a) === JSON.stringify(b);
}

/** The drawn element standing for a pinned declaration (its box, or its row in a module box). */
export function pinnedTarget(layout: DiagramLayout | null, pinned: string | null): DiagramTarget | null {
  if (!layout || pinned === null) return null;
  for (const placed of layout.nodes) {
    if (placed.visual.id === pinned) return { type: "node", id: pinned };
  }
  for (const placed of layout.nodes) {
    if (placed.visual.type === "symbol" && placed.visual.rows.some((r) => r.nodeId === pinned)) {
      return { type: "row", node: placed.visual.id, row: pinned };
    }
  }
  return null;
}

/** A node with its neighbors and relationships, or a relationship with its endpoints. */
export function highlightOf(layout: DiagramLayout | null, target: DiagramTarget | null): Highlight | null {
  if (!layout || !target) return null;
  if (target.type === "edge") {
    const edge = layout.edges.find((e) => e.edge.id === target.id);
    if (!edge) return null;
    return { nodes: new Set([edge.edge.source, edge.edge.target]), edges: new Set([edge.edge.id]), row: null };
  }
  if (target.type !== "node" && target.type !== "row") return null;
  const id = target.type === "node" ? target.id : target.node;
  const nodes = new Set([id]);
  const edges = new Set<string>();
  for (const { edge } of layout.edges) {
    if (edge.source === id || edge.target === id) {
      edges.add(edge.id);
      nodes.add(edge.source);
      nodes.add(edge.target);
    }
  }
  return { nodes, edges, row: target.type === "row" ? { node: target.node, row: target.row } : null };
}

/**
 * The boxes standing for `nodes` (a declaration drawn as a row highlights
 * its box) and the relationships between them: a commit's changes.
 */
export function nodesHighlight(layout: DiagramLayout | null, nodes: ReadonlySet<string>): Highlight | null {
  if (!layout || nodes.size === 0) return null;
  const shown = new Set<string>();
  for (const placed of layout.nodes) {
    const visual = placed.visual;
    if (nodes.has(visual.id) || (visual.type === "symbol" && visual.rows.some((r) => r.nodeId && nodes.has(r.nodeId)))) {
      shown.add(visual.id);
    }
  }
  if (shown.size === 0) return null;
  const edges = new Set<string>();
  for (const { edge } of layout.edges) {
    if (shown.has(edge.source) && shown.has(edge.target)) edges.add(edge.id);
  }
  return { nodes: shown, edges, row: null };
}

export interface TooltipContent {
  title: string;
  subtitle: string | null;
  status: ChangeStatus | null;
  lines: string[];
  /** Full text that the box may have shortened (a signature or path). */
  code: string | null;
}

export function linesText(lines: LineCounts | null | undefined): string {
  return lines ? t.architecture.lines(lines.added, lines.removed) : t.architecture.linesUnknown;
}

/** The status sentence of a declaration, with its rename or move. */
export function statusText(node: DiagramNode): string[] {
  const out: string[] = [t.architecture.status[node.status]];
  if (node.renamed && node.formerName) out.push(t.architecture.renamed(node.formerQualifiedName ?? node.formerName));
  if (node.moved && node.formerPath) out.push(t.architecture.moved(node.formerPath));
  if (node.structural) out.push(t.architecture.structural);
  if (node.strategy === "fingerprint" || node.strategy === "similarity") out.push(t.architecture.inferred);
  if (node.partial) out.push(t.architecture.partial);
  return out;
}

function nodeLines(node: DiagramNode): string[] {
  const lines = statusText(node);
  if (node.status !== "unchanged" && node.status !== "unknown") lines.push(linesText(node.lines));
  if (node.membersChanged > 0) lines.push(t.architecture.details.membersChanged(node.membersChanged));
  if (node.edgesAdded + node.edgesRemoved > 0) {
    lines.push(`${t.architecture.details.relations}: ${t.architecture.details.relationsChanged(node.edgesAdded, node.edgesRemoved)}`);
  }
  return lines;
}

function placedNode(layout: DiagramLayout, id: string): PlacedNode | undefined {
  return layout.nodes.find((n) => n.visual.id === id);
}

/** The tooltip of a target, or `null` when it has nothing to say. */
export function describe(
  target: DiagramTarget,
  diagram: ArchitectureDiagram,
  layout: DiagramLayout,
): TooltipContent | null {
  switch (target.type) {
    case "node": {
      const placed = placedNode(layout, target.id);
      if (!placed) return null;
      const visual = placed.visual;
      if (visual.type === "symbol") {
        const node = visual.node;
        return {
          title: nameLabel(visual),
          subtitle: [stereotypeLabel(visual), t.architecture.languages[node.language]].filter(Boolean).join(" · "),
          status: node.status,
          lines: nodeLines(node),
          code: node.path,
        };
      }
      if (visual.type === "external") {
        const external = visual.external;
        return {
          title: external.path.join(external.language === "rust" ? "::" : "."),
          subtitle: `«external» · ${external.library}`,
          status: null,
          lines: external.standard
            ? [t.architecture.standardLibrary, t.architecture.externalHint]
            : [t.architecture.externalHint],
          code: null,
        };
      }
      return {
        title: visual.group.label,
        subtitle: `«${visual.group.kind}»`,
        status: visual.group.status,
        lines: [...groupLines(visual.group.summary, visual.components), t.architecture.expandHint],
        code: null,
      };
    }
    case "row": {
      const placed = placedNode(layout, target.node);
      if (!placed || placed.visual.type !== "symbol") return null;
      const row = placed.visual.rows.find((r) => r.id === target.row);
      if (!row) return null;
      const symbol = row.nodeId ? diagram.nodes.find((n) => n.id === row.nodeId) : undefined;
      const member = symbol ? undefined : placed.visual.node.members.find((m) => m.id === row.id);
      const lines: string[] = symbol ? nodeLines(symbol) : [t.architecture.status[row.status]];
      if (member && member.status !== "unchanged" && member.status !== "unknown") lines.push(linesText(member.lines));
      return {
        title: symbol ? symbol.name : (member?.name ?? row.text),
        subtitle: symbol ? `«${symbol.kind}»` : member ? member.kind : null,
        status: row.status,
        lines,
        code: rowLabel(row),
      };
    }
    case "edge": {
      const placed = layout.edges.find((e) => e.edge.id === target.id);
      if (!placed) return null;
      const edge = placed.edge;
      const name = (id: string) => {
        const node = placedNode(layout, id);
        return node ? nameLabel(node.visual) : id;
      };
      const source = diagram.edges.find((e) => e.id === edge.edgeIds[0]);
      const lines: string[] = [t.architecture.edgeStatus[edge.status]];
      if (edge.label) lines.push(edge.label);
      if (edge.edgeIds.length > 1) lines.push(t.architecture.aggregated(edge.edgeIds.length));
      else if (source) {
        lines.push(t.architecture.evidence(source.evidenceCount));
        if (source.provenance === "inferred") lines.push(t.architecture.inferred);
      }
      return {
        title: `${name(edge.source)} → ${name(edge.target)}`,
        subtitle: t.architecture.kinds[edge.kind],
        status: null,
        lines,
        code: null,
      };
    }
    case "group": {
      const placed = layout.groups.find((g) => g.group.id === target.id);
      if (!placed) return null;
      const group = placed.group;
      if (!group.group) return { title: group.label, subtitle: "«external»", status: null, lines: [], code: null };
      const summary = group.group.summary;
      const total = summary.added + summary.deleted + summary.modified + summary.relocated + summary.unchanged + summary.unknown;
      return {
        title: group.label,
        subtitle: `«${group.kind}»`,
        status: group.status,
        lines: groupLines(summary, total),
        code: null,
      };
    }
    case "toggle":
      return null;
  }
}

function groupLines(
  summary: { added: number; deleted: number; modified: number; relocated: number; unknown: number; lines?: LineCounts | null },
  total: number,
): string[] {
  const changed = summary.added + summary.deleted + summary.modified + summary.relocated;
  const lines = [t.architecture.summary(changed, total)];
  const parts: string[] = [];
  if (summary.added) parts.push(`${summary.added} ${t.architecture.status.added.toLowerCase()}`);
  if (summary.deleted) parts.push(`${summary.deleted} ${t.architecture.status.deleted.toLowerCase()}`);
  if (summary.modified) parts.push(`${summary.modified} ${t.architecture.status.modified.toLowerCase()}`);
  if (summary.relocated) parts.push(`${summary.relocated} ${t.architecture.status.relocated.toLowerCase()}`);
  if (summary.unknown) parts.push(`${summary.unknown} ${t.architecture.status.unknown.toLowerCase()}`);
  if (parts.length) lines.push(parts.join(" · "));
  if (changed > 0) lines.push(linesText(summary.lines));
  return lines;
}
