/**
 * Typed wrappers around the backend's IPC commands. The backend validates all
 * arguments; these wrappers only give the calls precise TypeScript types.
 */
import { invoke } from "@tauri-apps/api/core";

import type { AccountsDto } from "../types/generated/AccountsDto";
import type { AppError } from "../types/generated/AppError";
import type { ArchitectureDiagram } from "../types/generated/ArchitectureDiagram";
import type { CommitChangesDto } from "../types/generated/CommitChangesDto";
import type { CommitDetailsDto } from "../types/generated/CommitDetailsDto";
import type { CompareWindowDto } from "../types/generated/CompareWindowDto";
import type { CompareWindowSummary } from "../types/generated/CompareWindowSummary";
import type { ComparisonSide } from "../types/generated/ComparisonSide";
import type { ComparisonDto } from "../types/generated/ComparisonDto";
import type { DiagnosticReport } from "../types/generated/DiagnosticReport";
import type { EditRequest } from "../types/generated/EditRequest";
import type { ExportOptions } from "../types/generated/ExportOptions";
import type { ExportOutcome } from "../types/generated/ExportOutcome";
import type { ExportPlan } from "../types/generated/ExportPlan";
import type { EditorOutcome } from "../types/generated/EditorOutcome";
import type { EnvironmentDto } from "../types/generated/EnvironmentDto";
import type { FetchResult } from "../types/generated/FetchResult";
import type { FileDiffDto } from "../types/generated/FileDiffDto";
import type { HistoryPageDto } from "../types/generated/HistoryPageDto";
import type { LegalDocument } from "../types/generated/LegalDocument";
import type { LiveStateDto } from "../types/generated/LiveStateDto";
import type { ManagedWorktree } from "../types/generated/ManagedWorktree";
import type { WorktreeUsage } from "../types/generated/WorktreeUsage";
import type { MemberRef } from "../types/generated/MemberRef";
import type { ModeChange } from "../types/generated/ModeChange";
import type { ObjectId } from "../types/generated/ObjectId";
import type { OfficialLink } from "../types/generated/OfficialLink";
import type { OpenedRepositoryDto } from "../types/generated/OpenedRepositoryDto";
import type { OpenedWorktree } from "../types/generated/OpenedWorktree";
import type { Perspective } from "../types/generated/Perspective";
import type { RecentError } from "../types/generated/RecentError";
import type { RefSnapshot } from "../types/generated/RefSnapshot";
import type { RemoteDto } from "../types/generated/RemoteDto";
import type { SavedPosition } from "../types/generated/SavedPosition";
import type { Selection } from "../types/generated/Selection";
import type { SelectionDto } from "../types/generated/SelectionDto";
import type { SignInSetup } from "../types/generated/SignInSetup";
import type { Settings } from "../types/generated/Settings";
import type { StorageInfoDto } from "../types/generated/StorageInfoDto";
import type { SwitchCheck } from "../types/generated/SwitchCheck";
import type { SwitchOutcome } from "../types/generated/SwitchOutcome";
import type { TokenAccount } from "../types/generated/TokenAccount";
import type { UpdateCheck } from "../types/generated/UpdateCheck";
import { t } from "../i18n/en-US";

/** A personal access token being saved; the token is not kept after the call. */
export interface TokenInput {
  host: string;
  repository: string;
  username: string;
  token: string;
  sessionOnly: boolean;
}

/** Normalizes any rejection into the backend's error shape. */
export function toAppError(error: unknown): AppError {
  if (typeof error === "object" && error !== null && "code" in error && "message" in error) {
    return error as AppError;
  }
  return {
    code: "INTERNAL",
    message: typeof error === "string" ? error : t.common.unexpected,
    retryable: false,
  };
}

/** Most failures remembered for the diagnostic report. */
const MAX_FAILURES = 20;
/** Outcomes that are part of normal use, not failures worth reporting. */
const EXPECTED: readonly AppError["code"][] = ["CANCELLED", "STALE_GENERATION"];
/** Recent failures in this window: the command and the code, nothing else. */
const failures: { command: string; code: AppError["code"]; at: number }[] = [];

/** Recent failures, for the diagnostic report. */
export function recentErrors(now = Date.now()): RecentError[] {
  return failures.map(({ command, code, at }) => ({
    command,
    code,
    secondsAgo: Math.max(0, Math.round((now - at) / 1000)),
  }));
}

async function call<T>(command: string, args?: Record<string, unknown>): Promise<T> {
  try {
    return await invoke<T>(command, args);
  } catch (error) {
    const failure = toAppError(error);
    if (!EXPECTED.includes(failure.code)) {
      failures.push({ command, code: failure.code, at: Date.now() });
      if (failures.length > MAX_FAILURES) failures.shift();
    }
    // Rejections carry the backend's serializable error shape by design.
    // eslint-disable-next-line @typescript-eslint/only-throw-error
    throw failure;
  }
}

