/**
 * The presentation model of the architecture diagram: which declarations,
 * groups and relationships are drawn for the current view, filters and
 * collapsed groups. Pure functions over the backend's diagram, so that
 * filtering never touches analysis and every rule is unit-testable.
 */
import type { ArchitectureDiagram } from "../../types/generated/ArchitectureDiagram";
import type { ChangeStatus } from "../../types/generated/ChangeStatus";
import type { DiagramEdge } from "../../types/generated/DiagramEdge";
import type { DiagramExternal } from "../../types/generated/DiagramExternal";
import type { DiagramGroup } from "../../types/generated/DiagramGroup";
import type { DiagramMember } from "../../types/generated/DiagramMember";
import type { DiagramNode } from "../../types/generated/DiagramNode";
import type { EdgeStatus } from "../../types/generated/EdgeStatus";
import type { GroupKind } from "../../types/generated/GroupKind";
import type { MemberKind } from "../../types/generated/MemberKind";
import type { Perspective } from "../../types/generated/Perspective";
import type { RelationshipKind } from "../../types/generated/RelationshipKind";
import type { SourceLanguage } from "../../types/generated/SourceLanguage";
import type { SymbolKind } from "../../types/generated/SymbolKind";
import type { Visibility } from "../../types/generated/Visibility";

/** `Changed only` is the combined perspective with unchanged items hidden. */
export type DiagramView = "combined" | "base" | "target" | "changed";

export interface DiagramFilters {
  view: DiagramView;
  hiddenLanguages: SourceLanguage[];
  hiddenStatuses: ChangeStatus[];
  hiddenRelations: RelationshipKind[];
  showExternals: boolean;
  /** Only declarations inside this group (at any depth), when set. */
  scopeGroup: string | null;
  /** Only declarations whose path (or former path) contains this text, ignoring case. */
  path: string;
}

export const DEFAULT_FILTERS: DiagramFilters = {
  view: "combined",
  hiddenLanguages: [],
  hiddenStatuses: [],
  hiddenRelations: [],
  showExternals: true,
  scopeGroup: null,
  path: "",
};

/** Components drawn at full detail before groups start collapsed. */
export const OPEN_DETAIL_LIMIT = 200;
/** Default visible-component budget, met by aggregation, never by dropping. */
export const DEFAULT_VISIBLE_BUDGET = 1000;

export function perspectiveOf(view: DiagramView): Perspective {
  return view === "changed" ? "combined" : view;
}

/** A row inside a box: a member, or a free function or value of a module. */
export interface Row {
  /** Member identifier, or the row symbol's node identifier. */
  id: string;
  /** The row symbol's node, for module rows. */
  nodeId: string | null;
  compartment: "attributes" | "operations";
  visibility: Visibility;
  text: string;
  status: ChangeStatus;
  isStatic: boolean;
  isAbstract: boolean;
}

export type VisualNode =
  | {
      type: "symbol";
      id: string;
      node: DiagramNode;
      rows: Row[];
      group: string | null;
    }
  | {
      type: "external";
      id: string;
      external: DiagramExternal;
      group: string;
    }
  | {
      /** A collapsed group drawn as one box. */
      type: "aggregate";
      id: string;
      group: DiagramGroup;
      components: number;
      parentGroup: string | null;
    };

export interface VisualGroup {
  id: string;
  label: string;
  kind: GroupKind | "external";
  parent: string | null;
  status: ChangeStatus;
  /** The diagram group, absent for the synthetic groups of externals. */
  group: DiagramGroup | null;
  /** The node the group stands for (a module), if any. */
  moduleNode: string | null;
}

export interface VisualEdge {
  id: string;
  kind: RelationshipKind;
  source: string;
  target: string;
  status: EdgeStatus;
  label: string | null;
  /** Relationships drawn as this one (more than one when aggregated). */
  edgeIds: string[];
}

export interface VisibleGraph {
  nodes: VisualNode[];
  groups: VisualGroup[];
  edges: VisualEdge[];
  /** Diagram nodes shown (directly, as rows or inside aggregates). */
  shownNodes: number;
  /** Diagram nodes the filters hide. */
  filteredNodes: number;
  /** Diagram nodes outside the dependency neighborhood in focus. */
  outsideFocus: number;
}

const ROW_KINDS: ReadonlySet<SymbolKind> = new Set(["function", "constant", "static", "variable"]);
const CONTAINER_KINDS: ReadonlySet<SymbolKind> = new Set(["module", "namespace"]);
const OPERATION_KINDS: ReadonlySet<MemberKind> = new Set([
  "method",
  "constructor",
  "getter",
  "setter",
  "callSignature",
]);

export function isContainer(kind: SymbolKind): boolean {
  return CONTAINER_KINDS.has(kind);
}

