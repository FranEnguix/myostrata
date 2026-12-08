/**
 * UI of a native comparison window. The backend keeps the window's context
 * (subject, mode, endpoints, last view); this component renders it and sends
 * the user's explicit actions. It never changes the main window's A/B.
 */
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { useCallback, useEffect, useRef, useState } from "react";

import { endpointKey } from "../app/store";
import { applyTheme } from "../app/theme";
import { FileStatusBadge, LineCountText } from "../features/comparison/ChangedFilesView";
import { DiffView, unavailableText, type DiffMode } from "../features/comparison/DiffView";
import { t } from "../i18n/en-US";
import { events, ipc } from "../services/ipc";
import type { AppError } from "../types/generated/AppError";
import type { CompareWindowDto } from "../types/generated/CompareWindowDto";
import type { Endpoint } from "../types/generated/Endpoint";
import type { EndpointLabel } from "../types/generated/EndpointLabel";
import type { FileSideDto } from "../types/generated/FileSideDto";
import type { ModeChange } from "../types/generated/ModeChange";
import type { RefSnapshot } from "../types/generated/RefSnapshot";
import type { Settings } from "../types/generated/Settings";

function formatTime(ms: number): string {
  return new Date(ms).toLocaleString("en-US", {
    month: "short",
    day: "numeric",
    hour: "2-digit",
    minute: "2-digit",
    second: "2-digit",
  });
}

function isTextEntry(target: EventTarget | null): boolean {
  return target instanceof HTMLInputElement || target instanceof HTMLTextAreaElement || target instanceof HTMLSelectElement;
}

