import { useEffect, useMemo, useState } from "react";

import { useMainStore } from "../../app/store";
import { Modal } from "../../components/Modal";
import { t } from "../../i18n/en-US";
import { formatGitTime } from "../../i18n/format";
import { ipc, toAppError } from "../../services/ipc";
import type { AppError } from "../../types/generated/AppError";
import type { CommitChangesDto } from "../../types/generated/CommitChangesDto";
import type { CommitComponentDto } from "../../types/generated/CommitComponentDto";
import type { CommitDetailsDto } from "../../types/generated/CommitDetailsDto";
import { useArchitectureStore } from "../architecture/store";
import { linesText } from "../architecture/interaction";
import { matchDiagram, useCommitChanges } from "./commitChanges";

/** A commit's identity, people, message, parents and changed components. */
export function CommitDetailsDialog({ commit, onClose }: { commit: string; onClose: () => void }) {
  const sessionId = useMainStore((s) => s.session?.id);
  const [details, setDetails] = useState<CommitDetailsDto | AppError | null>(null);
  const request = useCommitChanges((s) => s.request);
  const entry = useCommitChanges((s) => s.entries.get(commit));

  useEffect(() => {
    if (!sessionId) return;
    let active = true;
    request(sessionId, commit);
    ipc.getCommitDetails(sessionId, commit).then(
      (loaded) => {
        if (active) setDetails(loaded);
      },
      (error: unknown) => {
        if (active) setDetails(toAppError(error));
      },
    );
    return () => {
      active = false;
    };
  }, [sessionId, commit, request]);

  const shortId = commit.slice(0, 7);
  const loaded = details && "id" in details ? details : null;
  return (
    <Modal
      title={t.history.detailsTitle(shortId)}
      onClose={onClose}
      footer={
        <button type="button" onClick={onClose} data-autofocus>
          {t.common.close}
        </button>
      }
    >
      <dl className="commit-details">
        <dt>{t.history.fullId}</dt>
        <dd>
          <code className="selectable">{commit}</code>
        </dd>
        {loaded?.author ? (
          <dd>
            {t.history.author(loaded.author.name, formatGitTime(loaded.author.time, loaded.author.tzOffsetMinutes))}
          </dd>
        ) : null}
        {loaded?.committer &&
        (loaded.committer.name !== loaded.author?.name || loaded.committer.time !== loaded.author.time) ? (
          <dd>
            {t.history.committer(
              loaded.committer.name,
              formatGitTime(loaded.committer.time, loaded.committer.tzOffsetMinutes),
            )}
          </dd>
        ) : null}
        {loaded ? (
          <>
            <dt>{t.history.parents}</dt>
            <dd>
              {loaded.parents.length === 0
                ? t.history.noParents
                : loaded.parents.map((p) => (
                    <code key={p} className="short-hash" title={p}>
                      {p.slice(0, 7)}
                    </code>
                  ))}
              {loaded.shallowBoundary ? <p className="muted small">{t.history.shallowBoundary}</p> : null}
            </dd>
            <dt>{t.history.message}</dt>
            <dd>
              <pre className="commit-message">{loaded.message}</pre>
            </dd>
          </>
        ) : details ? (
          <dd className="error-text" role="alert">
            {(details as AppError).message}
          </dd>
        ) : (
          <dd className="muted">{t.common.loading}</dd>
        )}
      </dl>
      <h3>{t.history.changedTitle}</h3>
      {entry?.status === "ready" ? (
        <CommitChanges changes={entry.changes} />
      ) : entry?.status === "error" ? (
        <p className="error-text" role="alert">
          {t.history.changesFailed(entry.error.message)}
        </p>
      ) : (
        <p className="muted">{t.history.changesPending}</p>
      )}
    </Modal>
  );
}

function CommitChanges({ changes }: { changes: CommitChangesDto }) {
  const diagram = useArchitectureStore((s) => s.shown);
  const { unmatched } = useMemo(() => matchDiagram(diagram, changes), [diagram, changes]);
  if (changes.unavailable) return <p className="muted">{t.history.changesUnknown(changes.unavailable)}</p>;
  const missing = new Set(unmatched);
  const inDiagram = changes.components.filter((c) => !missing.has(c));
  return (
    <>
      <p className="muted small">
        {t.history.changesAgainst(changes.parent ? changes.parent.slice(0, 7) : null)}{" "}
        {changes.total > 0 ? t.history.changeCount(changes.total) : t.history.noChanges}
        {changes.components.length < changes.total
          ? ` ${t.history.listed(changes.components.length, changes.total)}`
          : ""}
      </p>
      {changes.limited ? <p className="muted small">{t.history.limited}</p> : null}
      <ComponentList components={inDiagram} />
      {unmatched.length > 0 ? (
        <>
          <h4>{t.history.notInDiagram}</h4>
          <ComponentList components={unmatched} />
        </>
      ) : null}
    </>
  );
}

function ComponentList({ components }: { components: CommitComponentDto[] }) {
  if (components.length === 0) return null;
  return (
    <ul className="commit-components">
      {components.map((c) => (
        <li key={`${c.status}:${c.id}`}>
          <span className={`status-badge status-${c.status}`} aria-hidden="true">
            {t.architecture.badge[c.status]}
          </span>
          <span className="visually-hidden">{t.architecture.status[c.status]}</span>
          <span className="component-name">{c.qualifiedName}</span>
          <span className="muted small">
            {c.path} · {linesText(c.lines)}
          </span>
        </li>
      ))}
    </ul>
  );
}