export function isChanged(status: ChangeStatus): boolean {
  return status !== "unchanged";
}

/** Whether the filters show a declaration. */
export function passes(node: DiagramNode, filters: DiagramFilters, groups: ReadonlyMap<string, DiagramGroup>): boolean {
  if (filters.view === "changed" && !isChanged(node.status)) return false;
  if (filters.hiddenLanguages.includes(node.language)) return false;
  if (filters.hiddenStatuses.includes(node.status)) return false;
  return inScope(node, filters, groups);
}

/** Whether a declaration lies inside the filters' group and path scope. */
export function inScope(node: DiagramNode, filters: DiagramFilters, groups: ReadonlyMap<string, DiagramGroup>): boolean {
  if (filters.scopeGroup !== null && !chain(groups, node.group).includes(filters.scopeGroup)) return false;
  return pathMatches(node, filters.path);
}

export function pathMatches(node: DiagramNode, path: string): boolean {
  const needle = path.trim().toLowerCase();
  if (!needle) return true;
  return node.path.toLowerCase().includes(needle) || (node.formerPath?.toLowerCase().includes(needle) ?? false);
}

/** The diagram's groups by identifier. */
export function groupsOf(diagram: ArchitectureDiagram): Map<string, DiagramGroup> {
  return new Map(diagram.groups.map((g) => [g.id, g]));
}

function memberRow(member: DiagramMember): Row {
  return {
    id: member.id,
    nodeId: null,
    compartment: OPERATION_KINDS.has(member.kind) ? "operations" : "attributes",
    visibility: member.visibility,
    text: member.signature,
    status: member.status,
    isStatic: member.isStatic,
    isAbstract: member.isAbstract,
  };
}

function symbolRow(node: DiagramNode): Row {
  return {
    id: node.id,
    nodeId: node.id,
    compartment: node.kind === "function" ? "operations" : "attributes",
    visibility: node.visibility,
    text: node.signature,
    status: node.status,
    isStatic: false,
    isAbstract: node.isAbstract,
  };
}

/** Group identifiers from a group up to its root. */
export function chain(groups: ReadonlyMap<string, DiagramGroup>, start: string | null | undefined): string[] {
  const out: string[] = [];
  const seen = new Set<string>();
  let current = start ?? null;
  while (current !== null && !seen.has(current)) {
    seen.add(current);
    out.push(current);
    current = groups.get(current)?.parent ?? null;
  }
  return out;
}

/**
 * The groups holding shown declarations by depth, and the shallowest depth
 * with more than one of them (the first level that splits the model).
 */
function groupLevels(diagram: ArchitectureDiagram, filters: DiagramFilters) {
  const groups = new Map(diagram.groups.map((g) => [g.id, g]));
  const counted = new Set<string>();
  for (const node of diagram.nodes) {
    if (!passes(node, filters, groups)) continue;
    for (const id of chain(groups, node.group)) counted.add(id);
  }
  const byDepth = new Map<number, string[]>();
  for (const id of counted) {
    const depth = chain(groups, id).length - 1;
    byDepth.set(depth, [...(byDepth.get(depth) ?? []), id]);
  }
  const levels = [...byDepth.keys()].sort((a, b) => a - b);
  const splitting = levels.find((level) => (byDepth.get(level)?.length ?? 0) > 1) ?? null;
  return { byDepth, levels, splitting };
}

/**
 * The collapsed groups to start with: none for a small model; otherwise the
 * shallowest level that splits the model, then larger groups until the
 * visible budget is met.
 */
export function initialCollapsed(
  diagram: ArchitectureDiagram,
  filters: DiagramFilters,
  budget = DEFAULT_VISIBLE_BUDGET,
): Set<string> {
  const groups = groupsOf(diagram);
  const shown = diagram.nodes.filter((n) => passes(n, filters, groups));
  if (shown.length <= OPEN_DETAIL_LIMIT) return new Set();
  const { byDepth, levels, splitting } = groupLevels(diagram, filters);
  const level = splitting ?? levels[0] ?? 0;
  const collapsed = new Set([...(byDepth.get(level) ?? [])].sort());
  // Still too many boxes: collapse the parents of the largest groups.
  let graph = visibleGraph(diagram, filters, collapsed);
  for (let parent = level - 1; parent >= 0 && graph.nodes.length > budget; parent -= 1) {
    for (const id of [...(byDepth.get(parent) ?? [])].sort()) collapsed.add(id);
    graph = visibleGraph(diagram, filters, collapsed);
  }
  return collapsed;
}

/**
 * The groups drawn as aggregates in the zoomed-out overview: the first
 * level that splits the model, or none when no level does.
 */
export function overviewGroups(diagram: ArchitectureDiagram, filters: DiagramFilters): Set<string> {
  const { byDepth, splitting } = groupLevels(diagram, filters);
  return new Set(splitting === null ? [] : (byDepth.get(splitting) ?? []));
}