export function CompareApp({ label }: { label: string }) {
  const [settings, setSettings] = useState<Settings | null>(null);
  const [state, setState] = useState<CompareWindowDto | null>(null);
  const [error, setError] = useState<AppError | null>(null);
  const [busy, setBusy] = useState(true);
  const [refs, setRefs] = useState<RefSnapshot | null>(null);
  const [mode, setMode] = useState<DiffMode>("split");
  const [wrap, setWrap] = useState(true);
  const [ratio, setRatio] = useState(50);
  const request = useRef(0);
  const latest = useRef<CompareWindowDto | null>(null);
  useEffect(() => {
    latest.current = state;
  }, [state]);

  /** Displays the response of request `id` unless a newer request started. */
  const settle = useCallback((id: number, pending: Promise<CompareWindowDto>) => {
    pending.then(
      (next) => {
        if (id !== request.current) return;
        setState(next);
        setError(null);
        setBusy(false);
      },
      (e: unknown) => {
        const appError = e as AppError;
        if (id !== request.current || appError.code === "STALE_GENERATION") return;
        setError(appError);
        setBusy(false);
      },
    );
  }, []);

  /** Runs one explicit backend action; only the newest response is displayed. */
  const run = useCallback(
    (action: () => Promise<CompareWindowDto>) => {
      setBusy(true);
      settle(++request.current, action());
    },
    [settle],
  );

  const loadRefs = useCallback(() => {
    ipc
      .compareWindowRefs()
      .then(setRefs)
      .catch(() => undefined);
  }, []);

  useEffect(() => {
    void ipc
      .getEnvironment(false)
      .then((environment) => {
        setSettings(environment.settings);
        setMode(environment.settings.compareView);
        setWrap(environment.settings.wordWrap);
        applyTheme(environment.settings.theme, environment.settings.uiScale);
      })
      .catch(() => undefined);
    settle(++request.current, ipc.compareWindowState());
    loadRefs();
  }, [settle, loadRefs]);

  useEffect(() => {
    const unlisteners = [
      listen<Settings>(events.settingsChanged, (event) => {
        setSettings(event.payload);
        applyTheme(event.payload.theme, event.payload.uiScale);
      }),
      listen<number>(events.mainComparisonChanged, () => {
        const current = latest.current;
        if (current && current.mode === "follow" && current.frozenAtMs == null) {
          run(() => ipc.compareWindowRefresh());
        }
      }),
    ];
    return () => {
      for (const unlisten of unlisteners) void unlisten.then((fn) => fn());
    };
  }, [run]);

  // Escape closes this window (but never interrupts text entry or an open control).
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape" && !event.defaultPrevented && !isTextEntry(event.target)) {
        void getCurrentWindow().close();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  const view = state?.view ?? null;
  const frozen = state?.frozenAtMs != null;
  const path = state ? (state.newPath ?? state.oldPath ?? "") : "";

  useEffect(() => {
    if (!state) return;
    const pair = view ? ` · ${view.base.title} → ${view.target.title}` : "";
    const status = frozen ? ` · ${t.compare.frozen}` : "";
    void getCurrentWindow()
      .setTitle(`${path}${pair}${status} — ${t.app.name}`)
      .catch(() => undefined);
  }, [state, view, frozen, path]);

  const setModeChange = (change: ModeChange) => run(() => ipc.compareWindowSetMode(change));
  const refresh = () => {
    loadRefs();
    run(() => ipc.compareWindowRefresh());
  };

  const highlight = frozen && (settings?.highlightFrozenFrames ?? true);
  const diff = view?.diff ?? null;
  const file = diff?.file ?? null;

  return (
    <div className={`compare-window${frozen ? " frozen" : ""}${highlight ? " highlight-frame" : ""}`} data-window={label}>
      <header className="compare-header">
        <div className="compare-subject">
          {file ? <FileStatusBadge file={file} /> : null}
          <h1 className="compare-path">
            {state?.oldPath && state.newPath && state.oldPath !== state.newPath ? (
              <>
                <span className="muted">{state.oldPath}</span> → {state.newPath}
              </>
            ) : (
              path
            )}
          </h1>
          {file ? <LineCountText file={file} /> : null}
          <span className="toolbar-spacer" />
          {frozen && state?.frozenAtMs != null ? (
            <span className="frozen-label" title={t.compare.frozenHint}>
              <span aria-hidden="true">❄</span> {t.compare.frozenAt(formatTime(state.frozenAtMs))}
            </span>
          ) : (
            <span className="live-label">
              <span aria-hidden="true">●</span> {t.compare.live}
              {state ? ` · ${state.mode === "follow" ? t.compare.follow : t.compare.independent}` : ""}
            </span>
          )}
        </div>
        <div className="compare-controls" role="toolbar" aria-label={t.compare.controls}>
          <div className="segmented" role="group" aria-label={t.compare.modeGroup}>
            {(["independent", "follow"] as const).map((m) => (
              <button
                key={m}
                type="button"
                className={state?.mode === m ? "active" : ""}
                aria-pressed={state?.mode === m}
                disabled={!state || frozen}
                title={m === "follow" ? t.compare.followHint : t.compare.independentHint}
                onClick={() => setModeChange(m)}
              >
                {m === "follow" ? t.compare.follow : t.compare.independent}
              </button>
            ))}
          </div>
          <button
            type="button"
            className={frozen ? "active" : ""}
            aria-pressed={frozen}
            disabled={!view && !frozen}
            onClick={() => setModeChange(frozen ? "unfreeze" : "freeze")}
          >
            <span aria-hidden="true">❄</span> {frozen ? t.compare.unfreeze : t.compare.freeze}
          </button>
          <button type="button" onClick={refresh} disabled={frozen || busy} title={t.compare.refresh}>
            ↻ <span className="visually-hidden">{t.compare.refresh}</span>
          </button>
          {state ? (
            <EndpointPicker
              state={state}
              refs={refs}
              disabled={frozen || state.mode !== "independent" || busy}
              onChange={(a, b) => run(() => ipc.compareWindowSetSelection({ a, b }))}
            />
          ) : null}
          <span className="toolbar-spacer" />
          <div className="segmented" role="group" aria-label={t.diff.layout}>
            {(["left", "split", "right"] as const).map((m) => (
              <button
                key={m}
                type="button"
                className={mode === m ? "active" : ""}
                aria-pressed={mode === m}
                onClick={() => setMode(m)}
              >
                {t.diff[m]}
              </button>
            ))}
          </div>
          <label className="checkbox">
            <input type="checkbox" checked={wrap} onChange={(e) => setWrap(e.target.checked)} /> {t.diff.wrap}
          </label>
        </div>
      </header>

      {error ? (
        <div className="banner error" role="alert">
          <span>{error.code === "SESSION_NOT_FOUND" ? t.compare.staleRepository : error.message}</span>
          {!frozen && error.code !== "SESSION_NOT_FOUND" ? (
            <button type="button" onClick={refresh}>
              {t.common.retry}
            </button>
          ) : null}
        </div>
      ) : null}

      <main className="compare-body" aria-busy={busy}>
        {!view ? (
          <p className="empty-state muted">{busy ? t.common.loading : null}</p>
        ) : diff ? (
          <DiffView
            content={diff.content}
            leftLabel={paneLabel("A", view.base, diff.file.old)}
            rightLabel={paneLabel("B", view.target, diff.file.new)}
            leftPresent={diff.file.old != null}
            rightPresent={diff.file.new != null}
            mode={mode}
            wrap={wrap}
            ratio={ratio}
            onRatioChange={setRatio}
            globalShortcuts
            leftPath={diff.file.old?.path}
            rightPath={diff.file.new?.path}
          />
        ) : (
          <div className="empty-state" role="status">
            <p>{t.compare.notInEither}</p>
            <p className="muted">
              A · {view.base.title} — B · {view.target.title}
            </p>
          </div>
        )}
      </main>
    </div>
  );
}

