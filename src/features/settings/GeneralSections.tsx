import { open } from "@tauri-apps/plugin-dialog";
import { useEffect, useId, useState } from "react";

import { useMainStore } from "../../app/store";
import { t } from "../../i18n/en-US";
import { ipc, toAppError } from "../../services/ipc";
import type { HeatMetric } from "../../types/generated/HeatMetric";
import type { StorageInfoDto } from "../../types/generated/StorageInfoDto";
import type { WorktreeUsage } from "../../types/generated/WorktreeUsage";
import type { ThemePreference } from "../../types/generated/ThemePreference";
import { useArrangementStore } from "../architecture/arrangementStore";
import { WorktreesDialog } from "../worktrees/WorktreesDialog";
import { DiagnosticDialog } from "./DiagnosticDialog";

const THEMES: ThemePreference[] = ["system", "light", "dark"];
const SCALES = [0.75, 0.9, 1, 1.1, 1.25, 1.5, 1.75, 2];
const CACHE_SIZES = [128, 256, 512, 1024, 2048, 4096, 8192];
const BUDGETS = [250, 500, 1000, 2000, 3000, 5000];
const HEAT_METRICS: HeatMetric[] = ["changedLines", "changedMembers", "changedRelations"];

/** A value list that always contains `current`, even one set by hand in the settings file. */
function withCurrent(values: number[], current: number): number[] {
  return values.includes(current) ? values : [...values, current].sort((a, b) => a - b);
}

/** Where Myostrata keeps its files and the limits it works within, loaded on demand. */
function useStorageInfo(): {
  info: StorageInfoDto | null;
  error: string | null;
  reload: () => void;
} {
  const [info, setInfo] = useState<StorageInfoDto | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [attempt, setAttempt] = useState(0);
  useEffect(() => {
    let active = true;
    ipc.getStorageInfo().then(
      (value) => {
        if (active) setInfo(value);
      },
      (failure: unknown) => {
        if (active) setError(toAppError(failure).message);
      },
    );
    return () => {
      active = false;
    };
  }, [attempt]);
  return { info, error, reload: () => setAttempt((n) => n + 1) };
}

function Path({ label, path }: { label: string; path: string }) {
  return (
    <p>
      {label}: <code className="selectable-path">{path}</code>
    </p>
  );
}

export function AppearanceSection() {
  const settings = useMainStore((s) => s.settings);
  const updateSettings = useMainStore((s) => s.updateSettings);
  const ids = useId();
  if (!settings) return null;
  return (
    <section className="settings-group" aria-label={t.settings.sections.appearance}>
      <div className="settings-form">
        <label htmlFor={`${ids}-theme`}>{t.appearance.theme}</label>
        <select
          id={`${ids}-theme`}
          value={settings.theme}
          onChange={(e) => void updateSettings({ theme: e.target.value as ThemePreference })}
        >
          {THEMES.map((theme) => (
            <option key={theme} value={theme}>
              {t.appearance.themes[theme]}
            </option>
          ))}
        </select>
        <label htmlFor={`${ids}-scale`}>{t.appearance.uiScale}</label>
        <select
          id={`${ids}-scale`}
          value={String(settings.uiScale)}
          onChange={(e) => void updateSettings({ uiScale: Number(e.target.value) })}
        >
          {withCurrent(SCALES, settings.uiScale).map((scale) => (
            <option key={scale} value={String(scale)}>
              {t.appearance.percent(Math.round(scale * 100))}
            </option>
          ))}
        </select>
        <label className="checkbox-row">
          <input
            type="checkbox"
            checked={settings.highlightFrozenFrames}
            onChange={(e) => void updateSettings({ highlightFrozenFrames: e.target.checked })}
          />
          {t.appearance.highlightFrozen}
        </label>
        <p className="hint settings-wide">{t.appearance.motion}</p>
        <span>{t.appearance.panels}</span>
        <div>
          <button
            type="button"
            onClick={() =>
              void updateSettings({
                panels: {
                  ...settings.panels,
                  leftWidth: 300,
                  rightWidth: 380,
                  leftCollapsed: false,
                  rightCollapsed: false,
                },
              })
            }
          >
            {t.appearance.resetPanels}
          </button>
        </div>
      </div>
    </section>
  );
}

