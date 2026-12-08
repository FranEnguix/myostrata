/**
 * The accessible alternative to the diagram: groups, declarations and
 * members as a tree, for the same view, filters and dependency focus.
 * Flattened to the expanded rows so that long trees can be windowed.
 */
import type { ArchitectureDiagram } from "../../types/generated/ArchitectureDiagram";
import type { DiagramGroup } from "../../types/generated/DiagramGroup";
import type { DiagramMember } from "../../types/generated/DiagramMember";
import type { DiagramNode } from "../../types/generated/DiagramNode";
import { chain, passes, type DiagramFilters } from "./model";

export type OutlineItem =
  | { type: "group"; key: string; group: DiagramGroup }
  | { type: "node"; key: string; node: DiagramNode }
  | { type: "member"; key: string; node: DiagramNode; member: DiagramMember };

export interface OutlineRow {
  item: OutlineItem;
  /** 1-based, as `aria-level`. */
  level: number;
  /** 1-based position among its siblings, and their number. */
  position: number;
  siblings: number;
  expandable: boolean;
  parent: string | null;
}

export interface OutlineTree {
  roots: OutlineItem[];
  children: ReadonlyMap<string, OutlineItem[]>;
}

export const groupKey = (id: string) => `g:${id}`;
export const nodeKey = (id: string) => `n:${id}`;

const byLabel = (a: string, b: string) => a.localeCompare(b);

export function outlineTree(
  diagram: ArchitectureDiagram,
  filters: DiagramFilters,
  only?: ReadonlySet<string>,
): OutlineTree {
  const shown = diagram.nodes.filter((n) => passes(n, filters) && (!only || only.has(n.id)));
  const groups = new Map(diagram.groups.map((g) => [g.id, g]));
  // Groups holding something shown, with their ancestors.
  const needed = new Set<string>();
  for (const node of shown) for (const id of chain(groups, node.group)) needed.add(id);
  // A module group stands for its module node, which is not listed again.
  const groupModules = new Set(diagram.groups.flatMap((g) => (g.module ? [g.module] : [])));

  const children = new Map<string, OutlineItem[]>();
  const add = (parent: string | null, item: OutlineItem) => {
    const key = parent ?? "";
    children.set(key, [...(children.get(key) ?? []), item]);
  };
  for (const group of diagram.groups) {
    if (!needed.has(group.id)) continue;
    const parent = group.parent && groups.has(group.parent) ? groupKey(group.parent) : null;
    add(parent, { type: "group", key: groupKey(group.id), group });
  }
  for (const node of shown) {
    if (groupModules.has(node.id) && node.members.length === 0) continue;
    const parent = groups.has(node.group) ? groupKey(node.group) : null;
    add(parent, { type: "node", key: nodeKey(node.id), node });
    for (const member of node.members) {
      add(nodeKey(node.id), { type: "member", key: `m:${node.id}:${member.id}`, node, member });
    }
  }
  const label = (item: OutlineItem) =>
    item.type === "group" ? item.group.label : item.type === "node" ? item.node.name : item.member.name;
  const order = (item: OutlineItem) => (item.type === "group" ? 0 : 1);
  for (const list of children.values()) {
    list.sort((a, b) => order(a) - order(b) || byLabel(label(a), label(b)) || byLabel(a.key, b.key));
  }
  const roots = children.get("") ?? [];
  children.delete("");
  return { roots, children };
}

/** The rows of the expanded part of the tree, in reading order. */
export function outlineRows(tree: OutlineTree, expanded: ReadonlySet<string>): OutlineRow[] {
  const rows: OutlineRow[] = [];
  const visit = (items: OutlineItem[], level: number, parent: string | null) => {
    items.forEach((item, index) => {
      const kids = tree.children.get(item.key) ?? [];
      rows.push({ item, level, position: index + 1, siblings: items.length, expandable: kids.length > 0, parent });
      if (kids.length > 0 && expanded.has(item.key)) visit(kids, level + 1, item.key);
    });
  };
  visit(tree.roots, 1, null);
  return rows;
}

/** The keys to expand so that a declaration's row is visible. */
export function ancestorsOf(diagram: ArchitectureDiagram, nodeId: string): string[] {
  const node = diagram.nodes.find((n) => n.id === nodeId);
  if (!node) return [];
  const groups = new Map(diagram.groups.map((g) => [g.id, g]));
  return chain(groups, node.group).map(groupKey);
}
