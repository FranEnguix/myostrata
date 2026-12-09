//! The single audited path for running the installed Git executable.
//!
//! Security contract (see `docs/ARCHITECTURE.md`, "Git command boundary"):
//!
//! * Git is started by absolute path with structured arguments. No shell is
//!   involved, so arguments are never re-parsed.
//! * The child environment is rebuilt from an allowlist. Variables that redirect
//!   Git's repository, index, object or configuration paths, inject
//!   configuration, enable tracing or name external programs are never inherited.
//! * Every invocation carries command-local configuration that disables
//!   executable integrations (fsmonitor, hooks, credential helpers, external
//!   diff, network protocols, lazy fetch, maintenance and submodule recursion).
//! * Repository discovery goes through `-C <worktree root>` so Git's ownership
//!   (`safe.directory`) checks stay in force.
//! * Output is bounded, runs are time-limited and cancellable, and the child is
//!   killed when the future is dropped.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;
use tokio_util::sync::CancellationToken;

use crate::error::{AppError, AppResult, ErrorCode};

/// Default limit for a command's standard output.
pub const DEFAULT_OUTPUT_LIMIT: usize = 64 * 1024 * 1024;
/// Limit for captured standard error (diagnostics only).
const STDERR_LIMIT: usize = 16 * 1024;
/// Default wall-clock limit for one passive Git command.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(120);

/// Environment variables passed through to Git unchanged when present.
/// Everything else, notably every `GIT_*` variable, is dropped.
const PASSTHROUGH_ENV: &[&str] = &[
    // Windows process essentials and profile locations (global config lookup).
    "SYSTEMROOT",
    "SYSTEMDRIVE",
    "WINDIR",
    "COMSPEC",
    "PATHEXT",
    "PROGRAMDATA",
    "PROGRAMFILES",
    "PROGRAMFILES(X86)",
    "PROGRAMW6432",
    "COMMONPROGRAMFILES",
    "APPDATA",
    "LOCALAPPDATA",
    "USERPROFILE",
    "HOMEDRIVE",
    "HOMEPATH",
    "NUMBER_OF_PROCESSORS",
    "PROCESSOR_ARCHITECTURE",
    // POSIX essentials.
    "HOME",
    "USER",
    "LOGNAME",
    "TMPDIR",
    "XDG_CONFIG_HOME",
    // Shared.
    "PATH",
    "TEMP",
    "TMP",
];

/// Variables set for every Git child process.
const FIXED_ENV: &[(&str, &str)] = &[
    ("GIT_TERMINAL_PROMPT", "0"),
    ("GIT_NO_LAZY_FETCH", "1"),
    ("GIT_NO_REPLACE_OBJECTS", "1"),
    ("GIT_OPTIONAL_LOCKS", "0"),
    ("GIT_PROTOCOL_FROM_USER", "0"),
    ("GIT_PAGER", "cat"),
    ("PAGER", "cat"),
    ("GIT_ADVICE", "0"),
    ("GCM_INTERACTIVE", "never"),
    ("LC_ALL", "C"),
    ("LANGUAGE", "C"),
];

/// Command-local configuration applied to every passive (read-only) command.
/// These override repository, global and system configuration for this
/// invocation only; Myostrata never edits user or system Git configuration.
const PASSIVE_CONFIG: &[&str] = &[
    "core.fsmonitor=false",
    "core.untrackedCache=false",
    "core.splitIndex=false",
    "core.sshCommand=",
    "core.askPass=",
    "core.gitProxy=",
    "credential.helper=",
    "credential.interactive=false",
    "protocol.allow=never",
    "diff.external=",
    "log.showSignature=false",
    "gc.auto=0",
    "maintenance.auto=false",
    "fetch.recurseSubmodules=false",
    "submodule.recurse=false",
    "fetch.writeCommitGraph=false",
    "advice.detachedHead=false",
];

/// Facts about the verified Git installation shared by every command.
#[derive(Debug)]
pub struct GitRuntime {
    executable: PathBuf,
    /// App-owned empty directory used as `core.hooksPath`, so no repository hook
    /// can be found even by commands that would otherwise run hooks.
    empty_hooks_dir: PathBuf,
    supports_no_lazy_fetch: bool,
    /// Extra environment for tests that must not see machine-wide Git
    /// configuration. Always empty in the application.
    extra_env: Vec<(OsString, OsString)>,
}