export function GitSection() {
  const settings = useMainStore((s) => s.settings);
  const git = useMainStore((s) => s.environment?.git);
  const updateSettings = useMainStore((s) => s.updateSettings);
  if (!settings) return null;
  return (
    <section className="settings-group" aria-label={t.settings.sections.git}>
      <p>{git ? t.gitSettings.gitFound(git.versionText) : t.gitSettings.gitMissing}</p>
      <label className="checkbox-row">
        <input
          type="checkbox"
          checked={settings.automaticUpdates}
          onChange={(e) => void updateSettings({ automaticUpdates: e.target.checked })}
        />
        {t.gitSettings.automaticUpdates}
      </label>
      <p className="hint">{t.gitSettings.automaticUpdatesHint}</p>
      <p className="muted">{t.gitSettings.fetchNote}</p>
    </section>
  );
}

export function ArchitectureSection() {
  const settings = useMainStore((s) => s.settings);
  const sessionId = useMainStore((s) => s.session?.id ?? null);
  const updateSettings = useMainStore((s) => s.updateSettings);
  const ids = useId();
  const [message, setMessage] = useState<string | null>(null);
  if (!settings) return null;

  const resetLayout = async () => {
    if (!sessionId) return;
    const arrangement = useArrangementStore.getState();
    await arrangement.open(sessionId);
    useArrangementStore.getState().resetAll();
    setMessage(t.architectureSettings.layoutReset);
  };

  return (
    <>
      <section className="settings-group" aria-label={t.settings.sections.architecture}>
        <label className="checkbox-row">
          <input
            type="checkbox"
            checked={settings.showExternalPlaceholders}
            onChange={(e) => void updateSettings({ showExternalPlaceholders: e.target.checked })}
          />
          {t.architectureSettings.externals}
        </label>
        <label className="checkbox-row">
          <input
            type="checkbox"
            checked={settings.reduceDimming}
            onChange={(e) => void updateSettings({ reduceDimming: e.target.checked })}
          />
          {t.architectureSettings.reduceDimming}
        </label>
        <label className="checkbox-row">
          <input
            type="checkbox"
            checked={settings.heatMapEnabled}
            onChange={(e) => void updateSettings({ heatMapEnabled: e.target.checked })}
          />
          {t.architectureSettings.heatMap}
        </label>
        <div className="settings-form">
          <label htmlFor={`${ids}-metric`}>{t.architectureSettings.heatMetric}</label>
          <select
            id={`${ids}-metric`}
            value={settings.heatMetric}
            onChange={(e) => void updateSettings({ heatMetric: e.target.value as HeatMetric })}
          >
            {HEAT_METRICS.map((metric) => (
              <option key={metric} value={metric}>
                {t.architecture.heat.metrics[metric]}
              </option>
            ))}
          </select>
        </div>
      </section>
      <section className="settings-group" aria-labelledby={`${ids}-layout`}>
        <h3 id={`${ids}-layout`}>{t.architectureSettings.layoutTitle}</h3>
        <p className="hint">{t.architectureSettings.layoutHint}</p>
        {sessionId ? (
          <button type="button" onClick={() => void resetLayout()}>
            {t.architectureSettings.resetLayout}
          </button>
        ) : (
          <p className="muted">{t.architectureSettings.noRepository}</p>
        )}
        {message ? (
          <p className="muted" role="status">
            {message}
          </p>
        ) : null}
      </section>
    </>
  );
}

