import { useEffect, useState } from "react";

import { Modal } from "../../components/Modal";
import { t } from "../../i18n/en-US";
import { ipc, toAppError } from "../../services/ipc";
import type { ManagedWorktree } from "../../types/generated/ManagedWorktree";

function formatDate(ms: number): string {
  return new Date(ms).toLocaleString("en-US", { dateStyle: "medium", timeStyle: "short" });
}

function WorktreeRow({
  worktree,
  busy,
  onRemove,
  onMessage,
}: {
  worktree: ManagedWorktree;
  busy: boolean;
  onRemove: () => void;
  onMessage: (message: string) => void;
}) {
  return (
    <li className={`worktree-row state-${worktree.state}`}>
      <div className="worktree-heading">
        <strong>{worktree.repositoryName}</strong>
        <span>{worktree.label}</span>
        <code className="short-hash">{worktree.commit.slice(0, 7)}</code>
        <span className={`chip worktree-state ${worktree.state}`}>{t.worktrees.states[worktree.state]}</span>
        {worktree.thisSession ? null : <span className="chip subtle">{t.worktrees.earlier}</span>}
      </div>
      <code className="selectable-path">{worktree.path}</code>
      <span className="muted small">{formatDate(worktree.createdAtMs)}</span>
      {worktree.note ? <p className="warning-text small">{worktree.note}</p> : null}
      {worktree.state !== "clean" ? <p className="muted small">{t.worktrees.keptHint(worktree.path)}</p> : null}
      <div className="worktree-actions">
        <button
          type="button"
          onClick={() => {
            ipc.revealWorktree(worktree.id).catch((error: unknown) => onMessage(toAppError(error).message));
          }}
        >
          {t.worktrees.reveal}
        </button>
        <button
          type="button"
          onClick={() => {
            void navigator.clipboard.writeText(worktree.path).then(() => onMessage(t.worktrees.copied));
          }}
        >
          {t.worktrees.copyPath}
        </button>
        {worktree.state === "clean" ? (
          <button type="button" disabled={busy} title={t.worktrees.removeHint} onClick={onRemove}>
            {t.worktrees.remove}
          </button>
        ) : null}
      </div>
    </li>
  );
}

/** Lists the temporary worktrees Myostrata manages, to show or remove them. */
export function WorktreesDialog({ onClose }: { onClose: () => void }) {
  const [worktrees, setWorktrees] = useState<ManagedWorktree[] | null>(null);
  const [attempt, setAttempt] = useState(0);
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState<string | null>(null);

  useEffect(() => {
    let active = true;
    ipc.listWorktrees().then(
      (list) => {
        if (active) setWorktrees(list);
      },
      (error: unknown) => {
        if (active) {
          setWorktrees([]);
          setMessage(toAppError(error).message);
        }
      },
    );
    return () => {
      active = false;
    };
  }, [attempt]);

  const reload = () => {
    setWorktrees(null);
    setAttempt((n) => n + 1);
  };

  const remove = async (worktree: ManagedWorktree) => {
    setBusy(true);
    setMessage(null);
    try {
      await ipc.removeWorktree(worktree.id);
    } catch (error) {
      setMessage(toAppError(error).message);
    } finally {
      setBusy(false);
      reload();
    }
  };

  return (
    <Modal
      title={t.worktrees.managerTitle}
      onClose={() => {
        if (!busy) onClose();
      }}
      footer={
        <>
          <button type="button" onClick={reload} disabled={busy || worktrees === null}>
            {t.worktrees.checkAgain}
          </button>
          <span className="toolbar-spacer" />
          <button type="button" onClick={onClose} disabled={busy} data-autofocus>
            {t.common.close}
          </button>
        </>
      }
    >
      <div role="status" aria-live="polite">
        {worktrees === null ? <p className="muted">{t.worktrees.checking}</p> : null}
        {message ? <p>{message}</p> : null}
      </div>
      {worktrees && worktrees.length === 0 ? <p className="muted">{t.worktrees.empty}</p> : null}
      {worktrees && worktrees.length > 0 ? (
        <ul className="worktree-list">
          {worktrees.map((worktree) => (
            <WorktreeRow
              key={worktree.id}
              worktree={worktree}
              busy={busy}
              onRemove={() => void remove(worktree)}
              onMessage={setMessage}
            />
          ))}
        </ul>
      ) : null}
      <p className="muted small">{t.worktrees.removeOnQuit}</p>
    </Modal>
  );
}
