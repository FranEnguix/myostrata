import { ask } from "@tauri-apps/plugin-dialog";
import { useEffect, useId, useState, type FormEvent } from "react";

import { t } from "../../i18n/en-US";
import { ipc, toAppError } from "../../services/ipc";
import type { AccountsDto } from "../../types/generated/AccountsDto";
import type { AppError } from "../../types/generated/AppError";
import type { SignInSetup } from "../../types/generated/SignInSetup";
import type { TokenAccount } from "../../types/generated/TokenAccount";

const DEFAULT_USERNAME = "x-access-token";
const dateFormat = new Intl.DateTimeFormat(undefined, { dateStyle: "medium", timeStyle: "short" });

function ErrorMessage({ error }: { error: AppError }) {
  return (
    <div role="alert">
      <p className="error-text">{error.message}</p>
      {error.details ? <pre className="error-details">{error.details}</pre> : null}
    </div>
  );
}

function isHelperOf(helper: string, kind: "gcm" | "gh"): boolean {
  const lower = helper.toLowerCase();
  return kind === "gh"
    ? lower.includes("gh auth git-credential")
    : lower === "manager" || lower === "manager-core" || lower.includes("git-credential-manager");
}

/** Browser sign-in through the user's Git Credential Manager, and what Git already uses. */
function GitSetup() {
  const headingId = useId();
  const [setup, setSetup] = useState<SignInSetup | null>(null);
  const [checking, setChecking] = useState(true);
  const [attempt, setAttempt] = useState(0);
  const [error, setError] = useState<AppError | null>(null);
  const [signingIn, setSigningIn] = useState(false);

  useEffect(() => {
    let active = true;
    ipc.detectSignIn().then(
      (found) => {
        if (!active) return;
        setSetup(found);
        setChecking(false);
      },
      (failure: unknown) => {
        if (!active) return;
        setError(toAppError(failure));
        setChecking(false);
      },
    );
    return () => {
      active = false;
    };
  }, [attempt]);

  const checkAgain = () => {
    setChecking(true);
    setError(null);
    setAttempt((n) => n + 1);
  };

  const showAccounts = (accounts: string[]) =>
    setSetup((current) => (current?.gcm ? { ...current, gcm: { ...current.gcm, accounts } } : current));

  const signIn = async (account: string | null) => {
    setSigningIn(true);
    setError(null);
    try {
      showAccounts(await ipc.signInWithBrowser(account));
    } catch (failure) {
      const appError = toAppError(failure);
      if (appError.code !== "CANCELLED") setError(appError);
    } finally {
      setSigningIn(false);
    }
  };

  const signOut = async (account: string) => {
    const confirmed = await ask(t.accounts.confirmSignOut(account), { title: t.app.name, kind: "warning" });
    if (!confirmed) return;
    setError(null);
    try {
      showAccounts(await ipc.signOutOfCredentialManager(account));
    } catch (failure) {
      setError(toAppError(failure));
    }
  };

  const gcm = setup?.gcm ?? null;
  const others = setup?.helpers.filter((h) => !isHelperOf(h, "gcm") && !isHelperOf(h, "gh")) ?? [];

  return (
    <section className="settings-group" aria-labelledby={headingId}>
      <h3 id={headingId}>{t.accounts.setupTitle}</h3>
      {checking ? <p className="muted">{t.accounts.checking}</p> : null}
      {gcm ? (
        <>
          <p>
            <strong>{t.accounts.gcm(gcm.version)}</strong>{" "}
            {gcm.configured ? t.accounts.gcmConfigured : t.accounts.gcmNotConfigured}
          </p>
          {gcm.accounts.length > 0 ? (
            <ul className="account-list">
              {gcm.accounts.map((account) => (
                <li key={account} className="account-row">
                  <div>
                    <strong>{t.accounts.provider("github.com")}</strong> · {account}
                    <div className="muted">
                      {t.accounts.methodBrowser} · {t.accounts.gcmAccount}
                    </div>
                  </div>
                  <div className="account-actions">
                    <button
                      type="button"
                      disabled={signingIn || !gcm.browserSignIn}
                      onClick={() => void signIn(account)}
                    >
                      {t.accounts.signInAgain}
                    </button>
                    <button
                      type="button"
                      disabled={signingIn}
                      title={t.accounts.signOutHint}
                      onClick={() => void signOut(account)}
                    >
                      {t.accounts.signOut}
                    </button>
                  </div>
                </li>
              ))}
            </ul>
          ) : null}
          {gcm.browserSignIn ? (
            <>
              <button type="button" className="primary" disabled={signingIn} onClick={() => void signIn(null)}>
                {t.accounts.signIn}
              </button>
              <p className="muted">{t.accounts.broaderPermissions}</p>
            </>
          ) : (
            <p>{t.accounts.gcmNoBrowser}</p>
          )}
        </>
      ) : null}
      {setup?.githubCli ? <p>{t.accounts.githubCli}</p> : null}
      {setup && !gcm?.browserSignIn && !setup.githubCli ? <p>{t.accounts.noBrowserSignIn}</p> : null}
      {others.length > 0 ? (
        <p className="muted">
          {t.accounts.otherHelpers} {others.map((helper) => `“${helper}”`).join(", ")}
        </p>
      ) : null}
      <div role="status" aria-live="polite">
        {signingIn ? (
          <p>
            {t.accounts.signingIn}{" "}
            <button type="button" onClick={() => void ipc.cancelSignIn()}>
              {t.accounts.stopSignIn}
            </button>
          </p>
        ) : null}
      </div>
      {error ? <ErrorMessage error={error} /> : null}
      <button type="button" disabled={checking || signingIn} onClick={checkAgain}>
        {t.accounts.checkAgain}
      </button>
    </section>
  );
}