/** Sticky pane header: endpoint, commit or capture time, path and presence. */
function paneLabel(marker: "A" | "B", label: EndpointLabel, side: FileSideDto | null | undefined): string {
  const local = label.endpoint.kind === "workingTree" || label.endpoint.kind === "index";
  const identity = label.unborn
    ? t.endpoints.noCommits
    : local
      ? `${label.title} (${formatTime(label.capturedAtMs)})`
      : label.commit && label.commit.slice(0, 7) !== label.title
        ? `${label.title} ${label.commit.slice(0, 7)}`
        : label.title;
  const where = side ? side.path : t.diff.notPresent(marker);
  const unavailable = side?.unavailable ? ` — ${unavailableText(side.unavailable)}` : "";
  return `${marker} · ${identity} · ${where}${unavailable}`;
}

interface PickerOption {
  key: string;
  label: string;
  endpoint: Endpoint;
}

function pickerGroups(refs: RefSnapshot | null, current: Endpoint[]): { name: string; options: PickerOption[] }[] {
  const points: PickerOption[] = [
    { key: "workingTree", label: t.endpoints.workingTree, endpoint: { kind: "workingTree" } },
    { key: "index", label: t.endpoints.stagingArea, endpoint: { kind: "index" } },
    { key: "head", label: t.endpoints.head, endpoint: { kind: "head" } },
  ];
  const ofKind = (kind: "localBranch" | "remoteBranch" | "tag"): PickerOption[] =>
    (refs?.refs ?? [])
      .filter((r) => r.kind === kind && r.commit && !r.unsupportedReason)
      .map((r) => {
        const endpoint: Endpoint = { kind, refName: r.refName };
        return { key: endpointKey(endpoint), label: r.shortName, endpoint };
      });
  const commits: PickerOption[] = [];
  for (const endpoint of current) {
    if (endpoint.kind === "commit" && !commits.some((c) => c.key === endpointKey(endpoint))) {
      commits.push({ key: endpointKey(endpoint), label: t.compare.commitEndpoint(endpoint.id.slice(0, 7)), endpoint });
    }
  }
  // Keep a selected ref visible even if it disappeared (its comparison reports why).
  const known = new Set([...points, ...ofKind("localBranch"), ...ofKind("remoteBranch"), ...ofKind("tag"), ...commits].map((o) => o.key));
  const missing: PickerOption[] = current
    .filter((e) => !known.has(endpointKey(e)) && "refName" in e)
    .map((e) => ({ key: endpointKey(e), label: "refName" in e ? e.refName : endpointKey(e), endpoint: e }));
  return [
    { name: t.compare.points, options: points },
    { name: t.history.localBranches, options: ofKind("localBranch") },
    { name: t.history.remoteBranches, options: ofKind("remoteBranch") },
    { name: t.history.tags, options: ofKind("tag") },
    { name: t.history.commits, options: [...commits, ...missing] },
  ].filter((group) => group.options.length > 0);
}

function EndpointPicker({
  state,
  refs,
  disabled,
  onChange,
}: {
  state: CompareWindowDto;
  refs: RefSnapshot | null;
  disabled: boolean;
  onChange: (a: Endpoint, b: Endpoint) => void;
}) {
  const { a, b } = state.selection.selection;
  const groups = pickerGroups(refs, [a, b]);
  const byKey = new Map(groups.flatMap((g) => g.options).map((o) => [o.key, o.endpoint]));
  const select = (marker: "A" | "B", value: Endpoint) => (
    <label className="endpoint-picker">
      <span className={`ab-marker ab-${marker.toLowerCase()}`} aria-hidden="true">
        {marker}
      </span>
      <select
        aria-label={marker === "A" ? t.compare.endpointA : t.compare.endpointB}
        value={endpointKey(value)}
        disabled={disabled}
        onChange={(e) => {
          const next = byKey.get(e.target.value);
          if (!next) return;
          if (marker === "A") onChange(next, b);
          else onChange(a, next);
        }}
      >
        {groups.map((group) => (
          <optgroup key={group.name} label={group.name}>
            {group.options.map((o) => (
              <option key={o.key} value={o.key}>
                {o.label}
              </option>
            ))}
          </optgroup>
        ))}
      </select>
    </label>
  );
  return (
    <div className="endpoint-pickers">
      {select("A", a)}
      <span aria-hidden="true">→</span>
      {select("B", b)}
      {state.selection.effective.samePoint ? <span className="hint">{t.endpoints.sameDescription}</span> : null}
    </div>
  );
}
