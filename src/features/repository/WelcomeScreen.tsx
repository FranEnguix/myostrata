import { open } from "@tauri-apps/plugin-dialog";

import { useMainStore } from "../../app/store";
import { t } from "../../i18n/en-US";

function folderName(path: string): string {
  const parts = path.split(/[\\/]/).filter(Boolean);
  return parts[parts.length - 1] ?? path;
}

export async function pickAndOpenRepository(): Promise<void> {
  const chosen = await open({ directory: true, multiple: false, title: t.welcome.openRepository });
  if (typeof chosen === "string") {
    await useMainStore.getState().openRepository(chosen);
  }
}

export function WelcomeScreen() {
  const settings = useMainStore((s) => s.settings);
  const opening = useMainStore((s) => s.opening);
  const openError = useMainStore((s) => s.openError);
  const openRepository = useMainStore((s) => s.openRepository);
  const forgetRecent = useMainStore((s) => s.forgetRecent);
  const notice = useMainStore((s) => s.notice);
  const dismissNotice = useMainStore((s) => s.dismissNotice);
  const recent = settings?.recentRepositories ?? [];

  return (
    <main className="welcome">
      <header className="welcome-header">
        <img src="/app-icon.svg" alt="" width={64} height={64} />
        <div>
          <h1>{t.app.name}</h1>
          <p className="muted">{t.app.tagline}</p>
        </div>
      </header>

      {notice ? (
        <div className="notice" role="status">
          <span>{notice}</span>
          <button type="button" onClick={dismissNotice}>
            {t.common.close}
          </button>
        </div>
      ) : null}

      <section className="welcome-actions">
        <button
          type="button"
          className="primary large"
          disabled={opening}
          onClick={() => void pickAndOpenRepository()}
        >
          {opening ? t.common.loading : t.welcome.openRepository}
        </button>
        <p className="muted">{t.welcome.openHint}</p>
        <button type="button" title={t.settings.openHint} onClick={() => useMainStore.getState().openSettings()}>
          {t.settings.open}
        </button>
        <button
          type="button"
          title={t.welcome.connectGitHubHint}
          onClick={() => useMainStore.getState().openSettings("accounts")}
        >
          {t.welcome.connectGitHub}
        </button>
        {openError ? (
          <p className="error-text" role="alert">
            {openError.message}
          </p>
        ) : null}
      </section>

      <section className="welcome-recent" aria-labelledby="recent-heading">
        <div className="section-heading">
          <h2 id="recent-heading">{t.welcome.recent}</h2>
          {recent.length > 0 ? (
            <button type="button" className="link" onClick={() => void forgetRecent(null)}>
              {t.welcome.clearRecent}
            </button>
          ) : null}
        </div>
        {recent.length === 0 ? (
          <p className="muted">{t.welcome.noRecent}</p>
        ) : (
          <ul className="recent-list">
            {recent.map((path) => (
              <li key={path}>
                <button
                  type="button"
                  className="recent-open"
                  disabled={opening}
                  onClick={() => void openRepository(path)}
                  title={path}
                >
                  <span className="recent-name">{folderName(path)}</span>
                  <span className="recent-path">{path}</span>
                </button>
                <button
                  type="button"
                  className="icon-button"
                  aria-label={t.welcome.removeRecent(folderName(path))}
                  onClick={() => void forgetRecent(path)}
                >
                  ×
                </button>
              </li>
            ))}
          </ul>
        )}
      </section>
    </main>
  );
}
