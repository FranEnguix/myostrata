/**
 * UI of a native comparison window. The backend keeps the window's context
 * (subject, mode, endpoints, last view); this component renders it and sends
 * the user's explicit actions. It never changes the main window's A/B.
 */
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";

import { endpointKey } from "../app/store";
import { applyTheme } from "../app/theme";
import { linesText } from "../features/architecture/interaction";
import { FileStatusBadge, LineCountText } from "../features/comparison/ChangedFilesView";
import { DiffView, unavailableText, type DiffMode } from "../features/comparison/DiffView";
import { useEditor } from "../features/comparison/EditorPrompt";
import { t } from "../i18n/en-US";
import { events, ipc, toAppError } from "../services/ipc";
import { selectionAffected } from "../services/live";
import type { AppError } from "../types/generated/AppError";
import type { CompareWindowDto } from "../types/generated/CompareWindowDto";
import type { ComparisonSide } from "../types/generated/ComparisonSide";
import type { EditRequest } from "../types/generated/EditRequest";
import type { Endpoint } from "../types/generated/Endpoint";
import type { EndpointLabel } from "../types/generated/EndpointLabel";
import type { FileDiffDto } from "../types/generated/FileDiffDto";
import type { FileSideDto } from "../types/generated/FileSideDto";
import type { LiveStateDto } from "../types/generated/LiveStateDto";
import type { ModeChange } from "../types/generated/ModeChange";
import type { RefSnapshot } from "../types/generated/RefSnapshot";
import type { RepositoryChangedEvent } from "../types/generated/RepositoryChangedEvent";
import type { Settings } from "../types/generated/Settings";
import type { SidePresence } from "../types/generated/SidePresence";
import type { SymbolDiffDto } from "../types/generated/SymbolDiffDto";
import type { SymbolFile } from "../types/generated/SymbolFile";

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
  const [live, setLive] = useState<LiveStateDto | null>(null);
  const request = useRef(0);
  // Event handlers read these; they are set with the state, not after the
  // render, so an event arriving right after an update already sees it.
  const latest = useRef<CompareWindowDto | null>(null);
  const liveRef = useRef<LiveStateDto | null>(null);
  const showLive = useCallback((next: LiveStateDto) => {
    liveRef.current = next;
    setLive(next);
  }, []);

  /** Displays the response of request `id` unless a newer request started. */
  const settle = useCallback((id: number, pending: Promise<CompareWindowDto>) => {
    pending.then(
      (next) => {
        if (id !== request.current) return;
        latest.current = next;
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
        applyTheme(environment.settings.theme, environment.settings.uiScale, environment.settings.codeFontSize);
      })
      .catch(() => undefined);
    settle(++request.current, ipc.compareWindowState());
    loadRefs();
    ipc.getLiveState().then(showLive, () => undefined);
  }, [settle, loadRefs, showLive]);

  useEffect(() => {
    // An independent live window follows the repository by itself: one
    // refresh at a time, then one more for what changed meanwhile.
    const automatic = { running: false, again: false };
    const follows = (current: CompareWindowDto | null): current is CompareWindowDto =>
      !!current && current.mode === "independent" && current.frozenAtMs == null && !liveRef.current?.paused;
    const refreshAutomatically = () => {
      if (automatic.running) {
        automatic.again = true;
        return;
      }
      automatic.running = true;
      loadRefs();
      setBusy(true);
      const pending = ipc.compareWindowRefresh();
      settle(++request.current, pending);
      void pending
        .catch(() => undefined)
        .finally(() => {
          automatic.running = false;
          if (automatic.again) {
            automatic.again = false;
            if (follows(latest.current)) refreshAutomatically();
          }
        });
    };
    const unlisteners = [
      listen<RepositoryChangedEvent>(events.repositoryChanged, (event) => {
        const current = latest.current;
        if (!follows(current) || current.sessionId !== event.payload.sessionId) return;
        if (selectionAffected(current.selection.selection, event.payload.changes)) refreshAutomatically();
      }),
      listen<LiveStateDto>(events.liveStateChanged, (event) => showLive(event.payload)),
      listen<Settings>(events.settingsChanged, (event) => {
        setSettings(event.payload);
        applyTheme(event.payload.theme, event.payload.uiScale, event.payload.codeFontSize);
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
  }, [run, settle, loadRefs, showLive]);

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
  const path = state ? (state.newPath ?? state.oldPath ?? state.symbol ?? "") : "";
  const symbol = view?.symbol ?? null;

  // A symbol window shows its excerpts, or one of its files in full. The
  // choice is kept by path across generations and never changes A/B or mode.
  const [scope, setScope] = useState<{ oldPath: string | null; newPath: string | null } | null>(null);
  const scopedFile = useMemo(() => (symbol && scope ? fileOf(symbol, scope) : null), [symbol, scope]);
  const fileKey = view && scopedFile ? `${view.comparisonId}:${view.createdAtMs}:${scopedFile.index}` : null;
  const [fileView, setFileView] = useState<{ key: string; diff: FileDiffDto | null; error: string | null } | null>(null);
  useEffect(() => {
    if (!fileKey || !scopedFile) return;
    let current = true;
    ipc.compareWindowFile(scopedFile.index).then(
      (diff) => current && setFileView({ key: fileKey, diff, error: null }),
      (e: unknown) => current && setFileView({ key: fileKey, diff: null, error: toAppError(e).message }),
    );
    return () => {
      current = false;
    };
  }, [fileKey, scopedFile]);
  const shownFile = fileView && fileView.key === fileKey ? fileView : null;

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
  const diff = view?.diff ?? shownFile?.diff ?? null;
  const file = view?.diff?.file ?? null;
  const editIndex = scopedFile?.index ?? null;
  const editor = useEditor(
    useCallback(
      (side: ComparisonSide, request: EditRequest, line: number | null) =>
        ipc.compareWindowOpenInEditor(side, request, line, editIndex),
      [editIndex],
    ),
    { frozen },
  );

  return (
    <div className={`compare-window${frozen ? " frozen" : ""}${highlight ? " highlight-frame" : ""}`} data-window={label}>
      <header className="compare-header">
        <div className="compare-subject">
          {file ? <FileStatusBadge file={file} /> : null}
          {symbol && symbol.status !== "unchanged" ? (
            <span className={`status-badge status-${symbol.status}`} title={t.architecture.status[symbol.status]}>
              {t.architecture.badge[symbol.status]}
            </span>
          ) : null}
          <h1 className="compare-path">
            {state?.oldPath && state.newPath && state.oldPath !== state.newPath ? (
              <>
                <span className="muted">{state.oldPath}</span> → {state.newPath}
              </>
            ) : symbol ? (
              symbolTitle(symbol)
            ) : (
              path
            )}
          </h1>
          {file ? <LineCountText file={file} /> : null}
          {symbol ? <SymbolFacts symbol={symbol} /> : null}
          <span className="toolbar-spacer" />
          {frozen && state?.frozenAtMs != null ? (
            <span className="frozen-label" title={t.compare.frozenHint}>
              <span aria-hidden="true">❄</span> {t.compare.frozenAt(formatTime(state.frozenAtMs))}
            </span>
          ) : (
            <span className={`live-label${live?.paused ? " paused" : ""}`}>
              <span aria-hidden="true">●</span> {t.compare.live}
              {state ? ` · ${state.mode === "follow" ? t.compare.follow : t.compare.independent}` : ""}
              {live?.paused ? ` · ${t.status.paused}` : ""}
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
          {symbol && symbol.files.length > 0 ? (
            <label className="compare-scope">
              {t.compare.scope}{" "}
              <select
                value={scopedFile ? String(scopedFile.index) : "symbol"}
                onChange={(e) => {
                  const chosen = symbol.files.find((f) => String(f.index) === e.target.value);
                  setScope(chosen ? { oldPath: chosen.oldPath ?? null, newPath: chosen.newPath ?? null } : null);
                }}
              >
                <option value="symbol">{t.compare.symbolDiff}</option>
                {symbol.files.map((f) => (
                  <option key={f.index} value={String(f.index)}>
                    {t.compare.fullFileOf(filePairText(f))}
                  </option>
                ))}
              </select>
            </label>
          ) : null}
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

      {editor.view}

      <main className="compare-body" aria-busy={busy}>
        {!view ? (
          <p className="empty-state muted">{busy ? t.common.loading : null}</p>
        ) : symbol && !scopedFile ? (
          <DiffView
            content={symbol.content}
            leftLabel={symbolPaneLabel("A", view.base, symbol, "left")}
            rightLabel={symbolPaneLabel("B", view.target, symbol, "right")}
            leftPresent={symbol.left === "present"}
            rightPresent={symbol.right === "present"}
            leftMissing={missingText("A", symbol.left)}
            rightMissing={missingText("B", symbol.right)}
            mode={mode}
            wrap={wrap}
            ratio={ratio}
            onRatioChange={setRatio}
            globalShortcuts
            leftPath={symbol.excerpts.find((e) => e.left)?.left?.path}
            rightPath={symbol.excerpts.find((e) => e.right)?.right?.path}
            numbers={{ left: symbol.leftNumbers, right: symbol.rightNumbers }}
            excerpts={symbol.excerpts}
          />
        ) : scopedFile && !shownFile ? (
          <p className="empty-state muted">{t.common.loading}</p>
        ) : scopedFile && shownFile?.error ? (
          <div className="empty-state" role="status">
            <p>{t.compare.fileUnavailable}</p>
            <p className="muted">{shownFile.error}</p>
          </div>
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
            onEdit={editor.edit}
            editBusy={editor.busy}
          />
        ) : (
          <div className="empty-state" role="status">
            <p>{state?.symbol ? t.compare.componentNotInEither : t.compare.notInEither}</p>
            <p className="muted">
              A · {view.base.title} — B · {view.target.title}
            </p>
          </div>
        )}
      </main>
    </div>
  );
}

/** The endpoint as pane headers show it: ref and commit, or capture time. */
function endpointIdentity(label: EndpointLabel): string {
  const local = label.endpoint.kind === "workingTree" || label.endpoint.kind === "index";
  return label.unborn
    ? t.endpoints.noCommits
    : local
      ? `${label.title} (${formatTime(label.capturedAtMs)})`
      : label.commit && label.commit.slice(0, 7) !== label.title
        ? `${label.title} ${label.commit.slice(0, 7)}`
        : label.title;
}

/** The symbol's full name, with the member for a member window. */
function symbolTitle(symbol: SymbolDiffDto): string {
  if (!symbol.member) return symbol.qualifiedName;
  return `${symbol.qualifiedName}${symbol.language === "rust" ? "::" : "."}${symbol.member.name}`;
}

/** Status details next to a symbol's name: rename, move, counts and warnings. */
function SymbolFacts({ symbol }: { symbol: SymbolDiffDto }) {
  const facts: string[] = [];
  if (symbol.formerQualifiedName) facts.push(t.architecture.renamed(symbol.formerQualifiedName));
  if (symbol.status !== "unchanged" && symbol.status !== "unknown") facts.push(linesText(symbol.lines));
  return (
    <>
      {facts.length > 0 ? <span className="muted small">{facts.join(" · ")}</span> : null}
      {symbol.structural ? <span className="compare-warning">{t.architecture.structural}</span> : null}
      {symbol.partial ? <span className="compare-warning">⚠ {t.architecture.partial}</span> : null}
      {symbol.left === "unknown" ? <span className="compare-warning">{t.compare.unknownSide("A")}</span> : null}
      {symbol.right === "unknown" ? <span className="compare-warning">{t.compare.unknownSide("B")}</span> : null}
    </>
  );
}

/** The file the scope names in this generation, by either path. */
function fileOf(symbol: SymbolDiffDto, scope: { oldPath: string | null; newPath: string | null }): SymbolFile | null {
  return (
    symbol.files.find((f) => scope.newPath !== null && f.newPath === scope.newPath) ??
    symbol.files.find((f) => scope.oldPath !== null && f.oldPath === scope.oldPath) ??
    null
  );
}

function filePairText(file: SymbolFile): string {
  const { oldPath, newPath } = file;
  if (oldPath && newPath && oldPath !== newPath) return `${oldPath} → ${newPath}`;
  return newPath ?? oldPath ?? "";
}

function missingText(marker: "A" | "B", presence: SidePresence): string {
  return presence === "unknown" ? `${t.common.unavailable} (${marker})` : t.diff.notPresent(marker);
}

/** Sticky pane header of a symbol: endpoint, the excerpts' paths and presence. */
function symbolPaneLabel(marker: "A" | "B", label: EndpointLabel, symbol: SymbolDiffDto, side: "left" | "right"): string {
  const presence = symbol[side];
  const paths = [...new Set(symbol.excerpts.flatMap((e) => (e[side] ? [e[side].path] : [])))];
  const where = presence === "present" ? paths.join(", ") : missingText(marker, presence);
  return `${marker} · ${endpointIdentity(label)} · ${where}`;
}

/** Sticky pane header: endpoint, commit or capture time, path and presence. */
function paneLabel(marker: "A" | "B", label: EndpointLabel, side: FileSideDto | null | undefined): string {
  const identity = endpointIdentity(label);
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