impl GitRuntime {
    pub fn new(
        executable: PathBuf,
        empty_hooks_dir: PathBuf,
        supports_no_lazy_fetch: bool,
    ) -> Self {
        Self {
            executable,
            empty_hooks_dir,
            supports_no_lazy_fetch,
            extra_env: Vec::new(),
        }
    }

    /// Test-only: ignore system configuration and use `global_config` as the
    /// global configuration file.
    #[cfg(test)]
    pub(crate) fn with_isolated_config(mut self, global_config: &Path) -> Self {
        self.extra_env = vec![
            (
                "GIT_CONFIG_GLOBAL".into(),
                global_config.as_os_str().to_os_string(),
            ),
            ("GIT_CONFIG_NOSYSTEM".into(), "1".into()),
        ];
        self
    }

    pub fn executable(&self) -> &Path {
        &self.executable
    }

    /// Starts building a command that runs in (and discovers the repository from)
    /// `worktree_root`.
    pub fn command(self: &Arc<Self>, worktree_root: &Path) -> GitCommand {
        GitCommand::new(Arc::clone(self), Some(worktree_root.to_path_buf()))
    }

    /// Starts building a command that does not operate on a repository.
    pub fn global_command(self: &Arc<Self>) -> GitCommand {
        GitCommand::new(Arc::clone(self), None)
    }

    /// Builds the sanitized environment for a Git child process.
    pub(crate) fn sanitized_env() -> Vec<(OsString, OsString)> {
        Self::sanitize_env(std::env::vars_os())
    }

    /// Keeps only allowlisted variables from `vars` and adds the fixed ones.
    fn sanitize_env(vars: impl Iterator<Item = (OsString, OsString)>) -> Vec<(OsString, OsString)> {
        let mut env: Vec<(OsString, OsString)> = vars
            .filter(|(key, _)| {
                let upper = key.to_string_lossy().to_ascii_uppercase();
                PASSTHROUGH_ENV.contains(&upper.as_str())
            })
            .collect();
        env.extend(
            FIXED_ENV
                .iter()
                .map(|(k, v)| (OsString::from(k), OsString::from(v))),
        );
        env
    }
}

/// Result of a completed Git command.
#[derive(Debug)]
pub struct GitOutput {
    /// Process exit code; `None` if terminated by a signal.
    pub exit_code: Option<i32>,
    pub stdout: Vec<u8>,
    /// Truncated, lossily decoded standard error.
    pub stderr: String,
}

impl GitOutput {
    pub fn success(&self) -> bool {
        self.exit_code == Some(0)
    }
}

/// Builder for one Git invocation.
pub struct GitCommand {
    runtime: Arc<GitRuntime>,
    worktree_root: Option<PathBuf>,
    args: Vec<OsString>,
    stdin: Option<Vec<u8>>,
    output_limit: usize,
    timeout: Duration,
    cancel: Option<CancellationToken>,
    literal_pathspecs: bool,
    /// Command-local settings applied after (and so overriding) the passive
    /// ones.
    config: Vec<OsString>,
    /// Variables passed to this command only, after the sanitized ones.
    env: Vec<(OsString, OsString)>,
    /// Run from the app-owned empty folder with repository discovery stopped
    /// there, for commands that must not see any repository.
    outside_repositories: bool,
}

impl GitCommand {
    fn new(runtime: Arc<GitRuntime>, worktree_root: Option<PathBuf>) -> Self {
        Self {
            runtime,
            worktree_root,
            args: Vec::new(),
            stdin: None,
            output_limit: DEFAULT_OUTPUT_LIMIT,
            timeout: DEFAULT_TIMEOUT,
            cancel: None,
            literal_pathspecs: true,
            config: Vec::new(),
            env: Vec::new(),
            outside_repositories: false,
        }
    }

    /// Runs the command where no repository can be found: from the
    /// app-owned empty folder, with discovery stopped above it. For commands
    /// that take no repository and must not read one's configuration or
    /// aliases, such as Git Credential Manager's.
    pub fn outside_repositories(mut self) -> Self {
        self.outside_repositories = true;
        self
    }