export const ipc = {
  getEnvironment: (retryGit = false) => call<EnvironmentDto>("get_environment", { retryGit }),
  saveSettings: (settings: Settings) => call<Settings>("save_settings", { settings }),
  /** Checks and sets the folder for new temporary worktrees; null restores the default. */
  setWorktreeFolder: (folder: string | null) => call<Settings>("set_worktree_folder", { folder }),
  forgetRecentRepository: (path: string | null) => call<Settings>("forget_recent_repository", { path }),
  openRepository: (path: string) => call<OpenedRepositoryDto>("open_repository", { path }),
  closeRepository: (sessionId: string) => call<null>("close_repository", { sessionId }),
  refreshRefs: (sessionId: string) => call<RefSnapshot>("refresh_refs", { sessionId }),

  // Live updates (all windows).
  getLiveState: () => call<LiveStateDto>("get_live_state"),
  /** Pauses or resumes automatic updates for every window. */
  setUpdatesPaused: (paused: boolean) => call<LiveStateDto>("set_updates_paused", { paused }),
  /** Looks for changes the watcher may have missed; differences arrive as `repositoryChanged`. */
  checkRepository: (sessionId: string) => call<null>("check_repository", { sessionId }),
  getHistoryPage: (sessionId: string, offset: number, limit: number) =>
    call<HistoryPageDto>("get_history_page", { sessionId, offset, limit }),
  getCommitDetails: (sessionId: string, commitId: ObjectId) =>
    call<CommitDetailsDto>("get_commit_details", { sessionId, commitId }),
  /** What a commit changed in the architecture against its first parent. */
  getCommitChanges: (sessionId: string, commitId: ObjectId) =>
    call<CommitChangesDto>("get_commit_changes", { sessionId, commitId }),
  setSelection: (sessionId: string, selection: Selection) =>
    call<SelectionDto>("set_selection", { sessionId, selection }),
  compareSelection: (sessionId: string) => call<ComparisonDto>("compare_selection", { sessionId }),
  getFileDiff: (sessionId: string, comparisonId: number, fileId: number) =>
    call<FileDiffDto>("get_file_diff", { sessionId, comparisonId, fileId }),
  /** Opens a side of a file of the main window's comparison in the editor. */
  openInEditor: (
    sessionId: string,
    comparisonId: number,
    fileId: number,
    side: ComparisonSide,
    request: EditRequest,
    line: number | null,
  ) => call<EditorOutcome>("open_in_editor", { sessionId, comparisonId, fileId, side, request, line }),
  /** Analyzes both snapshots once per generation; see `events.architectureProgress`. */
  getArchitecture: (sessionId: string, comparisonId: number, perspective: Perspective) =>
    call<ArchitectureDiagram>("get_architecture", { sessionId, comparisonId, perspective }),
  /** Positions the user gave diagram components in the session's repository. */
  getArrangement: (sessionId: string) => call<Partial<Record<string, SavedPosition>>>("get_arrangement", { sessionId }),
  saveArrangement: (sessionId: string, positions: Partial<Record<string, SavedPosition>>) =>
    call<null>("save_arrangement", { sessionId, positions }),
  checkBranchSwitch: (sessionId: string, refName: string) =>
    call<SwitchCheck>("check_branch_switch", { sessionId, refName }),
  switchBranch: (sessionId: string, refName: string) => call<SwitchOutcome>("switch_branch", { sessionId, refName }),
  /** Configured remotes, with the reason when Myostrata refuses to fetch from one. */
  listRemotes: (sessionId: string) => call<RemoteDto[]>("list_remotes", { sessionId }),
  /** Fetches into remote-tracking refs only; stop it with `cancelFetch`. */
  fetchRemote: (sessionId: string, remote: string) => call<FetchResult>("fetch_remote", { sessionId, remote }),
  cancelFetch: () => call<null>("cancel_fetch"),

  // Accounts (main window).
  getAccounts: () => call<AccountsDto>("get_accounts"),
  saveToken: (input: TokenInput) => call<TokenAccount>("save_token", { ...input }),
  removeToken: (id: string) => call<null>("remove_token", { id }),
  /** Reads the user's Git setup for signing in; local only. */
  detectSignIn: () => call<SignInSetup>("detect_sign_in"),
  /** Signs in through Git Credential Manager in the browser; returns its accounts. */
  signInWithBrowser: (account: string | null) => call<string[]>("sign_in_with_browser", { account }),
  cancelSignIn: () => call<null>("cancel_sign_in"),
  signOutOfCredentialManager: (account: string) =>
    call<string[]>("sign_out_of_credential_manager", { account }),
  openWorktree: (sessionId: string, commit: ObjectId, label: string) =>
    call<OpenedWorktree>("open_worktree", { sessionId, commit, label }),
  listWorktrees: () => call<ManagedWorktree[]>("list_worktrees"),
  removeWorktree: (id: string) => call<ManagedWorktree>("remove_worktree", { id }),
  revealWorktree: (id: string) => call<null>("reveal_worktree", { id }),
  /** Bytes used by the disk cache of extracted models. */
  getDiskCacheUsage: () => call<number>("get_disk_cache_usage"),
  clearDiskCache: () => call<null>("clear_disk_cache"),
  getStorageInfo: () => call<StorageInfoDto>("get_storage_info"),
  /** Closes comparison windows, ends the session and removes unchanged worktrees; returns those kept. */
  prepareQuit: () => call<ManagedWorktree[]>("prepare_quit"),
  quit: () => call<null>("quit"),
  /** The worktrees as last checked and the space their folders take. */
  getWorktreeUsage: () => call<WorktreeUsage>("get_worktree_usage"),
  getLegalText: (document: LegalDocument) => call<string>("get_legal_text", { document }),
  openOfficialLink: (link: OfficialLink) => call<null>("open_official_link", { link }),
  /** Asks GitHub for the newest release; only on request or when the setting allows it. */
  checkForUpdates: () => call<UpdateCheck>("check_for_updates"),
  getDiagnosticReport: (errors: RecentError[]) => call<DiagnosticReport>("get_diagnostic_report", { errors }),
  planExport: (svg: string, options: ExportOptions) => call<ExportPlan>("plan_export", { svg, options }),
  /** A PNG of the export as it will render, at most 1600 pixels a side. */
  previewExport: (svg: string) => call<ArrayBuffer>("preview_export", { svg }),
  saveExport: (svg: string, options: ExportOptions, suggestedName: string) =>
    call<ExportOutcome>("save_export", { svg, options, suggestedName }),
  cancelExport: () => call<null>("cancel_export"),

  // Comparison windows (main window side).
  openFileComparison: (sessionId: string, comparisonId: number, fileId: number) =>
    call<string>("open_file_comparison", { sessionId, comparisonId, fileId }),
  openSymbolComparison: (
    sessionId: string,
    comparisonId: number,
    base: string | null,
    target: string | null,
    member: MemberRef | null,
  ) => call<string>("open_symbol_comparison", { sessionId, comparisonId, base, target, member }),
  listCompareWindows: () => call<CompareWindowSummary[]>("list_compare_windows"),
  focusCompareWindow: (label: string) => call<null>("focus_compare_window", { label }),
  closeCompareWindows: (label: string | null) => call<null>("close_compare_windows", { label }),

  // Comparison windows (called from inside the window; it is identified by its label).
  compareWindowState: () => call<CompareWindowDto>("compare_window_state"),
  compareWindowRefresh: () => call<CompareWindowDto>("compare_window_refresh"),
  compareWindowSetMode: (change: ModeChange) => call<CompareWindowDto>("compare_window_set_mode", { change }),
  compareWindowSetSelection: (selection: Selection) =>
    call<CompareWindowDto>("compare_window_set_selection", { selection }),
  compareWindowRefs: () => call<RefSnapshot>("compare_window_refs"),
  compareWindowFile: (index: number) => call<FileDiffDto>("compare_window_file", { index }),
  /** Opens a side of this window's file (or of its symbol view's file `index`) in the editor. */
  compareWindowOpenInEditor: (side: ComparisonSide, request: EditRequest, line: number | null, index: number | null) =>
    call<EditorOutcome>("compare_window_open_in_editor", { side, request, line, index }),
};

/** Events sent by the backend (to every window unless noted). */
export const events = {
  settingsChanged: "settings-changed",
  mainComparisonChanged: "main-comparison-changed",
  /** To the window that requested an architecture (`ArchitectureProgressEvent`). */
  architectureProgress: "architecture-progress",
  /** To every window (`RepositoryChangedEvent`). */
  repositoryChanged: "repository-changed",
  /** To every window (`LiveStateDto`). */
  liveStateChanged: "live-state-changed",
  /** To the main window while an export renders (`ExportProgress`). */
  exportProgress: "export-progress",
  /** To the main window when the user quits: end the work, then call `quit`. */
  quitRequested: "quit-requested",
} as const;

export function isAppError(value: unknown): value is AppError {
  return typeof value === "object" && value !== null && "code" in value && "message" in value;
}
