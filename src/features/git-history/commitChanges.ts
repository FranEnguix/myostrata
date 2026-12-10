/**
 * What each commit changed in the architecture, asked for when its history
 * row is hovered or focused, and the commit the diagram highlights. The
 * highlight is transient: it never changes A, B, the pin or the focus.
 */
import { create } from "zustand";

import { ipc, toAppError } from "../../services/ipc";
import type { AppError } from "../../types/generated/AppError";
import type { ArchitectureDiagram } from "../../types/generated/ArchitectureDiagram";
import type { CommitChangesDto } from "../../types/generated/CommitChangesDto";
import type { CommitComponentDto } from "../../types/generated/CommitComponentDto";

/** Commits whose changes are kept; the oldest are forgotten first. */
const KEPT = 500;

export type CommitChangesEntry =
  { status: "loading" } | { status: "ready"; changes: CommitChangesDto } | { status: "error"; error: AppError };

interface CommitChangesState {
  sessionId: string | null;
  entries: ReadonlyMap<string, CommitChangesEntry>;
  /** The commit whose row is hovered or focused. */
  hovered: string | null;
  /** Asks for a commit's changes unless they are known or on their way. */
  request: (sessionId: string, commit: string) => void;
  hover: (commit: string | null) => void;
  reset: () => void;
}

export const useCommitChanges = create<CommitChangesState>()((set, get) => {
  const put = (sessionId: string, commit: string, entry: CommitChangesEntry) => {
    if (get().sessionId !== sessionId) return;
    const entries = new Map(get().entries);
    entries.delete(commit);
    entries.set(commit, entry);
    while (entries.size > KEPT) {
      const oldest = entries.keys().next().value;
      if (oldest === undefined) break;
      entries.delete(oldest);
    }
    set({ entries });
  };
  return {
    sessionId: null,
    entries: new Map(),
    hovered: null,
    request(sessionId, commit) {
      if (get().sessionId !== sessionId) set({ sessionId, entries: new Map(), hovered: null });
      const known = get().entries.get(commit);
      if (known && known.status !== "error") return;
      put(sessionId, commit, { status: "loading" });
      ipc.getCommitChanges(sessionId, commit).then(
        (changes) => put(sessionId, commit, { status: "ready", changes }),
        (error: unknown) => put(sessionId, commit, { status: "error", error: toAppError(error) }),
      );
    },
    hover(commit) {
      if (get().hovered !== commit) set({ hovered: commit });
    },
    reset() {
      set({ sessionId: null, entries: new Map(), hovered: null });
    },
  };
});

/** The changes of the hovered commit, once known. */
export function hoveredChanges(state: Pick<CommitChangesState, "entries" | "hovered">): CommitChangesDto | null {
  if (state.hovered === null) return null;
  const entry = state.entries.get(state.hovered);
  return entry?.status === "ready" && !entry.changes.unavailable ? entry.changes : null;
}

/**
 * The diagram nodes standing for a commit's changed declarations, matched by
 * identity (a declaration keeps its identifier while its file and name stay
 * the same), and the declarations the diagram does not have.
 */
export function matchDiagram(
  diagram: ArchitectureDiagram | null,
  changes: CommitChangesDto,
): { nodes: ReadonlySet<string>; unmatched: CommitComponentDto[] } {
  const byId = new Map<string, string>();
  for (const node of diagram?.nodes ?? []) {
    byId.set(node.id, node.id);
    if (node.base) byId.set(node.base, node.id);
    if (node.target) byId.set(node.target, node.id);
  }
  const nodes = new Set<string>();
  const unmatched: CommitComponentDto[] = [];
  for (const component of changes.components) {
    const found = [component.target, component.base, component.id]
      .map((id) => (id ? byId.get(id) : undefined))
      .find((id) => id !== undefined);
    if (found) nodes.add(found);
    else unmatched.push(component);
  }
  return { nodes, unmatched };
}