    /// Sets a variable for this command only, overriding the fixed ones.
    /// Never for secrets: children of Git inherit it.
    pub fn set_env(mut self, name: &str, value: impl AsRef<OsStr>) -> Self {
        self.env
            .push((OsString::from(name), value.as_ref().to_os_string()));
        self
    }

    /// Sets the variables in `vars` for this command only. Never for
    /// secrets: children of Git inherit them.
    pub fn envs(mut self, vars: impl IntoIterator<Item = (OsString, OsString)>) -> Self {
        self.env.extend(vars);
        self
    }

    /// Passes the named variables of the user's environment (SSH agent,
    /// proxies) to this command. Only for commands that use the network on
    /// the user's request.
    pub fn network_env(mut self, names: &[&str]) -> Self {
        for name in names {
            if let Some(value) = std::env::var_os(name) {
                self.env.push((OsString::from(name), value));
            }
        }
        self
    }

    /// Adds a command-local `-c name=value` setting, emitted after the
    /// passive ones. For settings that disable more than they do (such as
    /// the content-filter overrides of [`crate::actions::filters`]); only an
    /// explicit network action may re-enable something, and then only with
    /// values from trusted configuration ([`crate::actions::fetch`]).
    pub fn config(mut self, setting: impl AsRef<OsStr>) -> Self {
        self.config.push(setting.as_ref().to_os_string());
        self
    }

    pub fn arg(mut self, arg: impl AsRef<OsStr>) -> Self {
        self.args.push(arg.as_ref().to_os_string());
        self
    }

    pub fn args<I, S>(mut self, args: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        self.args
            .extend(args.into_iter().map(|a| a.as_ref().to_os_string()));
        self
    }

    pub fn stdin(mut self, input: Vec<u8>) -> Self {
        self.stdin = Some(input);
        self
    }

    pub fn output_limit(mut self, limit: usize) -> Self {
        self.output_limit = limit;
        self
    }

    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    pub fn cancel_token(mut self, token: CancellationToken) -> Self {
        self.cancel = Some(token);
        self
    }

    /// Leaves out `--literal-pathspecs`, for the few commands that reject
    /// pathspec magic (e.g. `check-ignore`) because they take plain path
    /// names, never patterns.
    pub fn plain_paths(mut self) -> Self {
        self.literal_pathspecs = false;
        self
    }

    /// Full argument vector, including the global safety options. Exposed for
    /// tests and for long-running processes built on the same boundary.
    pub(crate) fn full_args(&self) -> Vec<OsString> {
        let mut full: Vec<OsString> = vec!["--no-pager".into(), "--no-replace-objects".into()];
        if self.literal_pathspecs {
            full.push("--literal-pathspecs".into());
        }
        full.push("--no-optional-locks".into());
        if self.runtime.supports_no_lazy_fetch {
            full.push("--no-lazy-fetch".into());
        }
        for setting in PASSIVE_CONFIG {
            full.push("-c".into());
            full.push((*setting).into());
        }
        let mut hooks = OsString::from("core.hooksPath=");
        hooks.push(self.runtime.empty_hooks_dir.as_os_str());
        full.push("-c".into());
        full.push(hooks);
        for setting in &self.config {
            full.push("-c".into());
            full.push(setting.clone());
        }
        if let Some(root) = &self.worktree_root {
            full.push("-C".into());
            full.push(root.as_os_str().to_os_string());
        }
        full.extend(self.args.iter().cloned());
        full
    }

