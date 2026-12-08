import { useEffect, useState } from "react";

import { useMainStore } from "../../app/store";
import { Modal } from "../../components/Modal";
import { PathList } from "../../components/PathList";
import { t } from "../../i18n/en-US";
import { ipc, toAppError } from "../../services/ipc";
import type { AppError } from "../../types/generated/AppError";
import type { OpenedWorktree } from "../../types/generated/OpenedWorktree";

type Phase =
  | { phase: "intro" }
  | { phase: "creating" }
  | { phase: "ready"; opened: OpenedWorktree }
  | { phase: "error"; error: AppError };

/** Opens a temporary worktree of one commit, explaining worktrees the first time. */
export function OpenWorktreeDialog({ commit, label, onClose }: { commit: string; label: string; onClose: () => void }) {
  const sessionId = useMainStore((s) => s.session?.id);
  const introSeen = useMainStore((s) => s.settings?.worktreeIntroSeen ?? false);
  const updateSettings = useMainStore((s) => s.updateSettings);
  const [state, setState] = useState<Phase>(introSeen ? { phase: "creating" } : { phase: "intro" });
  const [message, setMessage] = useState<string | null>(null);
  const creating = state.phase === "creating";

  useEffect(() => {
    if (!creating || !sessionId) return;
    let active = true;
    ipc.openWorktree(sessionId, commit, label).then(
      (opened) => {
        if (active) setState({ phase: "ready", opened });
      },
      (error: unknown) => {
        if (active) setState({ phase: "error", error: toAppError(error) });
      },
    );
    return () => {
      active = false;
    };
  }, [creating, sessionId, commit, label]);

  const title =
    state.phase === "intro" ? t.worktrees.introTitle : t.worktrees.title(`${label} (${commit.slice(0, 7)})`);
  const worktree = state.phase === "ready" ? state.opened.worktree : null;

  return (
    <Modal
      title={title}
      onClose={() => {
        if (!creating) onClose();
      }}
      footer={
        <>
          {worktree ? (
            <>
              <button
                type="button"
                onClick={() => {
                  ipc.revealWorktree(worktree.id).catch((error: unknown) => setMessage(toAppError(error).message));
                }}
              >
                {t.worktrees.reveal}
              </button>
              <button
                type="button"
                onClick={() => {
                  void navigator.clipboard.writeText(worktree.path).then(() => setMessage(t.worktrees.copied));
                }}
              >
                {t.worktrees.copyPath}
              </button>
            </>
          ) : null}
          <span className="toolbar-spacer" />
          <button type="button" onClick={onClose} disabled={creating} data-autofocus>
            {state.phase === "intro" ? t.common.cancel : t.common.close}
          </button>
          {state.phase === "intro" ? (
            <button
              type="button"
              className="primary"
              onClick={() => {
                void updateSettings({ worktreeIntroSeen: true });
                setState({ phase: "creating" });
              }}
            >
              {t.worktrees.introConfirm}
            </button>
          ) : null}
        </>
      }
    >
      {state.phase === "intro"
        ? t.worktrees.intro.map((paragraph) => <p key={paragraph}>{paragraph}</p>)
        : null}
      <div role="status" aria-live="polite">
        {creating ? <p className="muted">{t.worktrees.creating(label)}</p> : null}
        {message ? <p className="muted">{message}</p> : null}
      </div>
      {state.phase === "ready" ? (
        <>
          <p>{state.opened.reused ? t.worktrees.reused : t.worktrees.created}</p>
          <p>
            <code className="selectable-path">{state.opened.worktree.path}</code>
          </p>
          {state.opened.unconverted ? (
            <>
              <p className="warning-text">{t.worktrees.unconverted}</p>
              <PathList paths={state.opened.unconverted} />
            </>
          ) : null}
          <p className="muted">{t.worktrees.removeOnQuit}</p>
        </>
      ) : null}
      {state.phase === "error" ? (
        <div role="alert">
          <p className="error-text">{state.error.message}</p>
          {state.error.details ? <pre className="error-details">{state.error.details}</pre> : null}
        </div>
      ) : null}
    </Modal>
  );
}
