import { listen } from "@tauri-apps/api/event";
import { useEffect, useState } from "react";

import { SidePanel } from "../components/SidePanel";
import { ArchitectureDetails } from "../features/architecture/ArchitectureDetails";
import { AnalysisProgressText, ArchitectureView } from "../features/architecture/ArchitectureView";
import { SEARCH_INPUT_ID } from "../features/architecture/SearchBox";
import { listenForArchitectureProgress, useArchitectureStore } from "../features/architecture/store";
import { ChangedFilesView } from "../features/comparison/ChangedFilesView";
import { ComparisonDetails } from "../features/comparison/ComparisonDetails";
import { CompareWindowsMenu } from "../features/comparison/CompareWindowsMenu";
import { HistoryPanel } from "../features/git-history/HistoryPanel";
import { pickAndOpenRepository } from "../features/repository/WelcomeScreen";
import { FetchDialog } from "../features/remotes/FetchDialog";
import { WorktreesDialog } from "../features/worktrees/WorktreesDialog";
import { t } from "../i18n/en-US";
import { formatTime } from "../i18n/format";
import { events, ipc } from "../services/ipc";
import type { LiveStateDto } from "../types/generated/LiveStateDto";
import type { RepositoryChangedEvent } from "../types/generated/RepositoryChangedEvent";
import type { EndpointLabel } from "../types/generated/EndpointLabel";
import { currentResult, useMainStore } from "./store";

/** Header text for one side of the effective comparison. */
export function EndpointTitle({ label, marker }: { label: EndpointLabel; marker: "A" | "B" }) {
  const local = label.endpoint.kind === "workingTree" || label.endpoint.kind === "index";
  return (
    <span className="endpoint-title">
      <span className={`ab-marker ab-${marker.toLowerCase()}`} aria-hidden="true">
        {marker}
      </span>
      <span className="endpoint-name">{label.unborn ? t.endpoints.noCommits : label.title}</span>
      {label.commit && label.title !== label.commit.slice(0, 7) ? (
        <code className="short-hash">{label.commit.slice(0, 7)}</code>
      ) : null}
      {local ? <span className="muted small">{formatTime(label.capturedAtMs)}</span> : null}
    </span>
  );
}

