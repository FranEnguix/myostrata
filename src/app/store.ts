/**
 * Main-window state. The backend owns comparison semantics; this store keeps
 * what is displayed and sequences requests so that an older response can never
 * replace a newer one.
 */
import { ask } from "@tauri-apps/plugin-dialog";
import { create } from "zustand";

import { useArchitectureStore } from "../features/architecture/store";
import { useCommitChanges } from "../features/git-history/commitChanges";
import { t } from "../i18n/en-US";
import { ipc } from "../services/ipc";
import { selectionAffected } from "../services/live";
import type { AppError } from "../types/generated/AppError";
import type { ComparisonDto } from "../types/generated/ComparisonDto";
import type { Endpoint } from "../types/generated/Endpoint";
import type { EnvironmentDto } from "../types/generated/EnvironmentDto";
import type { HistoryRowDto } from "../types/generated/HistoryRowDto";
import type { LiveStateDto } from "../types/generated/LiveStateDto";
import type { RefSnapshot } from "../types/generated/RefSnapshot";
import type { RepositoryChangedEvent } from "../types/generated/RepositoryChangedEvent";
import type { RepositorySummary } from "../types/generated/RepositorySummary";
import type { Selection } from "../types/generated/Selection";
import type { SelectionDto } from "../types/generated/SelectionDto";
import type { Settings } from "../types/generated/Settings";
import { applyTheme } from "./theme";

export const HISTORY_PAGE_SIZE = 200;

export type CenterView = "architecture" | "files";
/** Sections of the Settings dialog. */
export type SettingsSection =
  | "appearance"
  | "git"
  | "accounts"
  | "architecture"
  | "codeComparison"
  | "worktrees"
  | "performance"
  | "privacy"
  | "about";

export type ComparisonState =
  | { status: "idle" }
  | { status: "loading"; previous: ComparisonDto | null }
  | { status: "ready"; result: ComparisonDto }
  | { status: "error"; error: AppError; previous: ComparisonDto | null };

export interface SessionInfo {
  id: string;
  repository: RepositorySummary;
  refs: RefSnapshot;
}

/** The outcome of fetches made in this session, for the toolbar. */
export interface FetchStatus {
  /** When a fetch last succeeded, in milliseconds since the epoch. */
  succeededAt: number | null;
  /** The remote of the last attempt, when it failed. */
  failedRemote: string | null;
}

export interface HistoryState {
  total: number | null;
  rows: Map<number, HistoryRowDto>;
  loadingOffsets: Set<number>;
  error: AppError | null;
}

interface MainState {
  environment: EnvironmentDto | null;
  fatalError: AppError | null;
  settings: Settings | null;
  notice: string | null;
  fetchStatus: FetchStatus;
  /** Records a finished fetch; a stopped fetch is not recorded. */
  recordFetch: (remote: string, succeeded: boolean) => void;
  openError: AppError | null;
  opening: boolean;
  session: SessionInfo | null;
  selection: SelectionDto | null;
  comparison: ComparisonState;
  view: CenterView;
  history: HistoryState;
  selectedFileId: number | null;
  /** Automatic updates: paused, pending changes, how changes are noticed. */
  live: LiveStateDto | null;
  /** The open section of the Settings dialog; none when it is closed. */
  settingsSection: SettingsSection | null;

  init: (retryGit?: boolean) => Promise<void>;
  updateSettings: (patch: Partial<Settings>) => Promise<void>;
  openRepository: (path: string) => Promise<void>;
  closeRepository: () => Promise<void>;
  forgetRecent: (path: string | null) => Promise<void>;
  selectA: (endpoint: Endpoint) => Promise<void>;
  selectB: (endpoint: Endpoint) => Promise<void>;
  swap: () => Promise<void>;
  resetSelection: () => Promise<void>;
  refresh: () => Promise<void>;
  loadHistory: (offset: number) => Promise<void>;
  setView: (view: CenterView) => void;
  selectFile: (fileId: number | null) => void;
  dismissNotice: () => void;
  openSettings: (section?: SettingsSection) => void;
  closeSettings: () => void;
  setLive: (live: LiveStateDto) => void;
  setUpdatesPaused: (paused: boolean) => Promise<void>;
  /** Reconciles with a change in the repository, if it affects what is shown. */
  repositoryChanged: (event: RepositoryChangedEvent) => Promise<void>;
}

const emptyHistory = (): HistoryState => ({
  total: null,
  rows: new Map(),
  loadingOffsets: new Set(),
  error: null,
});