    /// Creates the configured `tokio` command without spawning it.
    pub(crate) fn build_process(&self) -> Command {
        let mut command = Command::new(self.runtime.executable());
        command
            .args(self.full_args())
            .env_clear()
            .envs(GitRuntime::sanitized_env())
            .envs(self.env.iter().cloned())
            .envs(self.runtime.extra_env.iter().cloned())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        // Run from a neutral directory: never let process-relative lookups see
        // the analyzed repository as the current directory.
        if self.outside_repositories {
            let neutral = &self.runtime.empty_hooks_dir;
            command.current_dir(neutral);
            if let Some(parent) = neutral.parent() {
                command.env("GIT_CEILING_DIRECTORIES", parent);
            }
        } else {
            command.current_dir(std::env::temp_dir());
        }
        #[cfg(windows)]
        {
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        command
    }

    /// Runs the command and returns its output regardless of exit status.
    pub async fn run(self) -> AppResult<GitOutput> {
        let cancel = self.cancel.clone().unwrap_or_default();
        let timeout = self.timeout;
        let limit = self.output_limit;
        let stdin_bytes = self.stdin.clone();
        let mut process = self.build_process();
        process.stdin(if stdin_bytes.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        });

        let mut child = process.spawn().map_err(|error| {
            AppError::new(ErrorCode::GitNotFound, "Git could not be started.")
                .with_details(format!("{:?}", error.kind()))
        })?;

        let stdin_task = match (child.stdin.take(), stdin_bytes) {
            (Some(mut pipe), Some(bytes)) => Some(tokio::spawn(async move {
                // A failed write means Git exited early; its status reports why.
                let _ = pipe.write_all(&bytes).await;
                let _ = pipe.shutdown().await;
            })),
            _ => None,
        };
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| AppError::internal("Git stdout was not captured."))?;
        let stderr = child
            .stderr
            .take()
            .ok_or_else(|| AppError::internal("Git stderr was not captured."))?;

        let work = async {
            let (out, err) = tokio::join!(
                read_bounded(stdout, limit),
                read_bounded(stderr, STDERR_LIMIT)
            );
            let status = child.wait().await;
            (out, err, status)
        };

        let (stdout, stderr, status) = tokio::select! {
            result = work => result,
            () = cancel.cancelled() => return Err(AppError::cancelled()),
            () = tokio::time::sleep(timeout) => {
                return Err(AppError::new(ErrorCode::GitTimeout, "A Git command took too long and was stopped.").retryable());
            }
        };
        if let Some(task) = stdin_task {
            let _ = task.await;
        }

        let (stdout, stdout_truncated) =
            stdout.map_err(|e| AppError::io("Reading Git output", &e))?;
        if stdout_truncated {
            return Err(AppError::new(
                ErrorCode::GitOutputTooLarge,
                "Git produced more output than the configured limit.",
            ));
        }
        let (stderr, _) = stderr.map_err(|e| AppError::io("Reading Git errors", &e))?;
        let status = status.map_err(|e| AppError::io("Waiting for Git", &e))?;
        Ok(GitOutput {
            exit_code: status.code(),
            stdout,
            stderr: String::from_utf8_lossy(&stderr).into_owned(),
        })
    }

    /// Runs the command and maps a nonzero exit status to a typed error.
    pub async fn run_success(self) -> AppResult<Vec<u8>> {
        let output = self.run().await?;
        if output.success() {
            Ok(output.stdout)
        } else {
            Err(classify_failure(&output))
        }
    }
}

/// Reads at most `limit` bytes; returns whether more data was available.
async fn read_bounded<R: AsyncRead + Unpin>(
    reader: R,
    limit: usize,
) -> std::io::Result<(Vec<u8>, bool)> {
    let mut buffer = Vec::new();
    let read_limit = u64::try_from(limit).unwrap_or(u64::MAX).saturating_add(1);
    let mut limited = reader.take(read_limit);
    limited.read_to_end(&mut buffer).await?;
    let truncated = buffer.len() > limit;
    if truncated {
        buffer.truncate(limit);
        // Drain the remainder so the child is not blocked on a full pipe; it is
        // killed on drop if the caller abandons it.
        let mut rest = limited.into_inner();
        let mut sink = [0_u8; 8192];
        while rest.read(&mut sink).await? > 0 {}
    }
    Ok((buffer, truncated))
}