export function Workspace() {
  const session = useMainStore((s) => s.session);
  const settings = useMainStore((s) => s.settings);
  const updateSettings = useMainStore((s) => s.updateSettings);
  const comparison = useMainStore((s) => s.comparison);
  const view = useMainStore((s) => s.view);
  const setView = useMainStore((s) => s.setView);
  const swap = useMainStore((s) => s.swap);
  const resetSelection = useMainStore((s) => s.resetSelection);
  const refresh = useMainStore((s) => s.refresh);
  const closeRepository = useMainStore((s) => s.closeRepository);
  const notice = useMainStore((s) => s.notice);
  const dismissNotice = useMainStore((s) => s.dismissNotice);
  const architecture = useArchitectureStore((s) => s.load);
  const live = useMainStore((s) => s.live);
  const setUpdatesPaused = useMainStore((s) => s.setUpdatesPaused);
  const sessionId = session?.id ?? null;

  // Live updates: what changed, and whether updates are paused.
  useEffect(() => {
    const { repositoryChanged, setLive } = useMainStore.getState();
    const pending = [
      listen<RepositoryChangedEvent>(events.repositoryChanged, (event) => void repositoryChanged(event.payload)),
      listen<LiveStateDto>(events.liveStateChanged, (event) => setLive(event.payload)),
    ];
    ipc.getLiveState().then(setLive, () => undefined);
    return () => {
      for (const unlisten of pending) void unlisten.then((stop) => stop(), () => undefined);
    };
  }, []);

  // Coming back to the window, look for changes notifications may have missed.
  useEffect(() => {
    if (sessionId === null) return;
    let last = 0;
    const onFocus = () => {
      const now = Date.now();
      if (now - last < 2000 || useMainStore.getState().live?.paused) return;
      last = now;
      ipc.checkRepository(sessionId).catch(() => undefined);
    };
    window.addEventListener("focus", onFocus);
    return () => window.removeEventListener("focus", onFocus);
  }, [sessionId]);

  useEffect(() => {
    let stop: (() => void) | null = null;
    let active = true;
    listenForArchitectureProgress().then(
      (unlisten) => {
        if (active) stop = unlisten;
        else unlisten();
      },
      () => undefined,
    );
    return () => {
      active = false;
      stop?.();
    };
  }, []);

  const panels = settings?.panels;
  const [leftWidth, setLeftWidth] = useState(panels?.leftWidth ?? 300);
  const [rightWidth, setRightWidth] = useState(panels?.rightWidth ?? 380);
  const [worktreesOpen, setWorktreesOpen] = useState(false);
  const [fetchOpen, setFetchOpen] = useState(false);
  const openSettings = useMainStore((s) => s.openSettings);

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      const mod = event.ctrlKey || event.metaKey;
      if (!mod) return;
      if (event.key.toLowerCase() === "r" && !event.shiftKey) {
        event.preventDefault();
        void refresh();
      } else if (event.key.toLowerCase() === "s" && event.shiftKey) {
        event.preventDefault();
        void swap();
      } else if (event.key.toLowerCase() === "o" && !event.shiftKey) {
        event.preventDefault();
        void pickAndOpenRepository();
      } else if (event.key.toLowerCase() === "k" && !event.shiftKey) {
        event.preventDefault();
        setView("architecture");
        // The search box exists once the Architecture view has rendered.
        requestAnimationFrame(() => document.getElementById(SEARCH_INPUT_ID)?.focus());
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [refresh, swap, setView]);

  if (!session || !settings || !panels) return null;
  const result = currentResult(comparison);
  const loading = comparison.status === "loading";
  const savePanels = (patch: Partial<typeof panels>) => void updateSettings({ panels: { ...panels, ...patch } });

  return (
    <div className="workspace">
      <header className="toolbar" role="toolbar" aria-label={t.workspace.toolbar}>
        <button type="button" onClick={() => void pickAndOpenRepository()} title={t.common.shortcut(t.workspace.openRepository, "Ctrl+O")}>
          {session.repository.displayName}
        </button>
        <div className="toolbar-comparison" aria-live="polite">
          {result ? (
            <>
              <EndpointTitle label={result.base} marker="A" />
              <span aria-hidden="true">→</span>
              <EndpointTitle label={result.target} marker="B" />
              {result.effective.samePoint ? <span className="hint">{t.endpoints.sameDescription}</span> : null}
            </>
          ) : (
            <span className="muted">{loading ? t.comparison.comparing : ""}</span>
          )}
          {loading && result ? <span className="badge stale">{t.comparison.comparing}</span> : null}
        </div>
        <button type="button" onClick={() => void swap()} title={t.common.shortcut(t.comparison.swap, "Ctrl+Shift+S")}>
          ⇄ <span className="visually-hidden">{t.comparison.swap}</span>
        </button>
        <button type="button" onClick={() => void resetSelection()} title={t.comparison.reset}>
          {t.comparison.reset}
        </button>
        <button type="button" onClick={() => void refresh()} title={t.common.shortcut(t.comparison.refresh, "Ctrl+R")}>
          ↻ <span className="visually-hidden">{t.comparison.refresh}</span>
        </button>
        <button
          type="button"
          aria-pressed={live?.paused ?? false}
          disabled={!live}
          onClick={() => void setUpdatesPaused(!live?.paused)}
          title={t.status.pauseHint}
        >
          {live?.paused ? t.status.resume : t.status.pause}
        </button>
        <div className="toolbar-spacer" />
        <div className="segmented" role="tablist" aria-label={t.workspace.centralView}>
          {(["architecture", "files"] as const).map((v) => (
            <button
              key={v}
              type="button"
              role="tab"
              aria-selected={view === v}
              className={view === v ? "active" : ""}
              onClick={() => setView(v)}
            >
              {v === "architecture" ? t.views.architecture : t.views.changedFiles}
            </button>
          ))}
        </div>
        <CompareWindowsMenu />
        <button type="button" onClick={() => setFetchOpen(true)} title={t.fetch.toolbarHint}>
          {t.fetch.toolbar}
        </button>
        <FetchStatusText />
        <button type="button" onClick={() => setWorktreesOpen(true)} title={t.worktrees.toolbarHint}>
          {t.worktrees.toolbar}
        </button>
        <select
          aria-label={t.appearance.theme}
          value={settings.theme}
          onChange={(e) => void updateSettings({ theme: e.target.value as typeof settings.theme })}
        >
          <option value="system">{t.appearance.themeShort.system}</option>
          <option value="light">{t.appearance.themeShort.light}</option>
          <option value="dark">{t.appearance.themeShort.dark}</option>
        </select>
        <button type="button" onClick={() => openSettings()} title={t.settings.openHint}>
          {t.settings.open}
        </button>
        <button type="button" onClick={() => void closeRepository()}>
          {t.common.close}
        </button>
      </header>

      <div className="workspace-body">
        <SidePanel
          side="left"
          title={t.history.title}
          width={leftWidth}
          collapsed={panels.leftCollapsed}
          minWidth={200}
          maxWidth={700}
          onResize={setLeftWidth}
          onResizeEnd={(w) => savePanels({ leftWidth: w })}
          onToggle={() => savePanels({ leftCollapsed: !panels.leftCollapsed })}
        >
          <HistoryPanel />
        </SidePanel>

        <main className="center" aria-label={view === "files" ? t.views.changedFiles : t.views.architecture}>
          {notice ? (
            <div className="banner info" role="status">
              <span>{notice}</span>
              <button type="button" onClick={dismissNotice}>
                {t.common.close}
              </button>
            </div>
          ) : null}
          {comparison.status === "error" ? (
            <div className="banner error" role="alert">
              <span>{comparison.error.message}</span>
              <button type="button" onClick={() => void refresh()}>
                {t.common.retry}
              </button>
            </div>
          ) : null}
          {result && !result.complete ? (
            <div className="banner warning" role="status">
              <strong>{t.comparison.incomplete}.</strong> {t.comparison.incompleteHint}
            </div>
          ) : null}
          {view === "files" ? <ChangedFilesView /> : <ArchitectureView />}
        </main>

        <SidePanel
          side="right"
          title={t.details.title}
          width={rightWidth}
          collapsed={panels.rightCollapsed}
          minWidth={240}
          maxWidth={Math.max(260, Math.floor(window.innerWidth * 0.42))}
          onResize={setRightWidth}
          onResizeEnd={(w) => savePanels({ rightWidth: w })}
          onToggle={() => savePanels({ rightCollapsed: !panels.rightCollapsed })}
        >
          {view === "architecture" ? <ArchitectureDetails /> : <ComparisonDetails />}
        </SidePanel>
      </div>

      <footer className="status-bar" aria-live="polite">
        {architecture.status === "loading" && !loading ? (
          <AnalysisProgressText load={architecture} />
        ) : (
          <span>{loading ? t.comparison.comparing : t.status.ready}</span>
        )}
        <span>{session.repository.displayName}</span>
        <span>{headLabel(session.refs.head)}</span>
        {result ? (
          <span>
            {result.totals.changedFiles} files · +{result.totals.addedLines} −{result.totals.removedLines}
          </span>
        ) : null}
        {architecture.status === "ready" ? (
          <span>{t.architecture.components(architecture.diagram.nodes.length)}</span>
        ) : null}
        <span className="status-spacer" />
        <LiveStatus live={live} />
      </footer>
      {worktreesOpen ? <WorktreesDialog onClose={() => setWorktreesOpen(false)} /> : null}
      {fetchOpen ? <FetchDialog onClose={() => setFetchOpen(false)} /> : null}
    </div>
  );
}

