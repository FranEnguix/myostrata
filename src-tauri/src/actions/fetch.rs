//! Fetching from a configured remote, only on the user's request.
//!
//! The repository's own configuration is untrusted: it can name programs
//! (credential helpers, SSH commands, remote helpers, upload-pack commands),
//! redirect URLs and weaken TLS. A fetch therefore uses only HTTPS, SSH or a
//! local repository; keeps credential helpers and the SSH command from the
//! user's and the system's configuration only; forces TLS verification; and is
//! refused, with the reason, when the remote's URL, URL rewrites, proxy,
//! refspecs or helpers come from repository configuration in a way that cannot
//! be overridden. Fetch updates remote-tracking refs and objects only: it
//! never prunes, recurses into submodules, runs maintenance or touches the
//! index or working tree.

use std::ffi::OsString;
use std::sync::Arc;
use std::time::Duration;

use serde::Serialize;
use tokio_util::sync::CancellationToken;
use ts_rs::TS;

use crate::error::{AppError, AppResult, ErrorCode};
use crate::git::command::classify_failure;
use crate::git::{split_nul, GitRuntime, ObjectId};
use crate::repository::RepositoryLocation;

/// Longest a fetch may run.
const FETCH_TIMEOUT: Duration = Duration::from_secs(30 * 60);
/// Configuration scopes the user or the system controls.
const TRUSTED_SCOPES: &[&str] = &["system", "global"];
/// The user's own environment for network access: SSH agents and proxies.
const NETWORK_ENV: &[&str] = &[
    "SSH_AUTH_SOCK",
    "GIT_SSH",
    "GIT_SSH_COMMAND",
    "GIT_SSH_VARIANT",
    "HTTPS_PROXY",
    "https_proxy",
    "HTTP_PROXY",
    "http_proxy",
    "ALL_PROXY",
    "all_proxy",
    "NO_PROXY",
    "no_proxy",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum Transport {
    Https,
    Ssh,
    Local,
}

/// A configured remote and whether Myostrata fetches from it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct RemoteDto {
    pub name: String,
    /// The URL Git would fetch from, after URL rewrites.
    pub url: String,
    #[ts(optional = nullable)]
    pub transport: Option<Transport>,
    /// Why fetching from it is refused.
    #[ts(optional = nullable)]
    pub problem: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum RefChange {
    New,
    FastForward,
    Forced,
    Tag,
    Rejected,
    Deleted,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct RefUpdate {
    pub change: RefChange,
    pub ref_name: String,
    #[ts(optional = nullable)]
    pub old: Option<ObjectId>,
    #[ts(optional = nullable)]
    pub new: Option<ObjectId>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct FetchResult {
    pub remote: String,
    pub updates: Vec<RefUpdate>,
    /// The token saved in Myostrata that Git was given, as `host` or
    /// `host/owner/repo`; none when Git used the user's own setup.
    #[ts(optional = nullable)]
    pub token_scope: Option<String>,
}

/// A token saved in Myostrata, offered to Git through the app-owned
/// credential helper ([`crate::auth::broker`]).
pub struct AppCredential {
    /// The `credential.helper=…` setting that runs the helper.
    pub helper: String,
    /// The channel's address and key for the helper.
    pub env: Vec<(OsString, OsString)>,
}

/// One configuration entry and the scope it comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ConfigEntry {
    scope: String,
    key: String,
    value: String,
}

impl ConfigEntry {
    fn trusted(&self) -> bool {
        TRUSTED_SCOPES.contains(&self.scope.as_str())
    }
}

/// Entries whose key matches `pattern`, in Git's order. Keys come back with
/// lowercase section and variable names.
async fn config_entries(
    runtime: &Arc<GitRuntime>,
    location: &RepositoryLocation,
    pattern: &str,
    cancel: &CancellationToken,
) -> AppResult<Vec<ConfigEntry>> {
    let output = runtime
        .command(&location.worktree_root)
        .args(["config", "-z", "--show-scope", "--get-regexp", pattern])
        .cancel_token(cancel.clone())
        .run()
        .await?;
    match output.exit_code {
        Some(0) | Some(1) => Ok(parse_entries(&output.stdout)),
        _ => Err(classify_failure(&output)),
    }
}

/// Parses `scope\0key\nvalue\0` records.
fn parse_entries(output: &[u8]) -> Vec<ConfigEntry> {
    let records: Vec<String> = split_nul(output)
        .map(|r| String::from_utf8_lossy(r).into_owned())
        .collect();
    records
        .chunks(2)
        .filter(|pair| pair.len() == 2)
        .map(|pair| {
            let (key, value) = pair[1].split_once('\n').unwrap_or((&pair[1], ""));
            ConfigEntry {
                scope: pair[0].clone(),
                key: key.to_owned(),
                value: value.to_owned(),
            }
        })
        .collect()
}

/// Whether `name` can be used in `remote.<name>.*` overrides and as an
/// argument.
fn valid_remote_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('-')
        && !name.contains('=')
        && !name.chars().any(char::is_control)
}

/// The transport of `url`, or why it is refused.
fn classify_url(url: &str) -> Result<Transport, String> {
    let lower = url.to_ascii_lowercase();
    let scheme = lower.split_once("://").map(|(s, _)| s);
    if let Some(scheme) = scheme {
        let rest = &url[scheme.len() + 3..];
        let authority = rest.split('/').next().unwrap_or("");
        if credentials(url).is_some() {
            return Err(
                "The remote URL contains a password or token. Remove it from the URL and use a credential manager instead.".into(),
            );
        }
        return match scheme {
            "https" => Ok(Transport::Https),
            // A host starting with `-` would be read by SSH as an option.
            "ssh" | "git+ssh" | "ssh+git"
                if authority.rsplit('@').next().unwrap_or("").starts_with('-') =>
            {
                Err("The remote URL is not valid.".into())
            }
            "ssh" | "git+ssh" | "ssh+git" => Ok(Transport::Ssh),
            "file" => Ok(Transport::Local),
            "http" | "git" => {
                Err("The remote uses an unencrypted protocol. Use HTTPS or SSH.".into())
            }
            _ => Err(format!(
                "The remote uses the unsupported protocol `{scheme}`."
            )),
        };
    }
    // `<helper>::<address>` runs a remote helper program.
    if url.contains("::") {
        return Err("The remote uses a remote helper program, which Myostrata never runs.".into());
    }
    if is_absolute_local(url) {
        return Ok(Transport::Local);
    }
    // scp-like `[user@]host:path`: a colon before any slash.
    match (url.find(':'), url.find('/')) {
        (Some(colon), slash) if slash.is_none_or(|s| colon < s) => {
            let host = url[..colon].rsplit('@').next().unwrap_or("");
            if host.is_empty() || host.starts_with('-') {
                Err("The remote URL is not valid.".into())
            } else {
                Ok(Transport::Ssh)
            }
        }
        _ => Err("The remote is a relative path, which Myostrata does not fetch from.".into()),
    }
}

/// Where a URL with a scheme carries credentials: the byte range of a user
/// part with a password, or of a user name that is a token.
fn credentials(url: &str) -> Option<std::ops::Range<usize>> {
    let start = url.find("://")? + 3;
    let authority = url[start..].split('/').next().unwrap_or("");
    let (user, _) = authority.rsplit_once('@')?;
    (user.contains(':') || looks_like_token(user)).then(|| start..start + user.len())
}

/// A user name that is a token: one with the prefix GitHub or GitLab gives
/// its tokens, or a run of token characters longer than any person's name.
fn looks_like_token(user: &str) -> bool {
    const PREFIXES: &[&str] = &[
        "ghp_",
        "gho_",
        "ghu_",
        "ghs_",
        "ghr_",
        "github_pat_",
        "glpat-",
    ];
    PREFIXES.iter().any(|prefix| user.starts_with(prefix))
        || (user.len() >= 40
            && user
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.')))
}

/// `url` as the interface may show it: credentials replaced by `***`.
pub(crate) fn shown_url(url: &str) -> String {
    match credentials(url) {
        Some(range) => format!("{}***{}", &url[..range.start], &url[range.end..]),
        None => url.to_owned(),
    }
}

fn is_absolute_local(url: &str) -> bool {
    let bytes = url.as_bytes();
    let drive = bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'/' | b'\\');
    drive || url.starts_with('/') || url.starts_with(r"\\")
}

/// Why a fetch refspec is refused, if it is. Accepted: refspecs into
/// `refs/remotes/<remote>/`, negative refspecs, and tags without force.
fn refspec_problem(remote: &str, refspec: &str) -> Option<String> {
    if refspec.starts_with('^') {
        return None;
    }
    let (forced, spec) = match refspec.strip_prefix('+') {
        Some(spec) => (true, spec),
        None => (false, refspec),
    };
    let destination = spec.split_once(':').map(|(_, d)| d).unwrap_or("");
    if destination.starts_with(&format!("refs/remotes/{remote}/")) {
        return None;
    }
    if !forced && spec == "refs/tags/*:refs/tags/*" {
        return None;
    }
    Some(format!(
        "The refspec `{refspec}` would update refs outside `refs/remotes/{remote}/`."
    ))
}

/// The configured remotes, each with the URL it uses and whether Myostrata
/// fetches from it. Reads configuration only.
pub async fn list_remotes(
    runtime: &Arc<GitRuntime>,
    location: &RepositoryLocation,
    cancel: &CancellationToken,
) -> AppResult<Vec<RemoteDto>> {
    let entries = config_entries(runtime, location, r"^remote\.", cancel).await?;
    let rewrites = config_entries(runtime, location, r"^url\..*\.insteadof$", cancel).await?;
    let mut names: Vec<String> = Vec::new();
    for entry in &entries {
        if let Some(name) = entry
            .key
            .strip_prefix("remote.")
            .and_then(|k| k.strip_suffix(".url"))
        {
            if !names.iter().any(|n| n == name) {
                names.push(name.to_owned());
            }
        }
    }
    let mut remotes = Vec::new();
    for name in names {
        let setting = |key: &str| {
            let full = format!("remote.{name}.{key}");
            entries
                .iter()
                .filter(move |e| e.key == full)
                .collect::<Vec<_>>()
        };
        let configured = setting("url")
            .first()
            .map(|e| e.value.clone())
            .unwrap_or_default();
        let mut problem = None;
        let mut url = configured.clone();
        if !valid_remote_name(&name) {
            problem = Some("The remote's name cannot be used safely.".to_owned());
        } else {
            let output = runtime
                .command(&location.worktree_root)
                .args(["ls-remote", "--get-url", "--end-of-options", &name])
                .cancel_token(cancel.clone())
                .run_success()
                .await?;
            url = String::from_utf8_lossy(&output).trim().to_owned();
        }
        if problem.is_none() && url != configured {
            let rewritten_by_repository = rewrites
                .iter()
                .any(|r| !r.trusted() && configured.starts_with(&r.value));
            if rewritten_by_repository {
                problem = Some("A URL rewrite in this repository's configuration changes where this remote fetches from.".into());
            }
        }
        if problem.is_none() && !setting("vcs").is_empty() {
            problem =
                Some("The remote uses a remote helper program, which Myostrata never runs.".into());
        }
        if problem.is_none() && !setting("uploadpack").is_empty() {
            problem = Some(
                "The remote names its own upload-pack command, which Myostrata never runs.".into(),
            );
        }
        if problem.is_none() && setting("proxy").iter().any(|e| !e.trusted()) {
            problem =
                Some("The remote uses a proxy set by this repository's configuration.".into());
        }
        if problem.is_none() {
            problem = setting("fetch")
                .iter()
                .find_map(|e| refspec_problem(&name, &e.value));
        }
        let transport = match classify_url(&url) {
            Ok(transport) => Some(transport),
            Err(reason) => {
                problem.get_or_insert(reason);
                None
            }
        };
        remotes.push(RemoteDto {
            name,
            // Credentials never reach the interface; such a remote is refused.
            url: shown_url(&url),
            transport,
            problem,
        });
    }
    Ok(remotes)
}

/// `-c` settings for a fetch from `remote`: protocols, trusted helpers (or
/// only the app's helper, so a saved token is never handed to another helper
/// to store) and SSH command only, verified TLS, no pruning.
async fn network_config(
    runtime: &Arc<GitRuntime>,
    location: &RepositoryLocation,
    remote: &RemoteDto,
    app_helper: Option<&str>,
    cancel: &CancellationToken,
) -> AppResult<Vec<String>> {
    let mut settings: Vec<(String, String)> = Vec::new();
    let mut set = |key: &str, value: &str| settings.push((key.to_owned(), value.to_owned()));
    set("protocol.https.allow", "always");
    set("protocol.ssh.allow", "always");
    if remote.transport == Some(Transport::Local) {
        set("protocol.file.allow", "always");
    }
    // Credential helpers: drop every one, then restore the trusted ones in
    // their original order.
    set("credential.helper", "");
    match app_helper.and_then(|setting| setting.split_once('=')) {
        Some((key, value)) => {
            set(key, value);
            // The helper checks the repository path, so Git must send it.
            set("credential.useHttpPath", "true");
        }
        None => {
            for entry in
                config_entries(runtime, location, r"^credential\..*helper$", cancel).await?
            {
                if entry.trusted() && !entry.value.is_empty() {
                    set(&entry.key, &entry.value);
                }
            }
        }
    }
    let ssh = config_entries(runtime, location, r"^core\.sshcommand$", cancel).await?;
    let trusted_ssh = ssh.iter().rev().find(|e| e.trusted());
    set(
        "core.sshCommand",
        trusted_ssh.map_or("", |e| e.value.as_str()),
    );
    set("http.sslVerify", "true");
    for entry in config_entries(runtime, location, r"^http\..*\.sslverify$", cancel).await? {
        set(&entry.key, "true");
    }
    // Settings that send traffic elsewhere, change whom TLS trusts, or read
    // local files into requests: only the user's own configuration may set
    // them.
    for entry in config_entries(
        runtime,
        location,
        r"^http\.(.*\.)?(proxy|sslcainfo|sslcapath|sslcert|sslkey|cookiefile|curloptresolve)$",
        cancel,
    )
    .await?
    {
        if !entry.trusted() {
            return Err(AppError::new(
                ErrorCode::UnsupportedRepository,
                format!(
                    "This repository's configuration sets `{}`, so Myostrata does not fetch. Move that setting to your global Git configuration if you need it.",
                    entry.key
                ),
            ));
        }
    }
    set("http.followRedirects", "initial");
    set("transfer.bundleURI", "false");
    set("fetch.bundleURI", "");
    set("fetch.prune", "false");
    set("fetch.pruneTags", "false");
    set(&format!("remote.{}.prune", remote.name), "false");
    set(&format!("remote.{}.pruneTags", remote.name), "false");
    // Git splits `-c` at the first `=`, so keys must not contain one.
    let unsafe_setting = settings.iter().any(|(key, value)| {
        key.contains('=') || key.contains(['\n', '\0']) || value.contains(['\n', '\0'])
    });
    if unsafe_setting {
        return Err(AppError::new(
            ErrorCode::UnsupportedRepository,
            "A Git setting needed for fetching cannot be passed safely.",
        ));
    }
    Ok(settings
        .into_iter()
        .map(|(key, value)| format!("{key}={value}"))
        .collect())
}

/// Parses `fetch --porcelain` lines: `<flag> <old> <new> <ref>`, where the
/// flag is one character and a space means a fast-forward.
fn parse_updates(output: &[u8]) -> Vec<RefUpdate> {
    String::from_utf8_lossy(output)
        .lines()
        .filter_map(|line| {
            let flag = line.get(..1)?;
            let mut fields = line.get(1..)?.strip_prefix(' ')?.splitn(3, ' ');
            let old = ObjectId::parse(fields.next()?);
            let new = ObjectId::parse(fields.next()?);
            let ref_name = fields.next()?.to_owned();
            let change = match flag {
                "*" => RefChange::New,
                "+" => RefChange::Forced,
                "t" => RefChange::Tag,
                "!" => RefChange::Rejected,
                "-" => RefChange::Deleted,
                " " => RefChange::FastForward,
                _ => return None,
            };
            let zero = |id: &Option<ObjectId>| {
                id.as_ref()
                    .is_some_and(|i| i.as_str().bytes().all(|b| b == b'0'))
            };
            Some(RefUpdate {
                change,
                old: old.clone().filter(|_| !zero(&old)),
                new: new.clone().filter(|_| !zero(&new)),
                ref_name,
            })
        })
        .collect()
}

/// A typed error for a failed fetch, with guidance.
fn fetch_failure(output: &crate::git::GitOutput) -> AppError {
    let stderr = output.stderr.to_ascii_lowercase();
    let details = classify_failure(output).details;
    let (code, message) = if stderr.contains("authentication failed")
        || stderr.contains("could not read username")
        || stderr.contains("terminal prompts disabled")
        || stderr.contains("permission denied (publickey")
        || stderr.contains("403")
    {
        (
            ErrorCode::AuthenticationRequired,
            "The remote needs credentials that Git does not have. Sign in with Git Credential Manager, or set up an SSH key, then fetch again.",
        )
    } else if stderr.contains("host key verification failed") {
        (
            ErrorCode::AuthenticationRequired,
            "SSH does not know this host's key yet. Connect to it once from a terminal to verify its key, then fetch again.",
        )
    } else if stderr.contains(".lock': file exists") || stderr.contains(".lock\": file exists") {
        (
            ErrorCode::GitCommandFailed,
            "Another Git process is updating this repository, or one stopped early and left a lock file. If no Git process is running, delete the lock file named in the details, then fetch again.",
        )
    } else if stderr.contains("could not resolve host")
        || stderr.contains("failed to connect")
        || stderr.contains("connection timed out")
        || stderr.contains("could not connect")
    {
        (
            ErrorCode::NetworkUnavailable,
            "The remote could not be reached. Check the network connection and try again.",
        )
    } else {
        (
            ErrorCode::GitCommandFailed,
            "Git could not fetch from the remote.",
        )
    };
    let mut error = AppError::new(code, message);
    error.details = details;
    error.retryable = code != ErrorCode::GitCommandFailed;
    error
}

/// The configured remote `remote_name`, checked now; an error explains why
/// Myostrata does not fetch from it.
pub async fn find_remote(
    runtime: &Arc<GitRuntime>,
    location: &RepositoryLocation,
    remote_name: &str,
    cancel: &CancellationToken,
) -> AppResult<RemoteDto> {
    let remotes = list_remotes(runtime, location, cancel).await?;
    let remote = remotes
        .into_iter()
        .find(|r| r.name == remote_name)
        .ok_or_else(|| AppError::invalid_argument("This remote is not configured."))?;
    match &remote.problem {
        Some(problem) => Err(AppError::new(
            ErrorCode::UnsupportedRepository,
            problem.clone(),
        )),
        None => Ok(remote),
    }
}

/// Fetches `remote` (from [`find_remote`]) into its remote-tracking refs,
/// with `credential` when a token saved in Myostrata covers its URL.
pub async fn fetch(
    runtime: &Arc<GitRuntime>,
    location: &RepositoryLocation,
    remote: &RemoteDto,
    credential: Option<&AppCredential>,
    cancel: &CancellationToken,
) -> AppResult<FetchResult> {
    let helper = credential.map(|c| c.helper.as_str());
    let mut command = runtime.command(&location.worktree_root);
    for setting in network_config(runtime, location, remote, helper, cancel).await? {
        command = command.config(setting);
    }
    if let Some(credential) = credential {
        command = command.envs(credential.env.iter().cloned());
    }
    let output = command
        .network_env(NETWORK_ENV)
        .args([
            "fetch",
            "--porcelain",
            "--no-recurse-submodules",
            "--no-prune",
            "--no-auto-gc",
            "--no-auto-maintenance",
            "--no-write-commit-graph",
            "--end-of-options",
            &remote.name,
        ])
        .timeout(FETCH_TIMEOUT)
        .cancel_token(cancel.clone())
        .run()
        .await?;
    let updates = parse_updates(&output.stdout);
    // Exit status 1 with porcelain output: some refs were rejected.
    if output.success() || (output.exit_code == Some(1) && !updates.is_empty()) {
        Ok(FetchResult {
            remote: remote.name.clone(),
            updates,
            token_scope: None,
        })
    } else {
        Err(fetch_failure(&output))
    }
}

#[cfg(test)]
mod tests;