function scopeOf(account: TokenAccount): string {
  return account.repository ? `${account.host}/${account.repository}` : account.host;
}

function statusOf(account: TokenAccount): string {
  const when = account.usedAtMs ? dateFormat.format(new Date(account.usedAtMs)) : "";
  switch (account.status) {
    case "accepted":
      return t.accounts.status.accepted(when);
    case "rejected":
      return t.accounts.status.rejected(when);
    default:
      return t.accounts.status.unused;
  }
}

/** Adds a token, or replaces the one of `initial`'s scope. The token is dropped once saved. */
function TokenForm({
  initial,
  secureStorage,
  onSaved,
  onCancel,
}: {
  initial: TokenAccount | null;
  secureStorage: boolean;
  onSaved: () => void;
  onCancel: () => void;
}) {
  const ids = useId();
  const [host, setHost] = useState(initial?.host ?? "github.com");
  const [repository, setRepository] = useState(initial?.repository ?? "");
  const [username, setUsername] = useState(initial && initial.username !== DEFAULT_USERNAME ? initial.username : "");
  const [token, setToken] = useState("");
  const [sessionOnly, setSessionOnly] = useState(!secureStorage || initial?.storage === "session");
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<AppError | null>(null);

  const save = async (forSession: boolean) => {
    setSaving(true);
    setError(null);
    try {
      await ipc.saveToken({ host, repository, username, token, sessionOnly: sessionOnly || forSession });
      setToken("");
      onSaved();
    } catch (failure) {
      setError(toAppError(failure));
      setSaving(false);
    }
  };

  const submit = (event: FormEvent) => {
    event.preventDefault();
    void save(false);
  };

  return (
    <form
      className="token-form"
      onSubmit={submit}
      aria-label={initial ? t.accounts.replaceTitle(scopeOf(initial)) : t.accounts.addTitle}
    >
      <h4>{initial ? t.accounts.replaceTitle(scopeOf(initial)) : t.accounts.addTitle}</h4>
      <label htmlFor={`${ids}-host`}>{t.accounts.host}</label>
      <input
        id={`${ids}-host`}
        value={host}
        disabled={Boolean(initial)}
        required
        autoComplete="off"
        spellCheck={false}
        onChange={(e) => setHost(e.target.value)}
      />
      <label htmlFor={`${ids}-repository`}>{t.accounts.repository}</label>
      <div>
        <input
          id={`${ids}-repository`}
          value={repository}
          disabled={Boolean(initial)}
          placeholder="owner/name"
          autoComplete="off"
          spellCheck={false}
          aria-describedby={`${ids}-repository-hint`}
          onChange={(e) => setRepository(e.target.value)}
        />
        <div id={`${ids}-repository-hint`} className="muted">
          {t.accounts.repositoryHint}
        </div>
      </div>
      <label htmlFor={`${ids}-username`}>{t.accounts.username}</label>
      <input
        id={`${ids}-username`}
        value={username}
        placeholder={t.accounts.usernameHint}
        autoComplete="off"
        spellCheck={false}
        onChange={(e) => setUsername(e.target.value)}
      />
      <label htmlFor={`${ids}-token`}>{t.accounts.token}</label>
      <input
        id={`${ids}-token`}
        type="password"
        value={token}
        required
        autoComplete="off"
        spellCheck={false}
        onChange={(e) => setToken(e.target.value)}
      />
      <p className="muted token-advice">{t.accounts.tokenAdvice}</p>
      <label className="checkbox-row">
        <input
          type="checkbox"
          checked={sessionOnly}
          disabled={!secureStorage}
          onChange={(e) => setSessionOnly(e.target.checked)}
        />
        {t.accounts.sessionOnly}
      </label>
      {error ? (
        <div className="token-error">
          <ErrorMessage error={error} />
          {error.code === "SECURE_STORAGE_UNAVAILABLE" && !sessionOnly ? (
            <button type="button" disabled={saving} onClick={() => void save(true)}>
              {t.accounts.saveForSession}
            </button>
          ) : null}
        </div>
      ) : null}
      <div className="form-actions">
        <button
          type="button"
          onClick={() => {
            setToken("");
            onCancel();
          }}
        >
          {t.common.cancel}
        </button>
        <button type="submit" className="primary" disabled={saving || !token.trim() || !host.trim()}>
          {saving ? t.accounts.saving : t.accounts.save}
        </button>
      </div>
    </form>
  );
}