/** Whether the window follows the repository, and how. */
/** When a fetch last succeeded in this session, or that the last one failed. */
function FetchStatusText() {
  const status = useMainStore((s) => s.fetchStatus);
  if (status.failedRemote !== null) {
    return (
      <span className="fetch-status failed small" role="status" title={t.fetch.lastHint}>
        {t.fetch.lastFailed(status.failedRemote)}
      </span>
    );
  }
  if (status.succeededAt === null) return null;
  return (
    <span className="fetch-status muted small" role="status" title={t.fetch.lastHint}>
      {t.fetch.lastSucceeded(formatTime(status.succeededAt))}
    </span>
  );
}

function LiveStatus({ live }: { live: LiveStateDto | null }) {
  if (!live) return null;
  if (live.paused) {
    return (
      <span className="live-status paused">
        {t.status.paused}
        {live.pending ? ` · ${t.status.pending}` : ""}
      </span>
    );
  }
  return (
    <span className="live-status" title={live.mode === "polling" ? t.status.pollingHint : undefined}>
      <span aria-hidden="true">●</span> {t.status.live}
      {live.mode === "polling" ? ` · ${t.status.polling}` : ""}
    </span>
  );
}

function headLabel(head: { state: "branch"; refName: string } | { state: "detached"; commit: string }): string {
  if (head.state === "detached") return t.workspace.detachedAt(head.commit.slice(0, 7));
  return head.refName.replace(/^refs\/heads\//, "") || "HEAD";
}
