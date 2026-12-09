import { useCallback, useEffect, useMemo, useState } from "react";

import { currentResult, useMainStore } from "../../app/store";
import { t } from "../../i18n/en-US";
import { ipc } from "../../services/ipc";
import type { AppError } from "../../types/generated/AppError";
import type { ComparisonSide } from "../../types/generated/ComparisonSide";
import type { EditRequest } from "../../types/generated/EditRequest";
import type { FileChangeDto } from "../../types/generated/FileChangeDto";
import type { FileDiffDto } from "../../types/generated/FileDiffDto";
import { DiffView, type DiffMode } from "./DiffView";
import { useEditor } from "./EditorPrompt";
import { openFileComparison } from "./windows";

const STATUS_SYMBOL: Record<FileChangeDto["status"], string> = {
  added: "A",
  deleted: "D",
  modified: "M",
  unchanged: "=",
  moved: "R",
  modeChanged: "T",
  unknown: "?",
};

function filePath(file: FileChangeDto): string {
  return (file.new ?? file.old)?.path ?? "";
}

function directoryOf(path: string): string {
  const index = path.lastIndexOf("/");
  return index < 0 ? "" : path.slice(0, index);
}

export function FileStatusBadge({ file }: { file: FileChangeDto }) {
  const status = file.status === "moved" && file.modified ? "moved" : file.status;
  return (
    <span className={`status-badge status-${status}`} title={t.files.statuses[file.status]}>
      <span aria-hidden="true">{STATUS_SYMBOL[file.status]}</span>
      <span className="visually-hidden">{t.files.statuses[file.status]}</span>
    </span>
  );
}

export function LineCountText({ file }: { file: FileChangeDto }) {
  if (file.counts) {
    return (
      <span className="line-counts">
        <span className="added-text">+{file.counts.added}</span> <span className="deleted-text">−{file.counts.removed}</span>
      </span>
    );
  }
  if (file.countLimitation) {
    return <span className="muted small">{t.files.limitations[file.countLimitation]}</span>;
  }
  return null;
}

export function ChangedFilesView() {
  const session = useMainStore((s) => s.session);
  const comparison = useMainStore((s) => s.comparison);
  const selectedFileId = useMainStore((s) => s.selectedFileId);
  const selectFile = useMainStore((s) => s.selectFile);
  const settings = useMainStore((s) => s.settings);
  const [filter, setFilter] = useState("");
  const result = currentResult(comparison);

  const groups = useMemo(() => {
    const needle = filter.trim().toLowerCase();
    const files = (result?.files ?? []).filter(
      (f) => !needle || filePath(f).toLowerCase().includes(needle) || (f.old?.path ?? "").toLowerCase().includes(needle),
    );
    const byDir = new Map<string, FileChangeDto[]>();
    for (const file of files) {
      const dir = directoryOf(filePath(file));
      byDir.set(dir, [...(byDir.get(dir) ?? []), file]);
    }
    return [...byDir.entries()].sort(([a], [b]) => a.localeCompare(b));
  }, [filter, result]);

  const selected = result?.files.find((f) => f.id === selectedFileId) ?? null;

  if (!result) {
    return <div className="empty-state">{comparison.status === "loading" ? t.comparison.comparing : null}</div>;
  }
  return (
    <div className="changed-files">
      <div className="file-list-pane">
        <input
          className="filter-input"
          type="search"
          placeholder={t.files.search}
          aria-label={t.files.search}
          value={filter}
          onChange={(e) => setFilter(e.target.value)}
        />
        {result.files.length === 0 ? <p className="empty-state">{t.comparison.noChanges}</p> : null}
        {result.files.length > 0 && groups.length === 0 ? <p className="muted pad">{t.files.noMatch}</p> : null}
        <ul className="file-tree" role="listbox" aria-label={t.views.changedFiles}>
          {groups.map(([dir, files]) => (
            <li key={dir} className="file-group">
              <div className="file-group-name">{dir || "/"}</div>
              <ul>
                {files.map((file) => (
                  <li
                    key={file.id}
                    role="option"
                    aria-selected={file.id === selectedFileId}
                    tabIndex={0}
                    className={`file-row ${file.id === selectedFileId ? "selected" : ""}`}
                    onClick={() => selectFile(file.id)}
                    onDoubleClick={() => session && void openFileComparison(session.id, result.comparisonId, file.id)}
                    onKeyDown={(e) => {
                      if (e.key === "Enter" && e.shiftKey && session) {
                        void openFileComparison(session.id, result.comparisonId, file.id);
                      } else if (e.key === "Enter" || e.key === " ") {
                        e.preventDefault();
                        selectFile(file.id);
                      }
                    }}
                    onContextMenu={(e) => {
                      e.preventDefault();
                      if (session) void openFileComparison(session.id, result.comparisonId, file.id);
                    }}
                    title={file.status === "moved" && file.old ? t.files.movedFrom(file.old.path) : filePath(file)}
                  >
                    <FileStatusBadge file={file} />
                    <span className="file-name">{filePath(file).slice(dir ? dir.length + 1 : 0)}</span>
                    {file.status === "moved" && file.similarity != null && file.strategy === "similarity" ? (
                      <span className="muted small">{t.files.similarity(file.similarity)}</span>
                    ) : null}
                    <LineCountText file={file} />
                  </li>
                ))}
              </ul>
            </li>
          ))}
        </ul>
      </div>
      <div className="file-diff-pane">
        {selected && session ? (
          <InlineDiff
            key={`${result.comparisonId}:${selected.id}`}
            sessionId={session.id}
            comparisonId={result.comparisonId}
            file={selected}
            wrap={settings?.wordWrap ?? true}
          />
        ) : (
          <p className="empty-state muted">{t.files.openDiff}</p>
        )}
      </div>
    </div>
  );
}