let compareRequest = 0;
/** One automatic refresh at a time; changes meanwhile cause one more. */
const automatic = { running: false, again: false };

export const useMainStore = create<MainState>((set, get) => {
  async function applySelection(selection: Selection): Promise<void> {
    const session = get().session;
    if (!session) return;
    const dto = await ipc.setSelection(session.id, selection);
    if (get().session?.id !== session.id) return;
    set({ selection: dto });
    await get().refresh();
  }

  return {
    environment: null,
    fatalError: null,
    settings: null,
    notice: null,
    fetchStatus: { succeededAt: null, failedRemote: null },
    openError: null,
    opening: false,
    session: null,
    selection: null,
    comparison: { status: "idle" },
    view: "architecture",
    history: emptyHistory(),
    selectedFileId: null,
    live: null,
    settingsSection: null,

    async init(retryGit = false) {
      try {
        const environment = await ipc.getEnvironment(retryGit);
        applyTheme(environment.settings.theme, environment.settings.uiScale, environment.settings.codeFontSize);
        set({
          environment,
          settings: environment.settings,
          notice: environment.settingsNotice ?? null,
          fatalError: null,
        });
        if (environment.settings.updateChecks && !retryGit) {
          // Opt-in: a newer release is announced once; failures stay silent.
          ipc.checkForUpdates().then(
            (check) => {
              if (check.newer && check.latest && !get().notice) set({ notice: t.about.available(check.latest) });
            },
            () => undefined,
          );
        }
      } catch (error) {
        set({ fatalError: error as AppError });
      }
    },

    async updateSettings(patch) {
      const current = get().settings;
      if (!current) return;
      const next = { ...current, ...patch };
      set({ settings: next });
      applyTheme(next.theme, next.uiScale, next.codeFontSize);
      try {
        set({ settings: await ipc.saveSettings(next) });
      } catch (error) {
        set({ notice: (error as AppError).message });
      }
    },

    async openRepository(path) {
      if (get().session && !(await confirmCloseCompareWindows())) return;
      set({ opening: true, openError: null });
      try {
        const opened = await ipc.openRepository(path);
        compareRequest += 1;
        useArchitectureStore.getState().reset();
        useCommitChanges.getState().reset();
        set({
          fetchStatus: { succeededAt: null, failedRemote: null },
          session: { id: opened.sessionId, repository: opened.repository, refs: opened.refs },
          selection: opened.selection,
          comparison: { status: "idle" },
          history: emptyHistory(),
          selectedFileId: null,
          opening: false,
        });
        const environment = await ipc.getEnvironment(false);
        set({ settings: environment.settings });
        await Promise.all([get().refresh(), get().loadHistory(0)]);
      } catch (error) {
        set({ opening: false, openError: error as AppError });
      }
    },

    recordFetch(remote, succeeded) {
      set((s) => ({
        fetchStatus: succeeded
          ? { succeededAt: Date.now(), failedRemote: null }
          : { succeededAt: s.fetchStatus.succeededAt, failedRemote: remote },
      }));
    },

    async closeRepository() {
      const session = get().session;
      if (session && !(await confirmCloseCompareWindows())) return;
      compareRequest += 1;
      useArchitectureStore.getState().reset();
      useCommitChanges.getState().reset();
      set({
        session: null,
        selection: null,
        comparison: { status: "idle" },
        history: emptyHistory(),
        selectedFileId: null,
      });
      if (session) {
        await ipc.closeRepository(session.id).catch(() => undefined);
      }
    },

    async forgetRecent(path) {
      try {
        set({ settings: await ipc.forgetRecentRepository(path) });
      } catch (error) {
        set({ notice: (error as AppError).message });
      }
    },

    async selectA(endpoint) {
      const current = get().selection;
      if (!current) return;
      await applySelection({ a: endpoint, b: current.selection.b });
    },

    async selectB(endpoint) {
      const current = get().selection;
      if (!current) return;
      await applySelection({ a: current.selection.a, b: endpoint });
    },

    async swap() {
      const current = get().selection;
      if (!current) return;
      // Inverting assigns the reversed *effective* pair (backend semantics).
      await applySelection({ a: current.effective.target, b: current.effective.base });
    },

    async resetSelection() {
      await applySelection({ a: { kind: "head" }, b: { kind: "workingTree" } });
    },

    async refresh() {
      const session = get().session;
      if (!session) return;
      const request = ++compareRequest;
      const previous = currentResult(get().comparison);
      set({ comparison: { status: "loading", previous } });
      try {
        const result = await ipc.compareSelection(session.id);
        if (request !== compareRequest || get().session?.id !== session.id) return;
        const refs = await ipc.refreshRefs(session.id).catch(() => session.refs);
        set({
          comparison: { status: "ready", result },
          session: { ...session, refs },
        });
        // A new ref set can change the reachable history.
        if (JSON.stringify(refs) !== JSON.stringify(session.refs)) {
          set({ history: emptyHistory() });
          await get().loadHistory(0);
        }
      } catch (error) {
        const appError = error as AppError;
        if (request !== compareRequest || appError.code === "STALE_GENERATION") return;
        set({ comparison: { status: "error", error: appError, previous } });
      }
    },

    async loadHistory(offset) {
      const session = get().session;
      if (!session) return;
      const history = get().history;
      const pageOffset = Math.floor(offset / HISTORY_PAGE_SIZE) * HISTORY_PAGE_SIZE;
      if (history.loadingOffsets.has(pageOffset) || history.rows.has(pageOffset)) return;
      if (history.total !== null && pageOffset >= history.total) return;
      set({ history: { ...history, loadingOffsets: new Set(history.loadingOffsets).add(pageOffset) } });
      try {
        const page = await ipc.getHistoryPage(session.id, pageOffset, HISTORY_PAGE_SIZE);
        if (get().session?.id !== session.id) return;
        const current = get().history;
        const rows = new Map(current.rows);
        page.rows.forEach((row, index) => rows.set(page.offset + index, row));
        const loading = new Set(current.loadingOffsets);
        loading.delete(pageOffset);
        set({ history: { total: page.total, rows, loadingOffsets: loading, error: null } });
      } catch (error) {
        const current = get().history;
        const loading = new Set(current.loadingOffsets);
        loading.delete(pageOffset);
        set({ history: { ...current, loadingOffsets: loading, error: error as AppError } });
      }
    },

    setView(view) {
      set({ view });
    },

    selectFile(fileId) {
      set({ selectedFileId: fileId });
    },

    dismissNotice() {
      set({ notice: null });
    },

    openSettings(section = "appearance") {
      set({ settingsSection: section });
    },

    closeSettings() {
      set({ settingsSection: null });
    },

    setLive(live) {
      set({ live });
    },

    async setUpdatesPaused(paused) {
      try {
        set({ live: await ipc.setUpdatesPaused(paused) });
      } catch (error) {
        set({ notice: (error as AppError).message });
      }
    },

    async repositoryChanged(event) {
      const { session, selection, live } = get();
      if (!session || event.sessionId !== session.id || live?.paused) return;
      if (selection && selectionAffected(selection.selection, event.changes)) {
        // A refresh already running is not interrupted: it finishes, then
        // one more covers everything that changed meanwhile.
        if (automatic.running) {
          automatic.again = true;
          return;
        }
        automatic.running = true;
        try {
          do {
            automatic.again = false;
            await get().refresh();
          } while (automatic.again && !get().live?.paused && get().session?.id === session.id);
        } finally {
          automatic.running = false;
        }
      } else if (event.changes.refs || event.changes.rescan) {
        // Branches and tags in the lists and history, without a new comparison.
        const refs = await ipc.refreshRefs(session.id).catch(() => null);
        const current = get().session;
        if (!refs || current?.id !== session.id || JSON.stringify(refs) === JSON.stringify(current.refs)) return;
        set({ session: { ...current, refs }, history: emptyHistory() });
        await get().loadHistory(0);
      }
    },
  };
});

/**
 * Asks before a repository switch or close closes comparison windows (and so
 * drops their frozen views). Returns whether the caller may proceed.
 */
async function confirmCloseCompareWindows(): Promise<boolean> {
  const windows = await ipc.listCompareWindows().catch(() => []);
  if (windows.length === 0) return true;
  return ask(t.compare.confirmClose(windows.length), { title: t.app.name, kind: "warning" });
}

export function currentResult(state: ComparisonState): ComparisonDto | null {
  switch (state.status) {
    case "ready":
      return state.result;
    case "loading":
    case "error":
      return state.previous;
    case "idle":
      return null;
  }
}

/** Canonical endpoint identity, mirroring the backend's equality. */
export function endpointKey(endpoint: Endpoint): string {
  switch (endpoint.kind) {
    case "commit":
      return `commit:${endpoint.id}`;
    case "localBranch":
    case "remoteBranch":
    case "tag":
      return `${endpoint.kind}:${endpoint.refName}`;
    default:
      return endpoint.kind;
  }
}

export function sameEndpoint(a: Endpoint, b: Endpoint): boolean {
  return endpointKey(a) === endpointKey(b);
}