/// Maps a failed Git command to a typed error using Git's stable messages.
pub fn classify_failure(output: &GitOutput) -> AppError {
    let stderr = output.stderr.as_str();
    let first_line = stderr
        .lines()
        .find(|line| !line.trim().is_empty())
        .unwrap_or("")
        .chars()
        .take(300)
        .collect::<String>();
    let (code, message) = if stderr.contains("detected dubious ownership") {
        (
            ErrorCode::UnsafeRepositoryOwnership,
            "Git refused this repository because it is owned by another user. Review the ownership, or mark it safe yourself with `git config --global --add safe.directory`, then retry.",
        )
    } else if stderr.contains("not a git repository") {
        (
            ErrorCode::NotARepository,
            "The folder is not inside a Git working tree.",
        )
    } else if stderr.contains("missing") && stderr.contains("object") {
        (
            ErrorCode::ObjectMissing,
            "A required Git object is not available locally.",
        )
    } else {
        (ErrorCode::GitCommandFailed, "A Git command failed.")
    };
    AppError::new(code, message).with_details(first_line)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn runtime() -> Arc<GitRuntime> {
        Arc::new(GitRuntime::new(
            PathBuf::from("git"),
            PathBuf::from("/nonexistent-hooks"),
            true,
        ))
    }

    #[test]
    fn safety_options_precede_subcommand_arguments() {
        let command = runtime()
            .command(Path::new("/repo"))
            .args(["ls-files", "-z"]);
        let args: Vec<String> = command
            .full_args()
            .iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        let subcommand = args.iter().position(|a| a == "ls-files").unwrap();
        for required in [
            "--no-replace-objects",
            "--no-lazy-fetch",
            "core.fsmonitor=false",
            "credential.helper=",
            "protocol.allow=never",
        ] {
            let index = args
                .iter()
                .position(|a| a == required)
                .unwrap_or(usize::MAX);
            assert!(index < subcommand, "{required} must precede the subcommand");
        }
        let c_index = args.iter().position(|a| a == "-C").unwrap();
        assert_eq!(args[c_index + 1], "/repo");
        assert!(args
            .iter()
            .any(|a| a == "core.hooksPath=/nonexistent-hooks"));
        assert!(args.iter().any(|a| a == "--literal-pathspecs"));
    }

    #[test]
    fn plain_path_commands_keep_every_other_safety_option() {
        let args: Vec<String> = runtime()
            .command(Path::new("/repo"))
            .args(["check-ignore", "--stdin"])
            .plain_paths()
            .full_args()
            .iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert!(!args.iter().any(|a| a == "--literal-pathspecs"));
        for required in [
            "--no-replace-objects",
            "--no-optional-locks",
            "core.fsmonitor=false",
        ] {
            assert!(args.iter().any(|a| a == required), "{required} missing");
        }
    }

    #[test]
    fn environment_drops_git_redirection_variables() {
        let inherited = [
            ("GIT_DIR", "/evil"),
            ("GIT_CONFIG_PARAMETERS", "'core.fsmonitor=evil'"),
            ("GIT_EXTERNAL_DIFF", "evil"),
            ("Path", "/usr/bin"),
            ("HOME", "/home/user"),
        ]
        .into_iter()
        .map(|(k, v)| (OsString::from(k), OsString::from(v)));
        let env = GitRuntime::sanitize_env(inherited);
        let keys: Vec<String> = env
            .iter()
            .map(|(k, _)| k.to_string_lossy().to_ascii_uppercase())
            .collect();
        assert!(!keys.contains(&"GIT_DIR".to_owned()));
        assert!(!keys.contains(&"GIT_CONFIG_PARAMETERS".to_owned()));
        assert!(!keys.contains(&"GIT_EXTERNAL_DIFF".to_owned()));
        assert!(keys.contains(&"GIT_TERMINAL_PROMPT".to_owned()));
        assert!(keys.contains(&"GIT_NO_LAZY_FETCH".to_owned()));
        // Allowlist matching is case-insensitive (Windows spells it `Path`).
        assert!(keys.contains(&"PATH".to_owned()));
        assert!(keys.contains(&"HOME".to_owned()));
    }

    #[test]
    fn classifies_ownership_failures() {
        let output = GitOutput {
            exit_code: Some(128),
            stdout: Vec::new(),
            stderr: "fatal: detected dubious ownership in repository at 'x'\n".into(),
        };
        assert_eq!(
            classify_failure(&output).code,
            ErrorCode::UnsafeRepositoryOwnership
        );
    }
}
