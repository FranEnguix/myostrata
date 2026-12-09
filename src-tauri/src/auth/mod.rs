//! Authentication for network operations the user requests.
//!
//! Local reading needs no account. For fetch, Git authenticates with the
//! user's own setup: credential helpers from the user's and the system's
//! configuration (such as Git Credential Manager), or SSH keys and agents.
//! A personal access token saved in Myostrata is kept in the operating
//! system's secure storage ([`tokens`]) and handed to Git only during a fetch
//! from the host and repository it was saved for, through an app-owned
//! credential helper ([`helper`]) that asks the running application over a
//! private, short-lived channel ([`broker`]). Browser sign-in is delegated to
//! Git Credential Manager ([`gcm`]).

pub mod broker;
pub mod gcm;
pub mod helper;
pub mod tokens;

use crate::error::{AppError, AppResult};

/// The host and repository path an HTTPS URL points at, normalized for
/// comparison: lowercase, without the default port, user information, query,
/// leading or trailing slashes, or `.git` suffix.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpsTarget {
    pub host: String,
    pub path: String,
}

/// The target of `url` when it is an HTTPS URL.
pub fn https_target(url: &str) -> Option<HttpsTarget> {
    let (scheme, rest) = url.split_once("://")?;
    if !scheme.eq_ignore_ascii_case("https") {
        return None;
    }
    let (authority, path) = rest.split_once('/').unwrap_or((rest, ""));
    let host = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    let path = path.split(['?', '#']).next().unwrap_or("");
    Some(HttpsTarget {
        host: normalize_host(host)?,
        path: normalize_path(path),
    })
}

/// A lowercase host name with an optional non-default port, or `None` when
/// `host` is not one.
pub fn normalize_host(host: &str) -> Option<String> {
    let host = host.trim().to_ascii_lowercase();
    let host = host.strip_suffix(":443").unwrap_or(&host);
    let valid = !host.is_empty()
        && host.len() <= 255
        && !host.starts_with(['-', '.', ':'])
        && host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':' | '[' | ']'));
    valid.then(|| host.to_owned())
}

/// A repository path for comparison: no surrounding slashes or `.git`
/// suffix, lowercase (hosting services treat paths case-insensitively).
pub fn normalize_path(path: &str) -> String {
    let trimmed = path.trim_matches('/');
    let trimmed = trimmed.strip_suffix(".git").unwrap_or(trimmed);
    trimmed.trim_end_matches('/').to_ascii_lowercase()
}

/// Validates a repository scope typed by the user, such as `owner/repo`.
/// Empty means every repository on the host.
pub fn parse_repository_scope(input: &str) -> AppResult<Option<String>> {
    let path = normalize_path(input.trim());
    if path.is_empty() {
        return Ok(None);
    }
    let segments: Vec<&str> = path.split('/').collect();
    let valid = segments.len() <= 16
        && segments.iter().all(|segment| {
            !segment.is_empty()
                && *segment != "."
                && *segment != ".."
                && segment
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        });
    if valid {
        Ok(Some(path))
    } else {
        Err(AppError::invalid_argument(
            "Enter the repository as owner/name, for example octo-org/octo-repo.",
        ))
    }
}

#[cfg(test)]
mod tests;