/**
 * Collapses further groups, deepest and largest first, until at most
 * `budget` boxes are drawn. Groups in `keepOpen` stay open, so the result
 * may stay above the budget; nothing is ever dropped.
 */
export function withinBudget(
  diagram: ArchitectureDiagram,
  filters: DiagramFilters,
  collapsed: ReadonlySet<string>,
  budget: number,
  keepOpen: ReadonlySet<string> = new Set(),
): Set<string> {
  const result = new Set(collapsed);
  let graph = visibleGraph(diagram, filters, result);
  if (graph.nodes.length <= budget) return result;
  const groups = new Map(diagram.groups.map((g) => [g.id, g]));
  const depth = (id: string) => chain(groups, id).length - 1;
  while (graph.nodes.length > budget) {
    // Boxes drawn inside each open group, at any depth.
    const counts = new Map<string, number>();
    for (const visual of graph.nodes) {
      const start = visual.type === "symbol" ? visual.group : visual.type === "aggregate" ? visual.parentGroup : null;
      for (const id of chain(groups, start)) counts.set(id, (counts.get(id) ?? 0) + 1);
    }
    const candidates = [...counts.entries()]
      .filter(([id, count]) => count > 1 && !keepOpen.has(id) && !result.has(id))
      .sort(([a, ca], [b, cb]) => depth(b) - depth(a) || cb - ca || a.localeCompare(b));
    if (candidates.length === 0) break;
    // Collapse the deepest level's groups, largest first, as far as needed.
    const level = depth(candidates[0]?.[0] ?? "");
    let excess = graph.nodes.length - budget;
    for (const [id, count] of candidates) {
      if (excess <= 0 || depth(id) !== level) break;
      result.add(id);
      excess -= count - 1;
    }
    graph = visibleGraph(diagram, filters, result);
  }
  return result;
}

