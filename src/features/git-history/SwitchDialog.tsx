import { useEffect, useState } from "react";

import { useMainStore } from "../../app/store";
import { Modal } from "../../components/Modal";
import { PathList } from "../../components/PathList";
import { t } from "../../i18n/en-US";
import { ipc, toAppError } from "../../services/ipc";
import type { AppError } from "../../types/generated/AppError";
import type { SwitchBlocker } from "../../types/generated/SwitchBlocker";
import type { SwitchCheck } from "../../types/generated/SwitchCheck";

type Phase =
  | { phase: "checking" }
  | { phase: "ready"; check: SwitchCheck }
  | { phase: "switching"; check: SwitchCheck }
  | { phase: "failed"; check: SwitchCheck; error: AppError; currentRef: string | null }
  | { phase: "error"; error: AppError };

function branchName(refName: string): string {
  return refName.replace(/^refs\/heads\//, "");
}

function headLabel(check: SwitchCheck): string {
  if (check.currentRef) return branchName(check.currentRef);
  return check.currentCommit ? t.switchBranch.detached(check.currentCommit.slice(0, 7)) : "—";
}

function Blocker({ blocker }: { blocker: SwitchBlocker }) {
  const text = t.switchBranch.blockers;
  switch (blocker.kind) {
    case "missingBranch":
    case "noCommits":
    case "alreadyCurrent":
    case "sparseCheckout":
      return <li>{text[blocker.kind]}</li>;
    case "checkedOutElsewhere":
      return <li>{text.checkedOutElsewhere(blocker.path)}</li>;
    case "operationInProgress":
      return <li>{text.operationInProgress(blocker.operation)}</li>;
    default:
      return (
        <li>
          {text[blocker.kind]}
          <PathList paths={blocker.paths} />
        </li>
      );
  }
}

/** Confirms switching the open worktree to a local branch. */
export function SwitchDialog({
  refName,
  onClose,
  onOpenWorktree,
}: {
  refName: string;
  onClose: () => void;
  /** Offered instead when switching is blocked. */
  onOpenWorktree: (commit: string, label: string) => void;
}) {
  const sessionId = useMainStore((s) => s.session?.id);
  const refresh = useMainStore((s) => s.refresh);
  const [state, setState] = useState<Phase>({ phase: "checking" });
  const [attempt, setAttempt] = useState(0);
  const name = branchName(refName);

  useEffect(() => {
    if (!sessionId) return;
    let active = true;
    ipc.checkBranchSwitch(sessionId, refName).then(
      (check) => {
        if (active) setState({ phase: "ready", check });
      },
      (error: unknown) => {
        if (active) setState({ phase: "error", error: toAppError(error) });
      },
    );
    return () => {
      active = false;
    };
  }, [sessionId, refName, attempt]);

  const recheck = () => {
    setState({ phase: "checking" });
    setAttempt((n) => n + 1);
  };

  const confirm = async (check: SwitchCheck) => {
    if (!sessionId) return;
    setState({ phase: "switching", check });
    try {
      const outcome = await ipc.switchBranch(sessionId, refName);
      if (outcome.outcome === "switched") {
        onClose();
        useMainStore.setState({ notice: t.switchBranch.switched(name) });
      } else if (outcome.outcome === "blocked") {
        setState({ phase: "ready", check: outcome.check });
        return;
      } else {
        setState({ phase: "failed", check, error: outcome.error, currentRef: outcome.currentRef ?? null });
      }
      await refresh();
    } catch (error) {
      setState({ phase: "error", error: toAppError(error) });
    }
  };

  const busy = state.phase === "switching";
  const check = "check" in state ? state.check : null;
  const canSwitch = state.phase === "ready" && state.check.blockers.length === 0;
  const alternative = state.phase === "ready" && !canSwitch ? state.check.destinationCommit : null;

  return (
    <Modal
      title={t.switchBranch.title(name)}
      onClose={() => {
        if (!busy) onClose();
      }}
      footer={
        <>
          {state.phase === "failed" || state.phase === "error" || (state.phase === "ready" && !canSwitch) ? (
            <button type="button" onClick={recheck}>
              {t.switchBranch.recheck}
            </button>
          ) : null}
          {alternative ? (
            <button type="button" onClick={() => onOpenWorktree(alternative, name)}>
              {t.switchBranch.worktreeInstead}
            </button>
          ) : null}
          <span className="toolbar-spacer" />
          <button type="button" onClick={onClose} disabled={busy} data-autofocus>
            {t.common.cancel}
          </button>
          <button
            type="button"
            className="primary"
            disabled={!canSwitch}
            onClick={() => {
              if (state.phase === "ready") void confirm(state.check);
            }}
          >
            {busy ? t.switchBranch.switching : t.switchBranch.confirm}
          </button>
        </>
      }
    >
      {check ? (
        <dl className="switch-refs">
          <dt>{t.switchBranch.current}</dt>
          <dd>
            <code>{headLabel(check)}</code>
            {check.currentCommit ? <code className="short-hash">{check.currentCommit.slice(0, 7)}</code> : null}
          </dd>
          <dt>{t.switchBranch.destination}</dt>
          <dd>
            <code>{name}</code>
            {check.destinationCommit ? <code className="short-hash">{check.destinationCommit.slice(0, 7)}</code> : null}
          </dd>
        </dl>
      ) : null}
      <div role="status" aria-live="polite">
        {state.phase === "checking" ? <p className="muted">{t.switchBranch.checking}</p> : null}
        {state.phase === "switching" ? <p className="muted">{t.switchBranch.switching}</p> : null}
      </div>
      {state.phase === "ready" && canSwitch ? (
        <>
          <p>{t.switchBranch.effect(state.check.changedFiles)}</p>
          <p className="muted">{t.switchBranch.selectionKept}</p>
        </>
      ) : null}
      {state.phase === "ready" && !canSwitch ? (
        <div role="alert">
          <p>{t.switchBranch.blocked}</p>
          <ul className="blocker-list">
            {state.check.blockers.map((blocker, index) => (
              <Blocker key={`${blocker.kind}-${index}`} blocker={blocker} />
            ))}
          </ul>
          <p className="muted">{t.switchBranch.compareInstead}</p>
        </div>
      ) : null}
      {state.phase === "failed" ? (
        <div role="alert">
          <p className="error-text">{state.error.message}</p>
          {state.error.details ? <pre className="error-details">{state.error.details}</pre> : null}
          {state.currentRef ? <p>{t.switchBranch.nowOn(branchName(state.currentRef))}</p> : null}
        </div>
      ) : null}
      {state.phase === "error" ? (
        <p className="error-text" role="alert">
          {state.error.message}
        </p>
      ) : null}
    </Modal>
  );
}
