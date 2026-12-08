//! Locating and verifying the installed Git executable.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::Serialize;
use ts_rs::TS;

use super::command::GitRuntime;
use crate::error::{AppError, AppResult, ErrorCode};

/// Minimum supported Git version. Older versions lack `--no-lazy-fetch`,
/// `GIT_NO_LAZY_FETCH` and other controls the safety model relies on.
pub const MINIMUM_GIT_VERSION: GitVersion = GitVersion {
    major: 2,
    minor: 45,
    patch: 0,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, TS)]
#[ts(export)]
pub struct GitVersion {
    pub major: u32,
    pub minor: u32,
    pub patch: u32,
}

impl std::fmt::Display for GitVersion {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

/// Parses `git version 2.47.1.windows.1` or `git version 2.39.3 (Apple Git-146)`.
pub fn parse_git_version(output: &str) -> Option<GitVersion> {
    let rest = output.trim().strip_prefix("git version ")?;
    let numeric = rest.split_whitespace().next()?;
    let mut parts = numeric.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    let patch = parts
        .next()
        .and_then(|p| {
            let digits: String = p.chars().take_while(char::is_ascii_digit).collect();
            digits.parse().ok()
        })
        .unwrap_or(0);
    Some(GitVersion {
        major,
        minor,
        patch,
    })
}

/// Public description of the detected Git installation.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct GitInstallation {
    pub version: GitVersion,
    pub version_text: String,
    pub supports_no_lazy_fetch: bool,
    pub supports_sha256: bool,
}

/// Candidate file names for the Git executable on this OS.
fn executable_name() -> &'static str {
    if cfg!(windows) {
        "git.exe"
    } else {
        "git"
    }
}

/// Well-known install locations checked after `PATH`. Applications launched
/// from a desktop shell often receive a minimal `PATH`.
fn fallback_locations() -> Vec<PathBuf> {
    let mut locations = Vec::new();
    if cfg!(windows) {
        for var in ["PROGRAMFILES", "PROGRAMW6432", "LOCALAPPDATA"] {
            if let Some(base) = std::env::var_os(var) {
                let base = PathBuf::from(base);
                locations.push(base.join("Git").join("cmd").join("git.exe"));
                locations.push(
                    base.join("Programs")
                        .join("Git")
                        .join("cmd")
                        .join("git.exe"),
                );
            }
        }
    } else {
        for path in [
            "/opt/homebrew/bin/git",
            "/usr/local/bin/git",
            "/usr/bin/git",
        ] {
            locations.push(PathBuf::from(path));
        }
    }
    locations
}

/// Finds Git by absolute path. Relative or empty `PATH` entries are skipped so a
/// `git` binary in the current or analyzed directory is never selected.
pub fn locate_git(configured: Option<&Path>) -> Option<PathBuf> {
    if let Some(path) = configured {
        return (path.is_absolute() && path.is_file()).then(|| path.to_path_buf());
    }
    let name = executable_name();
    let from_path = std::env::var_os("PATH")
        .map(|value| std::env::split_paths(&value).collect::<Vec<_>>())
        .unwrap_or_default()
        .into_iter()
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join(name));
    from_path
        .chain(fallback_locations())
        .find(|candidate| candidate.is_file())
        .and_then(|candidate| std::fs::canonicalize(&candidate).ok().or(Some(candidate)))
        .map(strip_verbatim_prefix)
}

/// `canonicalize` on Windows yields `\\?\C:\...`; Git and child processes
/// handle the ordinary form more reliably.
fn strip_verbatim_prefix(path: PathBuf) -> PathBuf {
    #[cfg(windows)]
    {
        let text = path.to_string_lossy();
        if let Some(rest) = text.strip_prefix(r"\\?\") {
            if !rest.starts_with("UNC\\") {
                return PathBuf::from(rest);
            }
        }
    }
    path
}

/// Locates Git, verifies the minimum version and probes required capabilities.
pub async fn detect_git(
    configured: Option<&Path>,
    empty_hooks_dir: PathBuf,
) -> AppResult<(Arc<GitRuntime>, GitInstallation)> {
    let executable = locate_git(configured).ok_or_else(|| {
        AppError::new(
            ErrorCode::GitNotFound,
            "Git was not found. Install Git 2.45 or newer from https://git-scm.com/downloads and restart Myostrata.",
        )
    })?;

    // Probe without optional flags first, so an old Git still reports its version.
    let probe = Arc::new(GitRuntime::new(
        executable.clone(),
        empty_hooks_dir.clone(),
        false,
    ));
    let output = probe.global_command().arg("version").run_success().await?;
    let version_text = String::from_utf8_lossy(&output).trim().to_owned();
    let version = parse_git_version(&version_text).ok_or_else(|| {
        AppError::new(
            ErrorCode::GitUnsupportedVersion,
            "The installed Git version could not be identified.",
        )
        .with_details(version_text.chars().take(100).collect::<String>())
    })?;
    if version < MINIMUM_GIT_VERSION {
        return Err(AppError::new(
            ErrorCode::GitUnsupportedVersion,
            format!(
                "Git {version} is installed, but Myostrata requires Git {MINIMUM_GIT_VERSION} or newer. Update Git from https://git-scm.com/downloads and restart Myostrata."
            ),
        ));
    }

    // A version string alone is not proof: verify the controls actually work.
    let lazy_probe = probe
        .global_command()
        .args(["--no-lazy-fetch", "version"])
        .run()
        .await?;
    if !lazy_probe.success() {
        return Err(AppError::new(
            ErrorCode::GitCapabilityMissing,
            "The installed Git does not support disabling lazy object fetches, which Myostrata requires.",
        ));
    }
    let runtime = Arc::new(GitRuntime::new(executable, empty_hooks_dir, true));
    let installation = GitInstallation {
        version,
        version_text,
        supports_no_lazy_fetch: true,
        // Every Git release Myostrata accepts can read SHA-256 repositories; the
        // object format of each repository is checked when it is opened.
        supports_sha256: true,
    };
    Ok((runtime, installation))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_platform_version_strings() {
        assert_eq!(
            parse_git_version("git version 2.47.1.windows.1\n"),
            Some(GitVersion {
                major: 2,
                minor: 47,
                patch: 1
            })
        );
        assert_eq!(
            parse_git_version("git version 2.39.3 (Apple Git-146)"),
            Some(GitVersion {
                major: 2,
                minor: 39,
                patch: 3
            })
        );
        assert_eq!(
            parse_git_version("git version 2.45.0-rc1"),
            Some(GitVersion {
                major: 2,
                minor: 45,
                patch: 0
            })
        );
        assert_eq!(parse_git_version("hg version 1"), None);
    }

    #[test]
    fn minimum_version_ordering() {
        let old = parse_git_version("git version 2.43.0.windows.1").unwrap();
        let new = parse_git_version("git version 2.45.2").unwrap();
        assert!(old < MINIMUM_GIT_VERSION);
        assert!(new >= MINIMUM_GIT_VERSION);
    }
}
