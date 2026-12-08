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
import { t } from "../i18n/en-US";
import type { EndpointLabel } from "../types/generated/EndpointLabel";
import { currentResult, useMainStore } from "./store";

function formatTime(ms: number): string {
  return new Date(ms).toLocaleTimeString("en-US", { hour: "2-digit", minute: "2-digit", second: "2-digit" });
}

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
      <header className="toolbar" role="toolbar" aria-label="Main toolbar">
        <button type="button" onClick={() => void pickAndOpenRepository()} title="Open repository (Ctrl+O)">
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
        <button type="button" onClick={() => void swap()} title={`${t.comparison.swap} (Ctrl+Shift+S)`}>
          ⇄ <span className="visually-hidden">{t.comparison.swap}</span>
        </button>
        <button type="button" onClick={() => void resetSelection()} title={t.comparison.reset}>
          {t.comparison.reset}
        </button>
        <button type="button" onClick={() => void refresh()} title={`${t.comparison.refresh} (Ctrl+R)`}>
          ↻ <span className="visually-hidden">{t.comparison.refresh}</span>
        </button>
        <div className="toolbar-spacer" />
        <div className="segmented" role="tablist" aria-label="Central view">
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
        <select
          aria-label="Theme"
          value={settings.theme}
          onChange={(e) => void updateSettings({ theme: e.target.value as typeof settings.theme })}
        >
          <option value="system">System theme</option>
          <option value="light">Light</option>
          <option value="dark">Dark</option>
        </select>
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
        <span>{t.status.live}</span>
      </footer>
    </div>
  );
}

function headLabel(head: { state: "branch"; refName: string } | { state: "detached"; commit: string }): string {
  if (head.state === "detached") return `Detached at ${head.commit.slice(0, 7)}`;
  return head.refName.replace(/^refs\/heads\//, "") || "HEAD";
}