function InlineDiff({ sessionId, comparisonId, file, wrap }: { sessionId: string; comparisonId: number; file: FileChangeDto; wrap: boolean }) {
  const [diff, setDiff] = useState<FileDiffDto | null>(null);
  const [error, setError] = useState<AppError | null>(null);
  const [mode, setMode] = useState<DiffMode>("split");
  const [ratio, setRatio] = useState(50);
  const openSettings = useMainStore((s) => s.openSettings);
  const editor = useEditor(
    useCallback(
      (side: ComparisonSide, request: EditRequest, line: number | null) =>
        ipc.openInEditor(sessionId, comparisonId, file.id, side, request, line),
      [sessionId, comparisonId, file.id],
    ),
    { frozen: false, onChooseEditor: () => openSettings("codeComparison") },
  );

  useEffect(() => {
    let active = true;
    ipc
      .getFileDiff(sessionId, comparisonId, file.id)
      .then((value) => active && setDiff(value))
      .catch((e: unknown) => active && setError(e as AppError));
    return () => {
      active = false;
    };
  }, [sessionId, comparisonId, file.id]);

  if (error) return <p className="error-text pad" role="alert">{error.message}</p>;
  if (!diff) return <p className="muted pad">{t.common.loading}</p>;
  return (
    <div className="inline-diff">
      <div className="inline-diff-header">
        <FileStatusBadge file={file} />
        <strong className="file-name">{filePath(file)}</strong>
        <div className="segmented" role="group" aria-label={t.diff.layout}>
          {(["left", "split", "right"] as const).map((m) => (
            <button key={m} type="button" className={mode === m ? "active" : ""} aria-pressed={mode === m} onClick={() => setMode(m)}>
              {t.diff[m]}
            </button>
          ))}
        </div>
        <button type="button" onClick={() => void openFileComparison(sessionId, comparisonId, file.id)}>
          {t.files.openDiff}
        </button>
      </div>
      {editor.view}
      <DiffView
        content={diff.content}
        leftLabel={`A · ${diff.base.title}${file.old ? ` · ${file.old.path}` : ""}`}
        rightLabel={`B · ${diff.target.title}${file.new ? ` · ${file.new.path}` : ""}`}
        leftPresent={file.old != null}
        rightPresent={file.new != null}
        mode={mode}
        wrap={wrap}
        ratio={ratio}
        onRatioChange={setRatio}
        leftPath={file.old?.path}
        rightPath={file.new?.path}
        onEdit={editor.edit}
        editBusy={editor.busy}
      />
    </div>
  );
}
