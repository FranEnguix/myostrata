import { useEffect } from "react";

import { t } from "../i18n/en-US";
import { GitMissing } from "../features/repository/GitMissing";
import { WelcomeScreen } from "../features/repository/WelcomeScreen";
import { useMainStore } from "./store";
import { Workspace } from "./Workspace";

export function App() {
  const environment = useMainStore((s) => s.environment);
  const fatalError = useMainStore((s) => s.fatalError);
  const session = useMainStore((s) => s.session);
  const init = useMainStore((s) => s.init);

  useEffect(() => {
    void init();
  }, [init]);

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
  return session ? <Workspace /> : <WelcomeScreen />;
}
