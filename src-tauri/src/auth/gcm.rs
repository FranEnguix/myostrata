//! Browser sign-in through Git Credential Manager, and what the user's Git
//! setup already provides.
//!
//! Myostrata implements no OAuth flow and never sees a password. It runs
//! the user's installed Git Credential Manager through Git
//! (`git credential-manager`, from a folder where no repository can be
//! found), after checking GCM's own help for `github login --browser`. GCM
//! opens the system browser, where two-factor authentication and single
//! sign-on happen, and keeps the result in its own credential store; fetch
//! then uses it through the user's Git configuration. Nothing here runs at
//! startup or contacts a server, except `login` when the user asks for it.

use std::sync::Arc;
use std::time::Duration;

use serde::Serialize;
use tokio_util::sync::CancellationToken;
use ts_rs::TS;

use super::https_target;
use crate::error::{AppError, AppResult, ErrorCode};
use crate::git::command::classify_failure;
use crate::git::{split_nul, GitRuntime};

/// Longest the user may take to finish signing in in the browser.
const SIGN_IN_TIMEOUT: Duration = Duration::from_secs(15 * 60);
/// Limit for local GCM queries.
const QUERY_TIMEOUT: Duration = Duration::from_secs(30);
/// The user's environment GCM needs: its own settings, the desktop session
/// for the browser and dialogs, and credential stores on Linux.
const GCM_ENV: &[&str] = &[
    "DISPLAY",
    "WAYLAND_DISPLAY",
    "XAUTHORITY",
    "DBUS_SESSION_BUS_ADDRESS",
    "XDG_RUNTIME_DIR",
    "XDG_DATA_HOME",
    "XDG_CACHE_HOME",
    "XDG_CURRENT_DESKTOP",
    "BROWSER",
    "GNUPGHOME",
    "PASSWORD_STORE_DIR",
    "GCM_CREDENTIAL_STORE",
    "GCM_PLAINTEXT_STORE_PATH",
    "GCM_DPAPI_STORE_PATH",
    "GCM_GPG_PATH",
    "GCM_GITHUB_AUTHMODES",
];

/// Installed Git Credential Manager.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct GcmInfo {
    pub version: String,
    /// Its help lists `github login --browser`.
    pub browser_sign_in: bool,
    /// One of the user's or system's credential helpers runs it.
    pub configured: bool,
    /// GitHub.com accounts it has credentials for.
    pub accounts: Vec<String>,
}

/// What the user's Git setup provides for signing in to GitHub.com.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct SignInSetup {
    #[ts(optional = nullable)]
    pub gcm: Option<GcmInfo>,
    /// Credential helpers from the user's and system's configuration that
    /// apply to GitHub.com, in the order Git asks them.
    pub helpers: Vec<String>,
    /// One of them is GitHub CLI (`gh auth git-credential`).
    pub github_cli: bool,
}

/// Whether a helper value runs Git Credential Manager.
fn is_gcm(helper: &str) -> bool {
    let lower = helper.to_ascii_lowercase();
    lower == "manager" || lower == "manager-core" || lower.contains("git-credential-manager")
}

/// The helpers Git would ask for `https://github.com`, from `config -z
/// --show-scope --get-regexp` output of the trusted scopes: an empty value
/// clears the ones before it.
fn effective_helpers(output: &[u8]) -> Vec<String> {
    let records: Vec<String> = split_nul(output)
        .map(|r| String::from_utf8_lossy(r).into_owned())
        .collect();
    let mut helpers = Vec::new();
    for pair in records.chunks(2).filter(|pair| pair.len() == 2) {
        if !matches!(pair[0].as_str(), "system" | "global") {
            continue;
        }
        let (key, value) = pair[1].split_once('\n').unwrap_or((&pair[1], ""));
        let Some(url) = key
            .strip_prefix("credential.")
            .and_then(|k| k.strip_suffix("helper"))
        else {
            continue;
        };
        let url = url.strip_suffix('.').unwrap_or(url);
        let applies = url.is_empty()
            || https_target(url).is_some_and(|t| t.host == "github.com" && t.path.is_empty());
        if !applies {
            continue;
        }
        if value.is_empty() {
            helpers.clear();
        } else {
            helpers.push(value.to_owned());
        }
    }
    helpers
}

/// A GitHub user name as GCM prints it.
fn valid_account(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 100
        && !name.starts_with('-')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '@'))
}

fn gcm_command(runtime: &Arc<GitRuntime>) -> crate::git::command::GitCommand {
    runtime
        .global_command()
        .outside_repositories()
        .network_env(GCM_ENV)
}

