/**
 * Global search over the diagram's declarations: names (current and
 * former), qualified names, members, file paths, kinds and change states.
 * Case-insensitive substring matching with exact names first and a stable
 * order; deleted, filtered and collapsed declarations are included.
 */
import { t } from "../../i18n/en-US";
import type { ArchitectureDiagram } from "../../types/generated/ArchitectureDiagram";
import type { ChangeStatus } from "../../types/generated/ChangeStatus";
import type { DiagramGroup } from "../../types/generated/DiagramGroup";
import type { DiagramNode } from "../../types/generated/DiagramNode";
import { chain, passes, pathMatches, type DiagramFilters } from "./model";

export interface SearchResult {
  nodeId: string;
  /** The matching member, when the match is a member's name. */
  memberId: string | null;
  label: string;
  /** What tells results with the same label apart: the path, and the owner of a member. */
  detail: string;
  kind: string;
  status: ChangeStatus;
  /** Lower is better. */
  rank: number;
}

export const SEARCH_LIMIT = 100;

/** Why a result matched, best first. */
const RANK = {
  exactName: 0,
  namePrefix: 1,
  name: 2,
  qualifiedName: 3,
  formerName: 4,
  exactMember: 5,
  member: 6,
  path: 7,
  kindOrStatus: 8,
} as const;

function nameRank(name: string, query: string): number | null {
  const lower = name.toLowerCase();
  if (lower === query) return RANK.exactName;
  if (lower.startsWith(query)) return RANK.namePrefix;
  if (lower.includes(query)) return RANK.name;
  return null;
}

function includes(text: string | null | undefined, query: string): boolean {
  return !!text && text.toLowerCase().includes(query);
}

function nodeRank(node: DiagramNode, query: string): number | null {
  const own = nameRank(node.name, query);
  if (own !== null) return own;
  if (includes(node.qualifiedName, query)) return RANK.qualifiedName;
  if (includes(node.formerName, query) || includes(node.formerQualifiedName, query)) return RANK.formerName;
  if (includes(node.path, query) || includes(node.formerPath, query)) return RANK.path;
  if (node.kind.toLowerCase() === query || statusWords(node.status).includes(query)) return RANK.kindOrStatus;
  return null;
}

function statusWords(status: ChangeStatus): string[] {
  const words = [status, t.architecture.status[status].toLowerCase()];
  if (status === "relocated") words.push("renamed", "moved");
  return words;
}

export function searchDiagram(diagram: ArchitectureDiagram, text: string, limit = SEARCH_LIMIT): SearchResult[] {
  const query = text.trim().toLowerCase();
  if (!query) return [];
  const results: SearchResult[] = [];
  for (const node of diagram.nodes) {
    const rank = nodeRank(node, query);
    if (rank !== null) {
      results.push({
        nodeId: node.id,
        memberId: null,
        label: node.name,
        detail: node.path,
        kind: node.kind,
        status: node.status,
        rank,
      });
    }
    for (const member of node.members) {
      const lower = member.name.toLowerCase();
      if (!lower.includes(query)) continue;
      results.push({
        nodeId: node.id,
        memberId: member.id,
        label: `${node.name}.${member.name}`,
        detail: node.path,
        kind: member.kind,
        status: member.status,
        rank: lower === query ? RANK.exactMember : RANK.member,
      });
    }
  }
  results.sort(
    (a, b) =>
      a.rank - b.rank ||
      a.label.localeCompare(b.label) ||
      a.detail.localeCompare(b.detail) ||
      a.nodeId.localeCompare(b.nodeId) ||
      (a.memberId ?? "").localeCompare(b.memberId ?? ""),
  );
  return results.slice(0, limit);
}

/**
 * The filters to use so that a declaration is drawn, and a description of
 * each change made, or `null` when the current filters already show it.
 */
export function filtersRevealing(
  node: DiagramNode,
  filters: DiagramFilters,
  groups: ReadonlyMap<string, DiagramGroup>,
): { filters: DiagramFilters; changes: string[] } | null {
  if (passes(node, filters, groups)) return null;
  const changes: string[] = [];
  const next: DiagramFilters = { ...filters };
  if (filters.view === "changed" && node.status === "unchanged") {
    next.view = "combined";
    changes.push(t.architecture.search.switchedView(t.architecture.views.combined));
  }
  if (filters.hiddenLanguages.includes(node.language)) {
    next.hiddenLanguages = filters.hiddenLanguages.filter((l) => l !== node.language);
    changes.push(t.architecture.search.shownLanguage(t.architecture.languages[node.language]));
  }
  if (filters.hiddenStatuses.includes(node.status)) {
    next.hiddenStatuses = filters.hiddenStatuses.filter((s) => s !== node.status);
    changes.push(t.architecture.search.shownStatus(t.architecture.status[node.status]));
  }
  if (filters.scopeGroup !== null && !chain(groups, node.group).includes(filters.scopeGroup)) {
    next.scopeGroup = null;
    changes.push(t.architecture.search.clearedGroup(groups.get(filters.scopeGroup)?.label ?? filters.scopeGroup));
  }
  if (!pathMatches(node, filters.path)) {
    next.path = "";
    changes.push(t.architecture.search.clearedPath(filters.path.trim()));
  }
  return { filters: next, changes };
}

/** Groups in tree order, each with its depth, for `Go to group`. */
export function groupTree(groups: readonly DiagramGroup[]): { group: DiagramGroup; depth: number }[] {
  const children = new Map<string | null, DiagramGroup[]>();
  const ids = new Set(groups.map((g) => g.id));
  for (const group of groups) {
    const parent = group.parent && ids.has(group.parent) ? group.parent : null;
    children.set(parent, [...(children.get(parent) ?? []), group]);
  }
  const out: { group: DiagramGroup; depth: number }[] = [];
  const seen = new Set<string>();
  const visit = (parent: string | null, depth: number) => {
    const list = [...(children.get(parent) ?? [])].sort((a, b) => a.label.localeCompare(b.label) || a.id.localeCompare(b.id));
    for (const group of list) {
      if (seen.has(group.id)) continue;
      seen.add(group.id);
      out.push({ group, depth });
      visit(group.id, depth + 1);
    }
  };
  visit(null, 0);
  return out;
}
