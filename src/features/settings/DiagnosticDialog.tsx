import { useEffect, useState } from "react";

import { Modal } from "../../components/Modal";
import { t } from "../../i18n/en-US";
import { ipc, recentErrors, toAppError } from "../../services/ipc";

/**
 * The diagnostic report, shown in full before anything leaves the dialog. Nothing is sent: the
 * user copies it and decides where to paste it.
 */
export function DiagnosticDialog({ onClose }: { onClose: () => void }) {
  const [text, setText] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [status, setStatus] = useState<string | null>(null);
  useEffect(() => {
    let active = true;
    ipc.getDiagnosticReport(recentErrors()).then(
      (report) => {
        if (active) setText(report.text);
      },
      (failure: unknown) => {
        if (active) setError(toAppError(failure).message);
      },
    );
    return () => {
      active = false;
    };
  }, []);

  const copy = () => {
    if (text === null) return;
    setStatus(null);
    navigator.clipboard.writeText(text).then(
      () => setStatus(t.privacy.copied),
      (failure: unknown) => setError(toAppError(failure).message),
    );
  };
  const openIssues = () => {
    ipc.openOfficialLink("issues").catch((failure: unknown) => setError(toAppError(failure).message));
  };

  return (
    <Modal
      title={t.privacy.reportTitle}
      onClose={onClose}
      wide
      footer={
        <>
          <button type="button" onClick={copy} disabled={text === null}>
            {t.privacy.copyReport}
          </button>
          <button type="button" onClick={openIssues}>
            {t.privacy.openIssues}
          </button>
          <span className="toolbar-spacer" />
          <button type="button" onClick={onClose} data-autofocus>
            {t.common.close}
          </button>
        </>
      }
    >
      {t.privacy.reportNote.map((line) => (
        <p key={line}>{line}</p>
      ))}
      {error ? (
        <p className="error-text" role="alert">
          {error}
        </p>
      ) : null}
      {text === null ? (
        error ? null : (
          <p className="muted">{t.common.loading}</p>
        )
      ) : (
        <pre className="legal-text" tabIndex={0} aria-label={t.privacy.reportTitle}>
          {text}
        </pre>
      )}
      {status ? (
        <p className="muted" role="status">
          {status}
        </p>
      ) : null}
    </Modal>
  );
}
