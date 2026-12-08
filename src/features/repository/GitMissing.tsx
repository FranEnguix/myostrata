import { useMainStore } from "../../app/store";
import { t } from "../../i18n/en-US";
import type { AppError } from "../../types/generated/AppError";

/** Shown when Git is missing or unsupported; never attempts an installation. */
export function GitMissing({ error }: { error: AppError }) {
  const init = useMainStore((s) => s.init);
  return (
    <main className="centered-screen">
      <img src="/app-icon.svg" alt="" width={72} height={72} />
      <h1>{t.git.missingTitle}</h1>
      <p className="readable">{error.message}</p>
      {error.details ? <p className="muted">{error.details}</p> : null}
      <button type="button" className="primary" onClick={() => void init(true)}>
        {t.git.checkAgain}
      </button>
    </main>
  );
}