/// GitHub.com accounts GCM has credentials for. Reads GCM's local store.
async fn accounts(runtime: &Arc<GitRuntime>, cancel: &CancellationToken) -> AppResult<Vec<String>> {
    let output = gcm_command(runtime)
        .args(["credential-manager", "github", "list", "--no-ui"])
        .timeout(QUERY_TIMEOUT)
        .cancel_token(cancel.clone())
        .run_success()
        .await?;
    Ok(String::from_utf8_lossy(&output)
        .lines()
        .map(str::trim)
        .filter(|name| valid_account(name))
        .map(str::to_owned)
        .collect())
}

/// Reads the setup: the trusted credential helpers, and Git Credential
/// Manager's version, capabilities and accounts. Local only.
pub async fn detect(
    runtime: &Arc<GitRuntime>,
    cancel: &CancellationToken,
) -> AppResult<SignInSetup> {
    let config = runtime
        .global_command()
        .outside_repositories()
        .args([
            "config",
            "-z",
            "--show-scope",
            "--get-regexp",
            r"^credential\..*helper$",
        ])
        .cancel_token(cancel.clone())
        .run()
        .await?;
    let helpers = match config.exit_code {
        Some(0) => effective_helpers(&config.stdout),
        Some(1) => Vec::new(),
        _ => return Err(classify_failure(&config)),
    };
    let github_cli = helpers.iter().any(|h| h.contains("gh auth git-credential"));
    let configured = helpers.iter().any(|h| is_gcm(h));

    let version = gcm_command(runtime)
        .args(["credential-manager", "--version"])
        .timeout(QUERY_TIMEOUT)
        .cancel_token(cancel.clone())
        .run()
        .await?;
    let gcm = if version.success() {
        let help = gcm_command(runtime)
            .args(["credential-manager", "github", "login", "--help"])
            .timeout(QUERY_TIMEOUT)
            .cancel_token(cancel.clone())
            .run()
            .await?;
        let browser_sign_in =
            help.success() && String::from_utf8_lossy(&help.stdout).contains("--browser");
        Some(GcmInfo {
            version: String::from_utf8_lossy(&version.stdout)
                .lines()
                .next()
                .unwrap_or("")
                .split('+')
                .next()
                .unwrap_or("")
                .trim()
                .to_owned(),
            browser_sign_in,
            configured,
            accounts: accounts(runtime, cancel).await.unwrap_or_default(),
        })
    } else {
        None
    };
    Ok(SignInSetup {
        gcm,
        helpers,
        github_cli,
    })
}

/// Signs in to GitHub.com in the system browser through GCM, or signs in
/// again as `account`. Returns the accounts GCM knows afterwards.
pub async fn sign_in(
    runtime: &Arc<GitRuntime>,
    account: Option<&str>,
    cancel: &CancellationToken,
) -> AppResult<Vec<String>> {
    let mut args = vec!["credential-manager", "github", "login", "--browser"];
    if let Some(account) = account {
        if !valid_account(account) {
            return Err(AppError::invalid_argument(
                "This account name is not valid.",
            ));
        }
        args.extend(["--username", account, "--force"]);
    }
    let output = gcm_command(runtime)
        // GCM may show its own window and open the browser.
        .set_env("GCM_INTERACTIVE", "auto")
        .config("credential.interactive=true")
        .args(args)
        .timeout(SIGN_IN_TIMEOUT)
        .cancel_token(cancel.clone())
        .run()
        .await?;
    if !output.success() {
        let mut error = AppError::new(
            ErrorCode::AuthenticationRequired,
            "Git Credential Manager did not complete the sign-in. Check the details, or save a personal access token instead.",
        );
        error.details = classify_failure(&output).details;
        error.retryable = true;
        return Err(error);
    }
    accounts(runtime, cancel).await
}

/// Removes `account` from Git Credential Manager. This signs it out of every
/// tool that uses GCM, so it is a separate, explicit action.
pub async fn sign_out(
    runtime: &Arc<GitRuntime>,
    account: &str,
    cancel: &CancellationToken,
) -> AppResult<Vec<String>> {
    let known = accounts(runtime, cancel).await?;
    if !known.iter().any(|a| a == account) {
        return Err(AppError::invalid_argument(
            "Git Credential Manager has no such account.",
        ));
    }
    gcm_command(runtime)
        // The name was checked against GCM's own list and cannot be read as
        // an option.
        .args(["credential-manager", "github", "logout", account, "--no-ui"])
        .timeout(QUERY_TIMEOUT)
        .cancel_token(cancel.clone())
        .run_success()
        .await?;
    accounts(runtime, cancel).await
}

#[cfg(test)]
mod tests;
