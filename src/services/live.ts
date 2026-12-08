/**
 * Which live updates matter to a consumer: a change in the repository can
 * alter what some endpoints resolve to and never what a commit is.
 */
import type { ChangeSet } from "../types/generated/ChangeSet";
import type { Endpoint } from "../types/generated/Endpoint";
import type { Selection } from "../types/generated/Selection";

/** Whether a change can alter what an endpoint resolves to. */
export function endpointAffected(endpoint: Endpoint, changes: ChangeSet): boolean {
  switch (endpoint.kind) {
    case "commit":
      // A commit never changes.
      return false;
    case "workingTree":
      // Which files are tracked comes from the index.
      return changes.rescan || changes.worktree || changes.index;
    case "index":
      return changes.rescan || changes.index;
    case "head":
    case "localBranch":
    case "remoteBranch":
    case "tag":
      return changes.rescan || changes.refs;
  }
}

/** Whether a change can alter either side of a requested pair. */
export function selectionAffected(selection: Selection, changes: ChangeSet): boolean {
  return endpointAffected(selection.a, changes) || endpointAffected(selection.b, changes);
}
