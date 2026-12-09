import { useEffect } from "react";

import { t } from "../i18n/en-US";
import { GitMissing } from "../features/repository/GitMissing";
import { WelcomeScreen } from "../features/repository/WelcomeScreen";
import { SettingsDialog } from "../features/settings/SettingsDialog";
import { QuitDialog } from "../features/worktrees/QuitDialog";
import { useMainStore } from "./store";
import { Workspace } from "./Workspace";

export function App() {
  const environment = useMainStore((s) => s.environment);
  const fatalError = useMainStore((s) => s.fatalError);
  const session = useMainStore((s) => s.session);
  const init = useMainStore((s) => s.init);
  const settingsSection = useMainStore((s) => s.settingsSection);
  const openSettings = useMainStore((s) => s.openSettings);

  useEffect(() => {
    void init();
  }, [init]);

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if ((event.ctrlKey || event.metaKey) && !event.altKey && event.key === ",") {
        event.preventDefault();
        openSettings();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [openSettings]);

  // Quitting is handled on every screen, including errors and loading.
  return (
    <>
      {screen()}
      <QuitDialog />
    </>
  );

  function screen() {
    if (fatalError) {
      return (
        <main className="centered-screen" role="alert">
          <h1>{t.app.name}</h1>
          <p>{fatalError.message}</p>
          <button type="button" onClick={() => void init(true)}>
            {t.common.retry}
          </button>
        </main>
      );
    }
    if (!environment) {
      return (
        <main className="centered-screen" aria-busy="true">
          <p>{t.common.loading}</p>
        </main>
      );
    }
    if (environment.gitError) {
      return <GitMissing error={environment.gitError} />;
    }
    return (
      <>
        {session ? <Workspace /> : <WelcomeScreen />}
        {settingsSection ? <SettingsDialog section={settingsSection} /> : null}
      </>
    );
  }
}
