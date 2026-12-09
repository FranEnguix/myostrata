import { currentResult, useMainStore } from "../../app/store";
import { t } from "../../i18n/en-US";
import { formatNumber } from "../../i18n/format";
import type { FileChangeDto } from "../../types/generated/FileChangeDto";
import type { FileSideDto } from "../../types/generated/FileSideDto";
import { FileStatusBadge, LineCountText } from "./ChangedFilesView";
import { unavailableText } from "./DiffView";
import { openFileComparison } from "./windows";

/** Right panel: the selected file's facts, or how to read the comparison. */
export function ComparisonDetails() {
  const session = useMainStore((s) => s.session);
  const comparison = useMainStore((s) => s.comparison);
  const selectedFileId = useMainStore((s) => s.selectedFileId);
  const result = currentResult(comparison);
  const file = result?.files.find((f) => f.id === selectedFileId) ?? null;

  return (
    <div className="details">
      <ComparisonSummary />
      {file && session && result ? (
        <FileDetails
          file={file}
          onOpen={() => void openFileComparison(session.id, result.comparisonId, file.id)}
        />
      ) : (
        <HowToRead />
      )}
    </div>
  );
}

/** The comparison's endpoints and totals. */
export function ComparisonSummary() {
  const comparison = useMainStore((s) => s.comparison);
  const result = currentResult(comparison);
  if (!result) return null;
  return (
    <section aria-labelledby="details-summary">
      <h2 id="details-summary">{t.details.summary}</h2>
      <dl className="facts">
        <dt>{t.comparison.base}</dt>
        <dd>{result.base.unborn ? t.endpoints.noCommits : result.base.title}</dd>
        <dt>{t.comparison.target}</dt>
        <dd>{result.target.unborn ? t.endpoints.noCommits : result.target.title}</dd>
        <dt>{t.details.changedFiles}</dt>
        <dd>{formatNumber(result.totals.changedFiles)}</dd>
        <dt>{t.details.lines}</dt>
        <dd>
          <span className="added-text">+{formatNumber(result.totals.addedLines)}</span>{" "}
          <span className="deleted-text">−{formatNumber(result.totals.removedLines)}</span>
          {result.totals.uncountedFiles > 0 ? (
            <span className="muted small"> · {t.details.uncounted(result.totals.uncountedFiles)}</span>
          ) : null}
        </dd>
      </dl>
      {result.diagnostics.length > 0 ? (
        <details className="diagnostics">
          <summary>{t.details.diagnostics(result.diagnostics.length)}</summary>
          <ul>
            {result.diagnostics.map((d, i) => (
              <li key={`${d.path}-${i}`}>
                {d.path ? <code>{d.path}</code> : null} {d.message}
              </li>
            ))}
          </ul>
        </details>
      ) : null}
    </section>
  );
}

function FileDetails({ file, onOpen }: { file: FileChangeDto; onOpen: () => void }) {
  return (
    <section aria-labelledby="details-file">
      <h2 id="details-file">
        <FileStatusBadge file={file} /> {t.files.statuses[file.status]}
        {file.status === "moved" && file.modified ? ` · ${t.files.statuses.modified}` : ""}
      </h2>
      <dl className="facts">
        <SideFacts label={t.details.pathA} side={file.old} />
        <SideFacts label={t.details.pathB} side={file.new} />
        {file.status === "moved" ? (
          <>
            <dt>{t.details.matchedBy}</dt>
            <dd>
              {t.details.strategies[file.strategy]}
              {file.similarity != null ? ` (${t.files.similarity(file.similarity)})` : ""}
            </dd>
          </>
        ) : null}
        <dt>{t.details.lines}</dt>
        <dd>
          <LineCountText file={file} />
        </dd>
      </dl>
      <button type="button" className="primary" onClick={onOpen}>
        {t.files.openDiff}
      </button>
    </section>
  );
}

function SideFacts({ label, side }: { label: string; side: FileSideDto | null | undefined }) {
  return (
    <>
      <dt>{label}</dt>
      <dd>
        {side ? (
          <>
            <code className="path">{side.path}</code>
            {side.lossyPath ? <span className="muted small"> · {t.details.lossyPath}</span> : null}
            <div className="muted small">
              {t.details.kinds[side.kind]}
              {side.size != null ? ` · ${t.details.bytes(side.size)}` : ""}
              {side.objectId ? (
                <>
                  {" · "}
                  <code>{side.objectId.slice(0, 10)}</code>
                </>
              ) : null}
            </div>
            {side.unavailable ? <div className="warning-text small">{unavailableText(side.unavailable)}</div> : null}
          </>
        ) : (
          <span className="muted">{t.details.absent}</span>
        )}
      </dd>
    </>
  );
}

function HowToRead() {
  return (
    <section aria-labelledby="how-to-read">
      <h2 id="how-to-read">{t.details.howToRead}</h2>
      <ul className="help-list">
        {t.details.help.map((line) => (
          <li key={line}>{line}</li>
        ))}
      </ul>
      <h3>{t.details.legend}</h3>
      <ul className="legend">
        {(["added", "deleted", "modified", "moved", "modeChanged", "unknown"] as const).map((status) => (
          <li key={status}>
            <span className={`status-badge status-${status}`} aria-hidden="true">
              {LEGEND_SYMBOL[status]}
            </span>{" "}
            {t.files.statuses[status]}
          </li>
        ))}
      </ul>
    </section>
  );
}

const LEGEND_SYMBOL = { added: "A", deleted: "D", modified: "M", moved: "R", modeChanged: "T", unknown: "?" } as const;
