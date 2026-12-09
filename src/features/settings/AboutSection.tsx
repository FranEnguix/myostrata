import { useEffect, useId, useState } from "react";

import { useMainStore } from "../../app/store";
import { Modal } from "../../components/Modal";
import { t } from "../../i18n/en-US";
import { ipc, toAppError } from "../../services/ipc";
import type { LegalDocument } from "../../types/generated/LegalDocument";
import type { OfficialLink } from "../../types/generated/OfficialLink";
import type { UpdateCheck } from "../../types/generated/UpdateCheck";

const REPOSITORY = "https://github.com/FranEnguix/myostrata";
const LINKS: { link: OfficialLink; label: string; url: string }[] = [
  { link: "repository", label: t.about.repository, url: REPOSITORY },
  { link: "issues", label: t.about.issues, url: `${REPOSITORY}/issues` },
  { link: "releases", label: t.about.releases, url: `${REPOSITORY}/releases` },
];
const DOCUMENTS: LegalDocument[] = ["license", "notice", "thirdParty"];

/** One of the license texts Myostrata ships, read from the application itself. */
function LegalDialog({ document, onClose }: { document: LegalDocument; onClose: () => void }) {
  const [text, setText] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    let active = true;
    ipc.getLegalText(document).then(
      (value) => {
        if (active) setText(value);
      },
      (failure: unknown) => {
        if (active) setError(toAppError(failure).message);
      },
    );
    return () => {
      active = false;
    };
  }, [document]);
  return (
    <Modal
      title={t.about.documents[document]}
      onClose={onClose}
      wide
      footer={
        <>
          <span className="toolbar-spacer" />
          <button type="button" onClick={onClose} data-autofocus>
            {t.common.close}
          </button>
        </>
      }
    >
      {error ? (
        <p className="error-text" role="alert">
          {error}
        </p>
      ) : text === null ? (
        <p className="muted">{t.common.loading}</p>
      ) : (
        <pre className="legal-text" tabIndex={0}>
          {text}
        </pre>
      )}
    </Modal>
  );
}

type Check =
  | { state: "idle" }
  | { state: "checking" }
  | { state: "done"; result: UpdateCheck }
  | { state: "error"; message: string };

export function AboutSection() {
  const version = useMainStore((s) => s.environment?.appVersion ?? "");
  const ids = useId();
  const [document, setDocument] = useState<LegalDocument | null>(null);
  const [check, setCheck] = useState<Check>({ state: "idle" });
  const [linkError, setLinkError] = useState<string | null>(null);

  const checkNow = () => {
    setCheck({ state: "checking" });
    ipc.checkForUpdates().then(
      (result) => setCheck({ state: "done", result }),
      (failure: unknown) => setCheck({ state: "error", message: toAppError(failure).message }),
    );
  };

  let checkText: string | null = null;
  if (check.state === "checking") checkText = t.about.checking;
  if (check.state === "error") checkText = check.message;
  if (check.state === "done") {
    const { latest, newer } = check.result;
    checkText = !latest ? t.about.none : newer ? t.about.available(latest) : t.about.latest(latest);
  }

  return (
    <>
      <section className="settings-group about-identity" aria-label={t.settings.sections.about}>
        <p className="about-name">
          <img src="/app-icon.svg" alt="" width={40} height={40} />
          <span>
            <strong>{t.app.name}</strong>
            <br />
            <span className="muted">{t.app.tagline}</span>
          </span>
        </p>
        <p>{t.about.version(version)}</p>
        <p>{t.about.maintainer}</p>
        <p>{t.about.license}</p>
      </section>
      <section className="settings-group" aria-labelledby={`${ids}-texts`}>
        <h3 id={`${ids}-texts`}>{t.about.texts}</h3>
        <div className="button-row">
          {DOCUMENTS.map((item) => (
            <button key={item} type="button" onClick={() => setDocument(item)}>
              {t.about.documents[item]}
            </button>
          ))}
        </div>
      </section>
      <section className="settings-group" aria-labelledby={`${ids}-links`}>
        <h3 id={`${ids}-links`}>{t.about.links}</h3>
        <div className="button-row">
          {LINKS.map(({ link, label, url }) => (
            <button
              key={link}
              type="button"
              title={t.about.linkHint(url)}
              onClick={() => {
                setLinkError(null);
                ipc.openOfficialLink(link).catch((failure: unknown) => setLinkError(toAppError(failure).message));
              }}
            >
              {label}
            </button>
          ))}
        </div>
        <p className="hint">
          <code className="selectable-path">{REPOSITORY}</code>
        </p>
        {linkError ? (
          <p className="error-text" role="alert">
            {linkError}
          </p>
        ) : null}
      </section>
      <section className="settings-group" aria-labelledby={`${ids}-updates`}>
        <h3 id={`${ids}-updates`}>{t.about.updates}</h3>
        <button type="button" onClick={checkNow} disabled={check.state === "checking"}>
          {t.about.check}
        </button>
        <p className="hint">{t.about.checkNote}</p>
        {checkText ? (
          <p
            className={check.state === "error" ? "error-text" : undefined}
            role={check.state === "error" ? "alert" : "status"}
          >
            {checkText}
          </p>
        ) : null}
      </section>
      {document ? <LegalDialog document={document} onClose={() => setDocument(null)} /> : null}
    </>
  );
}