export function WorktreesSection() {
  const { info, error, reload } = useStorageInfo();
  const chosen = useMainStore((s) => s.settings?.worktreeFolder ?? null);
  const [managing, setManaging] = useState(false);
  // Measured when the section opens and after the manager closes.
  const [usage, setUsage] = useState<WorktreeUsage | null>(null);
  useEffect(() => {
    if (managing) return;
    let active = true;
    ipc.getWorktreeUsage().then(
      (value) => {
        if (active) setUsage(value);
      },
      () => undefined,
    );
    return () => {
      active = false;
    };
  }, [managing]);
  const [message, setMessage] = useState<string | null>(null);
  const [failure, setFailure] = useState<string | null>(null);

  // The backend checks the folder; the settings it returns hold it only if accepted.
  const setFolder = async (folder: string | null) => {
    setMessage(null);
    setFailure(null);
    try {
      useMainStore.setState({ settings: await ipc.setWorktreeFolder(folder) });
      setMessage(t.worktreeSettings.folderChanged);
      reload();
    } catch (problem) {
      setFailure(toAppError(problem).message);
    }
  };
  const choose = async () => {
    const folder = await open({ title: t.worktreeSettings.chooseTitle, directory: true, multiple: false });
    if (typeof folder === "string") await setFolder(folder);
  };

  return (
    <section className="settings-group" aria-label={t.settings.sections.worktrees}>
      {info ? <Path label={t.worktreeSettings.folder} path={info.worktreesDir} /> : null}
      {error ? (
        <p className="error-text" role="alert">
          {error}
        </p>
      ) : null}
      <p className="hint">{t.worktreeSettings.folderHint}</p>
      <div className="button-row">
        <button type="button" onClick={() => void choose()}>
          {t.worktreeSettings.chooseFolder}
        </button>
        {chosen ? (
          <button type="button" onClick={() => void setFolder(null)}>
            {t.worktreeSettings.useDefault}
          </button>
        ) : null}
      </div>
      {message ? (
        <p className="muted" role="status">
          {message}
        </p>
      ) : null}
      {failure ? (
        <p className="error-text" role="alert">
          {failure}
        </p>
      ) : null}
      {usage ? (
        <p>{t.worktreeSettings.usage(usage.count, usage.kept, t.common.size(usage.bytes), usage.partial)}</p>
      ) : null}
      <p>{t.worktreeSettings.retention}</p>
      <button type="button" onClick={() => setManaging(true)}>
        {t.worktreeSettings.manage}
      </button>
      {managing ? <WorktreesDialog onClose={() => setManaging(false)} /> : null}
    </section>
  );
}

export function PerformanceSection() {
  const settings = useMainStore((s) => s.settings);
  const updateSettings = useMainStore((s) => s.updateSettings);
  const { info, error, reload } = useStorageInfo();
  const ids = useId();
  const [message, setMessage] = useState<string | null>(null);
  if (!settings) return null;

  const clear = () => {
    setMessage(null);
    ipc.clearDiskCache().then(
      () => {
        setMessage(t.performance.cleared);
        reload();
      },
      (failure: unknown) => setMessage(toAppError(failure).message),
    );
  };

  return (
    <>
      <section className="settings-group" aria-label={t.settings.sections.performance}>
        <label className="checkbox-row">
          <input
            type="checkbox"
            checked={settings.diskCacheEnabled}
            aria-describedby={`${ids}-cache-hint`}
            onChange={(e) => void updateSettings({ diskCacheEnabled: e.target.checked })}
          />
          {t.performance.diskCache}
        </label>
        <p id={`${ids}-cache-hint`} className="hint">
          {t.performance.diskCacheHint}
        </p>
        <div className="settings-form">
          <label htmlFor={`${ids}-size`}>{t.performance.cacheSize}</label>
          <select
            id={`${ids}-size`}
            value={String(settings.diskCacheMib)}
            disabled={!settings.diskCacheEnabled}
            onChange={(e) => void updateSettings({ diskCacheMib: Number(e.target.value) })}
          >
            {withCurrent(CACHE_SIZES, settings.diskCacheMib).map((size) => (
              <option key={size} value={String(size)}>
                {t.performance.mebibytes(size)}
              </option>
            ))}
          </select>
        </div>
        <div className="settings-form">
          <label htmlFor={`${ids}-budget`}>{t.performance.visibleBudget}</label>
          <select
            id={`${ids}-budget`}
            value={String(settings.visibleBudget)}
            aria-describedby={`${ids}-budget-hint`}
            onChange={(e) => void updateSettings({ visibleBudget: Number(e.target.value) })}
          >
            {withCurrent(BUDGETS, settings.visibleBudget).map((budget) => (
              <option key={budget} value={String(budget)}>
                {t.performance.components(budget)}
              </option>
            ))}
          </select>
        </div>
        <p id={`${ids}-budget-hint`} className="hint">
          {t.performance.visibleBudgetHint}
        </p>
        {info ? (
          <>
            <p>{t.performance.used(t.common.size(info.cacheUsedBytes))}</p>
            <Path label={t.performance.location} path={info.cacheDir} />
          </>
        ) : null}
        <button type="button" onClick={clear}>
          {t.performance.clear}
        </button>
        {message ? (
          <p className="muted" role="status">
            {message}
          </p>
        ) : null}
        {error ? (
          <p className="error-text" role="alert">
            {error}
          </p>
        ) : null}
      </section>
      {info ? (
        <section className="settings-group" aria-labelledby={`${ids}-limits`}>
          <h3 id={`${ids}-limits`}>{t.performance.limitsTitle}</h3>
          {t.performance
            .limits(
              t.common.size(info.limits.diffFileBytes),
              t.common.size(info.limits.hashFileBytes),
              t.common.size(info.limits.parseFileBytes),
            )
            .map((line) => (
              <p key={line}>{line}</p>
            ))}
          <p>
            {t.performance.memory(
              t.common.size(info.limits.contentMemoryBytes),
              t.common.size(info.limits.analysisMemoryBytes),
            )}
          </p>
        </section>
      ) : null}
    </>
  );
}

