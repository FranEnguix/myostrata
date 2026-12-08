/**
 * Opens source comparison windows for what the diagram shows: a declaration
 * or one of its members, always in the generation that is on screen.
 */
import { useMainStore } from "../../app/store";
import { t } from "../../i18n/en-US";
import type { DiagramExternal } from "../../types/generated/DiagramExternal";
import { openSymbolComparison } from "../comparison/windows";
import { useArchitectureStore } from "./store";

/** A member row of a declaration; deleted members carry A's identifier. */
export interface MemberChoice {
  id: string;
  deleted: boolean;
}

export function compareNode(nodeId: string, member: MemberChoice | null = null): void {
  const { sessionId, shownComparisonId, shown } = useArchitectureStore.getState();
  const node = shown?.nodes.find((n) => n.id === nodeId);
  if (!sessionId || shownComparisonId === null || !node) return;
  // Diagram members carry B's identifier when present in B.
  const ref = member ? { id: member.id, inTarget: !member.deleted && node.target != null } : null;
  void openSymbolComparison(sessionId, shownComparisonId, node.base ?? null, node.target ?? null, ref);
}

/** Externals have no source in the repository: say so instead of opening anything. */
export function explainExternal(external: DiagramExternal): void {
  const name = external.path.join(external.language === "rust" ? "::" : ".") || external.library;
  useMainStore.setState({ notice: t.compare.noSourceExternal(name) });
}
