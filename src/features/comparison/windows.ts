/**
 * Main-window helpers for native comparison windows. The backend owns window
 * creation, geometry and lifecycle; these wrappers only report failures.
 */
import { useMainStore } from "../../app/store";
import { t } from "../../i18n/en-US";
import { ipc } from "../../services/ipc";
import type { AppError } from "../../types/generated/AppError";
import type { MemberRef } from "../../types/generated/MemberRef";

export async function openFileComparison(sessionId: string, comparisonId: number, fileId: number): Promise<void> {
  try {
    await ipc.openFileComparison(sessionId, comparisonId, fileId);
  } catch (error) {
    useMainStore.setState({ notice: (error as AppError).message || t.compare.openFailed });
  }
}

/** Opens the source comparison of one declaration, or of one of its members. */
export async function openSymbolComparison(
  sessionId: string,
  comparisonId: number,
  base: string | null,
  target: string | null,
  member: MemberRef | null = null,
): Promise<void> {
  try {
    await ipc.openSymbolComparison(sessionId, comparisonId, base, target, member);
  } catch (error) {
    useMainStore.setState({ notice: (error as AppError).message || t.compare.openFailed });
  }
}