export function PrivacySection() {
  const settings = useMainStore((s) => s.settings);
  const updateSettings = useMainStore((s) => s.updateSettings);
  const forgetRecent = useMainStore((s) => s.forgetRecent);
  const openSettings = useMainStore((s) => s.openSettings);
  const { info } = useStorageInfo();
  const ids = useId();
  const [message, setMessage] = useState<string | null>(null);
  const [report, setReport] = useState(false);
  if (!settings) return null;
  const count = settings.recentRepositories.length;
  return (
    <>
      <section className="settings-group" aria-label={t.settings.sections.privacy}>
        <p>{t.privacy.local}</p>
        {info ? <Path label={t.privacy.settingsFile} path={info.settingsFile} /> : null}
      </section>
      <section className="settings-group" aria-labelledby={`${ids}-permissions`}>
        <h3 id={`${ids}-permissions`}>{t.privacy.permissionsTitle}</h3>
        {t.privacy.permissions.map((line) => (
          <p key={line}>{line}</p>
        ))}
        <button type="button" onClick={() => openSettings("accounts")}>
          {t.privacy.openAccounts}
        </button>
      </section>
      <section className="settings-group" aria-labelledby={`${ids}-recent`}>
        <h3 id={`${ids}-recent`}>{t.privacy.recentTitle}</h3>
        <p>{t.privacy.recentCount(count)}</p>
        <button
          type="button"
          disabled={count === 0}
          onClick={() => {
            void forgetRecent(null).then(() => setMessage(t.privacy.recentCleared));
          }}
        >
          {t.privacy.clearRecent}
        </button>
        {message ? (
          <p className="muted" role="status">
            {message}
          </p>
        ) : null}
      </section>
      <section className="settings-group" aria-labelledby={`${ids}-updates`}>
        <h3 id={`${ids}-updates`}>{t.privacy.updatesTitle}</h3>
        <label className="checkbox-row">
          <input
            type="checkbox"
            checked={settings.updateChecks}
            aria-describedby={`${ids}-updates-hint`}
            onChange={(e) => void updateSettings({ updateChecks: e.target.checked })}
          />
          {t.privacy.updateChecks}
        </label>
        <p id={`${ids}-updates-hint`} className="hint">
          {t.privacy.updateChecksHint}
        </p>
      </section>
      <section className="settings-group" aria-labelledby={`${ids}-report`}>
        <h3 id={`${ids}-report`}>{t.privacy.diagnosticsTitle}</h3>
        <p>{t.privacy.diagnosticsIntro}</p>
        <button type="button" onClick={() => setReport(true)}>
          {t.privacy.preview}
        </button>
      </section>
      {report ? <DiagnosticDialog onClose={() => setReport(false)} /> : null}
    </>
  );
}
