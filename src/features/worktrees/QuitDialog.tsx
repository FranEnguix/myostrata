import { listen } from "@tauri-apps/api/event";
import { useEffect, useRef, useState } from "react";

import { Modal } from "../../components/Modal";
import { t } from "../../i18n/en-US";
import { events, ipc } from "../../services/ipc";
import type { ManagedWorktree } from "../../types/generated/ManagedWorktree";

type Phase =
  { status: "closing" } | { status: "kept"; kept: ManagedWorktree[]; earlier: number } | { status: "failed" };

/**
 * Quitting: when the backend reports that the user quits, ends the
 * application's work (closing comparison windows and removing unchanged
 * temporary worktrees), then quits at once, or first lists the worktrees of
 * this session that were kept, where they are and how to remove them.
 */
export function QuitDialog() {
  const [phase, setPhase] = useState<Phase | null>(null);
  const [copied, setCopied] = useState(false);
  const started = useRef(false);

  useEffect(() => {
    const quit = () => void ipc.quit().catch(() => setPhase({ status: "failed" }));
    const stop = listen(events.quitRequested, () => {
      if (started.current) return;
      started.current = true;
      setPhase({ status: "closing" });
      ipc.prepareQuit().then(
        (kept) => {
          const now = kept.filter((worktree) => worktree.thisSession);
          if (now.length === 0) quit();
          else setPhase({ status: "kept", kept: now, earlier: kept.length - now.length });
        },
        () => setPhase({ status: "failed" }),
      );
    });
    return () => {
      void stop.then((unlisten) => unlisten());
    };
  }, []);

  if (!phase) return null;
  const quit = () => void ipc.quit().catch(() => undefined);
  // Nothing can be left half done: the dialog closes only by quitting.
  const close = phase.status === "closing" ? () => undefined : quit;

  return (
    <Modal
      title={t.quit.title}
      onClose={close}
      footer={
        phase.status === "closing" ? null : (
          <>
            {phase.status === "kept" ? (
              <button
                type="button"
                onClick={() => {
                  const paths = phase.kept.map((worktree) => worktree.path).join("\n");
                  void navigator.clipboard.writeText(paths).then(() => setCopied(true));
                }}
              >
                {t.quit.copyPaths}
              </button>
            ) : null}
            <span className="toolbar-spacer" />
            <button type="button" className="primary" onClick={quit} data-autofocus>
              {t.quit.quit}
            </button>
          </>
        )
      }
    >
      {phase.status === "closing" ? (
        <p className="muted" role="status" aria-busy="true">
          {t.quit.closing}
        </p>
      ) : null}
      {phase.status === "failed" ? (
        <p className="error-text" role="alert">
          {t.quit.failed}
        </p>
      ) : null}
      {phase.status === "kept" ? (
        <>
          <p>{t.quit.kept(phase.kept.length)}</p>
          <ul className="worktree-list">
            {phase.kept.map((worktree) => (
              <li key={worktree.id} className="worktree-row state-protected">
                <div className="worktree-heading">
                  <strong>{worktree.repositoryName}</strong>
                  <span>{worktree.label}</span>
                  <code className="short-hash">{worktree.commit.slice(0, 7)}</code>
                </div>
                <code className="selectable-path">{worktree.path}</code>
                {worktree.note ? <p className="warning-text small">{worktree.note}</p> : null}
              </li>
            ))}
          </ul>
          <p className="hint">{t.quit.recovery}</p>
          {phase.earlier > 0 ? <p className="muted">{t.quit.earlier(phase.earlier)}</p> : null}
          {copied ? (
            <p className="muted" role="status">
              {t.quit.copied}
            </p>
          ) : null}
        </>
      ) : null}
    </Modal>
  );
}
