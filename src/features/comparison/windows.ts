/**
 * Main-window helpers for native comparison windows. The backend owns window
 * creation, geometry and lifecycle; these wrappers only report failures.
 */
import { useMainStore } from "../../app/store";
import { t } from "../../i18n/en-US";
import { ipc } from "../../services/ipc";
import type { AppError } from "../../types/generated/AppError";

export async function openFileComparison(sessionId: string, comparisonId: number, fileId: number): Promise<void> {
  try {
    await ipc.openFileComparison(sessionId, comparisonId, fileId);
  } catch (error) {
    useMainStore.setState({ notice: (error as AppError).message || t.compare.openFailed });
  }
}
