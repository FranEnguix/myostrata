import { useCallback, useRef, useState, type ReactNode } from "react";

import { Modal } from "../../components/Modal";
import { PathList } from "../../components/PathList";
import { t } from "../../i18n/en-US";
import { toAppError } from "../../services/ipc";
import type { ComparisonSide } from "../../types/generated/ComparisonSide";
import type { EditRequest } from "../../types/generated/EditRequest";
import type { EditorOutcome } from "../../types/generated/EditorOutcome";
import type { OpenedWorktree } from "../../types/generated/OpenedWorktree";

/** Asks the backend to open one side of the displayed file. */
export type OpenInEditor = (side: ComparisonSide, request: EditRequest, line: number | null) => Promise<EditorOutcome>;

interface Target {
  side: ComparisonSide;
  line: number | null;
}

type State =
  | { kind: "idle" }
  | { kind: "busy"; text: string }
  | { kind: "message"; text: string; error: boolean; chooseEditor: boolean }
  | { kind: "changed"; target: Target }
  | { kind: "historical"; target: Target; commit: string; label: string }
  | { kind: "worktree"; file: string; opened: OpenedWorktree };

function message(text: string, error = false, chooseEditor = false): State {
  return { kind: "message", text, error, chooseEditor };
}

/**
 * Opening compared files in the user's editor: `edit` starts a request and
 * `view` shows what follows (a status line, or a question that needs an
 * answer). `frozen` windows never offer the current file instead.
 */
export function useEditor(
  open: OpenInEditor,
  { frozen, onChooseEditor }: { frozen: boolean; onChooseEditor?: () => void },
): { edit: (side: "A" | "B", line: number | null) => void; busy: boolean; view: ReactNode } {
  const [state, setState] = useState<State>({ kind: "idle" });
  // Only the latest request may report back.
  const latest = useRef(0);

  const request = useCallback(
    (target: Target, kind: EditRequest, busyText: string) => {
      const id = ++latest.current;
      setState({ kind: "busy", text: busyText });
      open(target.side, kind, target.line).then(
        (outcome) => {
          if (id !== latest.current) return;
          switch (outcome.outcome) {
            case "opened":
              setState(
                outcome.worktree
                  ? { kind: "worktree", file: outcome.file, opened: outcome.worktree }
                  : message(t.editor.opened(outcome.file)),
              );
              break;
            case "changed":
              setState(frozen ? message(t.editor.changedFrozen) : { kind: "changed", target });
              break;
            case "missing":
              setState(message(t.editor.missing));
              break;
            case "staged":
              setState(message(t.editor.staged));
              break;
            case "historical":
              setState({ kind: "historical", target, commit: outcome.commit, label: outcome.label });
              break;
          }
        },
        (error: unknown) => {
          if (id !== latest.current) return;
          const problem = toAppError(error);
          setState(message(problem.message, true, problem.code === "EDITOR_UNAVAILABLE"));
        },
      );
    },
    [open, frozen],
  );

  const edit = useCallback(
    (side: "A" | "B", line: number | null) =>
      request({ side: side === "A" ? "base" : "target", line }, "displayed", t.editor.opening),
    [request],
  );
  const dismiss = () => {
    latest.current++;
    setState({ kind: "idle" });
  };

  let view: ReactNode = null;
  switch (state.kind) {
    case "idle":
      break;
    case "busy":
      view = (
        <p className="editor-status muted" role="status">
          {state.text}
        </p>
      );
      break;
    case "message":
      view = (
        <p className={`editor-status${state.error ? " error-text" : " muted"}`} role={state.error ? "alert" : "status"}>
          <span>{state.text}</span>
          {state.chooseEditor ? (
            onChooseEditor ? (
              <button type="button" className="link-button" onClick={onChooseEditor}>
                {t.editor.chooseEditor}
              </button>
            ) : (
              <span> {t.editor.chooseInMain}</span>
            )
          ) : null}
          <button type="button" className="link-button" onClick={dismiss} aria-label={t.editor.dismiss}>
            ×
          </button>
        </p>
      );
      break;
    case "changed":
      view = (
        <Modal
          title={t.editor.changedTitle}
          onClose={dismiss}
          footer={
            <>
              <span className="toolbar-spacer" />
              <button type="button" onClick={dismiss} data-autofocus>
                {t.common.cancel}
              </button>
              <button
                type="button"
                className="primary"
                onClick={() => request(state.target, "current", t.editor.opening)}
              >
                {t.editor.openCurrent}
              </button>
            </>
          }
        >
          <p>{t.editor.changed}</p>
        </Modal>
      );
      break;
    case "historical": {
      const name = `${state.label} (${state.commit.slice(0, 7)})`;
      view = (
        <Modal
          title={t.editor.historicalTitle(name)}
          onClose={dismiss}
          footer={
            <>
              <span className="toolbar-spacer" />
              <button type="button" onClick={dismiss} data-autofocus>
                {t.common.cancel}
              </button>
              <button
                type="button"
                className="primary"
                onClick={() => request(state.target, "worktree", t.editor.openingWorktree(name))}
              >
                {t.editor.historicalConfirm}
              </button>
            </>
          }
        >
          <p>{t.editor.historical}</p>
          {t.worktrees.intro.slice(2).map((paragraph) => (
            <p key={paragraph}>{paragraph}</p>
          ))}
        </Modal>
      );
      break;
    }
    case "worktree":
      view = (
        <Modal
          title={t.editor.openedTitle}
          onClose={dismiss}
          footer={
            <>
              <span className="toolbar-spacer" />
              <button type="button" onClick={dismiss} data-autofocus>
                {t.common.close}
              </button>
            </>
          }
        >
          <p>{t.editor.openedFrom}</p>
          <p>
            <code className="selectable-path">{state.file}</code>
          </p>
          <p>{state.opened.reused ? t.worktrees.reused : t.worktrees.created}</p>
          {state.opened.unconverted ? (
            <>
              <p className="warning-text">{t.worktrees.unconverted}</p>
              <PathList paths={state.opened.unconverted} />
            </>
          ) : null}
          <p className="muted">{t.worktrees.removeOnQuit}</p>
        </Modal>
      );
      break;
  }
  return { edit, busy: state.kind === "busy", view };
}
