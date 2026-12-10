import { useEffect, useState } from "react";

import { useMainStore } from "../../app/store";
import { Modal } from "../../components/Modal";
import { t } from "../../i18n/en-US";
import { ipc, toAppError } from "../../services/ipc";
import type { AppError } from "../../types/generated/AppError";
import type { FetchResult } from "../../types/generated/FetchResult";
import type { RefUpdate } from "../../types/generated/RefUpdate";
import type { RemoteDto } from "../../types/generated/RemoteDto";

type Phase =
  | { phase: "loading" }
  | { phase: "ready"; error?: AppError }
  | { phase: "fetching"; remote: string }
  | { phase: "done"; result: FetchResult };

/** `refs/remotes/origin/main` → `origin/main`, `refs/tags/v1` → `v1`. */
function shortRef(refName: string): string {
  return refName.replace(/^refs\/(remotes|tags|heads)\//, "");
}

function short(id: string | null | undefined): string {
  return id ? id.slice(0, 7) : "";
}

function Update({ update }: { update: RefUpdate }) {
  const range =
    update.old && update.new ? `${short(update.old)} → ${short(update.new)}` : short(update.new ?? update.old);
  return (
    <li className={`ref-update ref-update-${update.change}`}>
      <code>{shortRef(update.refName)}</code>
      <span className="ref-update-change">{t.fetch.changes[update.change]}</span>
      {range ? <code className="short-hash">{range}</code> : null}
    </li>
  );
}

/** Picks a remote and fetches it into its remote-tracking refs. */
export function FetchDialog({ onClose }: { onClose: () => void }) {
  const sessionId = useMainStore((s) => s.session?.id);
  const refresh = useMainStore((s) => s.refresh);
  const recordFetch = useMainStore((s) => s.recordFetch);
  const openSettings = useMainStore((s) => s.openSettings);
  const [remotes, setRemotes] = useState<RemoteDto[]>([]);
  const [chosen, setChosen] = useState<string | null>(null);
  const [state, setState] = useState<Phase>({ phase: "loading" });

  useEffect(() => {
    if (!sessionId) return;
    let active = true;
    ipc.listRemotes(sessionId).then(
      (found) => {
        if (!active) return;
        setRemotes(found);
        const usable = found.filter((r) => !r.problem);
        setChosen((usable.find((r) => r.name === "origin") ?? usable[0])?.name ?? null);
        setState({ phase: "ready" });
      },
      (error: unknown) => {
        if (active) setState({ phase: "ready", error: toAppError(error) });
      },
    );
    return () => {
      active = false;
    };
  }, [sessionId]);

  const fetchChosen = async () => {
    if (!sessionId || !chosen) return;
    setState({ phase: "fetching", remote: chosen });
    try {
      const result = await ipc.fetchRemote(sessionId, chosen);
      setState({ phase: "done", result });
      recordFetch(chosen, true);
      await refresh();
    } catch (error) {
      const failure = toAppError(error);
      setState({ phase: "ready", error: failure });
      if (failure.code !== "CANCELLED") recordFetch(chosen, false);
    }
  };

  const fetching = state.phase === "fetching";
  const error = state.phase === "ready" ? state.error : undefined;
  const updates = state.phase === "done" ? state.result.updates : [];

  return (
    <Modal
      title={t.fetch.title}
      onClose={() => {
        if (!fetching) onClose();
      }}
      footer={
        <>
          <span className="toolbar-spacer" />
          {fetching ? (
            <button type="button" onClick={() => void ipc.cancelFetch()}>
              {t.fetch.stop}
            </button>
          ) : (
            <button type="button" onClick={onClose} data-autofocus={state.phase === "done" ? true : undefined}>
              {state.phase === "done" ? t.common.close : t.common.cancel}
            </button>
          )}
          <button
            type="button"
            className="primary"
            disabled={fetching || state.phase === "loading" || !chosen}
            onClick={() => void fetchChosen()}
          >
            {state.phase === "done" || error ? t.fetch.again : t.fetch.confirm}
          </button>
        </>
      }
    >
      <p>{t.fetch.explanation}</p>
      {state.phase === "loading" ? <p className="muted">{t.fetch.loading}</p> : null}
      {state.phase !== "loading" && remotes.length === 0 && !error ? <p>{t.fetch.noRemotes}</p> : null}
      {remotes.length > 0 ? (
        <fieldset className="remote-list" disabled={fetching}>
          <legend>{t.fetch.remote}</legend>
          {remotes.map((remote) => {
            const id = `remote-${remote.name}`;
            return (
              <div key={remote.name} className="remote-option">
                <input
                  type="radio"
                  id={id}
                  name="remote"
                  value={remote.name}
                  checked={chosen === remote.name}
                  disabled={Boolean(remote.problem)}
                  aria-describedby={`${id}-details`}
                  onChange={() => setChosen(remote.name)}
                  data-autofocus={chosen === remote.name ? true : undefined}
                />
                <label htmlFor={id}>
                  <strong>{remote.name}</strong>{" "}
                  <span className="remote-transport">
                    {remote.transport ? t.fetch.transports[remote.transport] : t.fetch.refused}
                  </span>
                </label>
                <div id={`${id}-details`} className="remote-details">
                  <code className="remote-url">{remote.url}</code>
                  {remote.problem ? <p className="error-text">{remote.problem}</p> : null}
                </div>
              </div>
            );
          })}
        </fieldset>
      ) : null}
      <p className="muted">{t.fetch.signIn}</p>
      <div role="status" aria-live="polite">
        {state.phase === "fetching" ? <p>{t.fetch.fetching(state.remote)}</p> : null}
        {state.phase === "done" ? (
          <p>
            {updates.length === 0
              ? t.fetch.upToDate(state.result.remote)
              : t.fetch.done(state.result.remote, updates.length)}
          </p>
        ) : null}
      </div>
      {updates.length > 0 ? (
        <ul className="ref-updates">
          {updates.map((update) => (
            <Update key={update.refName} update={update} />
          ))}
        </ul>
      ) : null}
      {updates.some((u) => u.change === "rejected") ? <p className="muted">{t.fetch.rejectedHint}</p> : null}
      {state.phase === "done" && state.result.tokenScope ? (
        <p className="muted">{t.fetch.tokenUsed(state.result.tokenScope)}</p>
      ) : null}
      {error ? (
        <div role="alert">
          <p className="error-text">{error.code === "CANCELLED" ? t.fetch.cancelled : error.message}</p>
          {error.details && error.code !== "CANCELLED" ? <pre className="error-details">{error.details}</pre> : null}
          {error.code === "AUTHENTICATION_REQUIRED" ? (
            <button
              type="button"
              onClick={() => {
                onClose();
                openSettings("accounts");
              }}
            >
              {t.fetch.openAccounts}
            </button>
          ) : null}
        </div>
      ) : null}
    </Modal>
  );
}