/** The drawable graph for a view, its filters and the collapsed groups. */
export function visibleGraph(
  diagram: ArchitectureDiagram,
  filters: DiagramFilters,
  collapsed: ReadonlySet<string>,
  /** Only these declarations (a dependency neighborhood), when given. */
  only?: ReadonlySet<string>,
): VisibleGraph {
  const groups = new Map(diagram.groups.map((g) => [g.id, g]));
  const byId = new Map(diagram.nodes.map((n) => [n.id, n]));
  const passing = diagram.nodes.filter((n) => passes(n, filters, groups));
  const shown = only ? passing.filter((n) => only.has(n.id)) : passing;
  const shownIds = new Set(shown.map((n) => n.id));

  // The outermost collapsed group around a node, if any.
  const collapsedAround = (group: string | null | undefined): string | null => {
    let outer: string | null = null;
    for (const id of chain(groups, group)) if (collapsed.has(id)) outer = id;
    return outer;
  };

  // Free functions and values of a shown module become its rows.
  const rowOf = new Map<string, string>();
  for (const node of shown) {
    const parent = node.parent ? byId.get(node.parent) : undefined;
    if (ROW_KINDS.has(node.kind) && parent && isContainer(parent.kind) && shownIds.has(parent.id)) {
      rowOf.set(node.id, parent.id);
    }
  }
  const moduleRows = new Map<string, Row[]>();
  for (const node of shown) {
    const module = rowOf.get(node.id);
    if (module) moduleRows.set(module, [...(moduleRows.get(module) ?? []), symbolRow(node)]);
  }

  // Where each shown node is drawn.
  const visualOf = new Map<string, string>();
  const aggregates = new Map<string, number>();
  const nodes: VisualNode[] = [];
  const moduleGroupOf = new Map<string, string>();
  for (const group of diagram.groups) if (group.module) moduleGroupOf.set(group.module, group.id);
  // Modules without rows are represented by their group frame.
  const frames = new Map<string, DiagramNode>();
  const box = (node: DiagramNode, rows: Row[]) => {
    visualOf.set(node.id, node.id);
    nodes.push({ type: "symbol", id: node.id, node, rows, group: groups.has(node.group) ? node.group : null });
  };
  for (const node of shown) {
    const outer = collapsedAround(node.group);
    if (outer) {
      visualOf.set(node.id, outer);
      aggregates.set(outer, (aggregates.get(outer) ?? 0) + 1);
      continue;
    }
    const module = rowOf.get(node.id);
    if (module) {
      visualOf.set(node.id, module);
      continue;
    }
    const frame = moduleGroupOf.get(node.id);
    if (isContainer(node.kind) && !moduleRows.has(node.id) && frame) {
      visualOf.set(node.id, frame);
      frames.set(frame, node);
      continue;
    }
    box(node, isContainer(node.kind) ? (moduleRows.get(node.id) ?? []) : node.members.map(memberRow));
  }
  for (const [id, components] of [...aggregates.entries()].sort(([a], [b]) => a.localeCompare(b))) {
    const group = groups.get(id);
    if (!group) continue;
    nodes.push({ type: "aggregate", id, group, components, parentGroup: group.parent ?? null });
  }

  // Relationships between drawn things; aggregated ones merge. A frame is
  // not an endpoint: a module with relationships is drawn as a box.
  const externals = new Map(diagram.externals.map((e) => [e.id, e]));
  const usedExternals = new Set<string>();
  const edges = new Map<string, VisualEdge>();
  const endpoint = (visual: string | undefined): string | undefined => {
    if (visual === undefined) return undefined;
    const module = frames.get(visual);
    if (!module) return visual;
    frames.delete(visual);
    box(module, []);
    return module.id;
  };
  for (const edge of diagram.edges) {
    if (filters.hiddenRelations.includes(edge.kind)) continue;
    if (edge.external && (!filters.showExternals || !externals.has(edge.target))) continue;
    if (filters.view === "changed" && edge.status === "unchanged" && !bothShown(edge, shownIds)) continue;
    const rawSource = visualOf.get(edge.source);
    const rawTarget = edge.external ? edge.target : visualOf.get(edge.target);
    if (!rawSource || !rawTarget || rawSource === rawTarget) continue;
    const source = endpoint(rawSource);
    const target = edge.external ? rawTarget : endpoint(rawTarget);
    if (!source || !target || source === target) continue;
    addEdge(edges, edge, source, target);
    if (edge.external) usedExternals.add(edge.target);
  }

  // External placeholders, grouped by language and library.
  const externalGroups = new Map<string, VisualGroup>();
  for (const id of [...usedExternals].sort()) {
    const external = externals.get(id);
    if (!external) continue;
    const groupId = `external-group:${external.language}:${external.library}`;
    if (!externalGroups.has(groupId)) {
      externalGroups.set(groupId, {
        id: groupId,
        label: external.library,
        kind: "external",
        parent: null,
        status: "unchanged",
        group: null,
        moduleNode: null,
      });
    }
    nodes.push({ type: "external", id, external, group: groupId });
  }

  // Groups that contain something drawn, with their ancestors.
  const needed = new Set<string>();
  for (const node of nodes) {
    const start = node.type === "symbol" ? node.group : node.type === "aggregate" ? node.parentGroup : null;
    for (const id of chain(groups, start)) needed.add(id);
  }
  for (const id of frames.keys()) for (const g of chain(groups, id)) needed.add(g);
  const visualGroups: VisualGroup[] = diagram.groups
    .filter((g) => needed.has(g.id) && !collapsedAround(g.id))
    .map((g) => ({
      id: g.id,
      label: g.label,
      kind: g.kind,
      parent: g.parent ?? null,
      status: g.status,
      group: g,
      moduleNode: g.module ?? null,
    }));
  visualGroups.push(...externalGroups.values());

  return {
    nodes,
    groups: visualGroups,
    edges: [...edges.values()],
    shownNodes: shown.length,
    filteredNodes: diagram.nodes.length - passing.length,
    outsideFocus: passing.length - shown.length,
  };
}

function bothShown(edge: DiagramEdge, shown: ReadonlySet<string>): boolean {
  return shown.has(edge.source) && (edge.external || shown.has(edge.target));
}

function addEdge(edges: Map<string, VisualEdge>, edge: DiagramEdge, source: string, target: string) {
  const key = `${edge.kind}|${source}|${target}|${edge.status}|${edge.label ?? ""}`;
  const existing = edges.get(key);
  if (existing) {
    existing.edgeIds.push(edge.id);
    return;
  }
  edges.set(key, {
    id: `edge:${edges.size}`,
    kind: edge.kind,
    source,
    target,
    status: edge.status,
    label: edge.label ?? null,
    edgeIds: [edge.id],
  });
}

/** UML visibility markers. */
export function visibilityMarker(visibility: Visibility): string {
  switch (visibility) {
    case "public":
      return "+";
    case "private":
      return "−";
    case "protected":
      return "#";
    case "restricted":
      return "~";
    case "conventional":
      return "_";
  }
}

/** The stereotype line of a box, if any (`«interface»`, `«enum»`). */
export function stereotypeOf(node: DiagramNode): string | null {
  const own = node.stereotypes[0];
  if (own) return `«${own}»`;
  switch (node.kind) {
    case "interface":
    case "trait":
    case "enum":
    case "struct":
    case "union":
    case "module":
    case "namespace":
      return `«${node.kind}»`;
    case "typeAlias":
      return "«type»";
    case "function":
    case "constant":
    case "static":
    case "variable":
      return `«${node.kind}»`;
    case "class":
      return null;
  }
}