/** Personal access tokens saved in Myostrata. */
function Tokens() {
  const headingId = useId();
  const [accounts, setAccounts] = useState<AccountsDto | null>(null);
  const [error, setError] = useState<AppError | null>(null);
  const [editing, setEditing] = useState<TokenAccount | "new" | null>(null);
  const [version, setVersion] = useState(0);

  useEffect(() => {
    let active = true;
    ipc.getAccounts().then(
      (found) => {
        if (active) setAccounts(found);
      },
      (failure: unknown) => {
        if (active) setError(toAppError(failure));
      },
    );
    return () => {
      active = false;
    };
  }, [version]);

  const reload = () => setVersion((n) => n + 1);

  const remove = async (account: TokenAccount) => {
    const confirmed = await ask(t.accounts.confirmRemove(scopeOf(account)), { title: t.app.name, kind: "warning" });
    if (!confirmed) return;
    try {
      await ipc.removeToken(account.id);
      setError(null);
      reload();
    } catch (failure) {
      setError(toAppError(failure));
    }
  };

  const secureStorage = !accounts?.secureStorageProblem;

  return (
    <section className="settings-group" aria-labelledby={headingId}>
      <h3 id={headingId}>{t.accounts.tokensTitle}</h3>
      {accounts && !secureStorage ? <p className="muted">{t.accounts.noSecureStorage}</p> : null}
      {accounts && accounts.tokens.length === 0 ? <p className="muted">{t.accounts.noTokens}</p> : null}
      {accounts && accounts.tokens.length > 0 ? (
        <ul className="account-list">
          {accounts.tokens.map((account) => (
            <li key={account.id} className="account-row">
              <div>
                <strong>{t.accounts.provider(account.host)}</strong> ·{" "}
                {account.repository ?? t.accounts.allRepositories(account.host)}
                <div className="muted">
                  {t.accounts.notVerified} · {t.accounts.methodToken} · {t.accounts.storage[account.storage]}
                </div>
                <div className={account.status === "rejected" ? "error-text" : "muted"}>{statusOf(account)}</div>
              </div>
              <div className="account-actions">
                <button type="button" disabled={editing !== null} onClick={() => setEditing(account)}>
                  {t.accounts.replace}
                </button>
                <button type="button" onClick={() => void remove(account)}>
                  {t.accounts.remove}
                </button>
              </div>
            </li>
          ))}
        </ul>
      ) : null}
      {error ? <ErrorMessage error={error} /> : null}
      {editing ? (
        <TokenForm
          initial={editing === "new" ? null : editing}
          secureStorage={secureStorage}
          onSaved={() => {
            setEditing(null);
            reload();
          }}
          onCancel={() => setEditing(null)}
        />
      ) : (
        <button type="button" disabled={!accounts} onClick={() => setEditing("new")}>
          {t.accounts.addToken}
        </button>
      )}
    </section>
  );
}

/** Settings → Accounts. */
export function AccountsSection() {
  return (
    <>
      <p>{t.accounts.intro}</p>
      <GitSetup />
      <Tokens />
    </>
  );
}
