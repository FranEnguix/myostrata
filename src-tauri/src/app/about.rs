//! About Myostrata: its license texts, the official links, and the optional
//! check for a newer release (spec §13).

use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tauri::{State, Window};
use ts_rs::TS;

use super::commands::require_main;
use super::AppState;
use crate::error::{AppError, AppResult, ErrorCode};
use crate::git::GitRuntime;

/// The official repository, whose release tags announce new versions.
const REPOSITORY: &str = "https://github.com/FranEnguix/myostrata";
const UPDATE_TIMEOUT: Duration = Duration::from_secs(30);
/// Proxy settings of the user's environment; nothing else reaches Git.
const PROXY_ENV: &[&str] = &[
    "HTTPS_PROXY",
    "https_proxy",
    "ALL_PROXY",
    "all_proxy",
    "NO_PROXY",
    "no_proxy",
];

/// A text shipped with Myostrata.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum LegalDocument {
    License,
    Notice,
    ThirdParty,
}

impl LegalDocument {
    fn text(self) -> &'static str {
        match self {
            Self::License => include_str!("../../../LICENSE"),
            Self::Notice => include_str!("../../../NOTICE"),
            Self::ThirdParty => include_str!("../../../THIRD_PARTY_NOTICES.md"),
        }
    }
}

/// A page of the official repository.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum OfficialLink {
    Repository,
    Issues,
    Releases,
}

impl OfficialLink {
    fn url(self) -> String {
        match self {
            Self::Repository => REPOSITORY.to_owned(),
            Self::Issues => format!("{REPOSITORY}/issues"),
            Self::Releases => format!("{REPOSITORY}/releases"),
        }
    }
}

/// What a check for updates found.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct UpdateCheck {
    pub current: String,
    /// The newest release, if any is published.
    #[ts(optional = nullable)]
    pub latest: Option<String>,
    /// `latest` is newer than `current`.
    pub newer: bool,
}

/// A release version: `major.minor.patch`, nothing after it.
fn release_version(text: &str) -> Option<(u64, u64, u64)> {
    let mut parts = text.split('.');
    let mut number = || -> Option<u64> {
        let part = parts.next()?;
        let valid = !part.is_empty()
            && part.bytes().all(|b| b.is_ascii_digit())
            && (part == "0" || !part.starts_with('0'));
        valid.then(|| part.parse().ok()).flatten()
    };
    let version = (number()?, number()?, number()?);
    parts.next().is_none().then_some(version)
}

/// The newest release among `ls-remote` lines `<id>\trefs/tags/v<version>`.
fn newest_release(listing: &str) -> Option<(u64, u64, u64)> {
    listing
        .lines()
        .filter_map(|line| line.split_once('\t'))
        .filter_map(|(_, name)| name.strip_prefix("refs/tags/v"))
        .filter_map(release_version)
        .max()
}

fn version_text((major, minor, patch): (u64, u64, u64)) -> String {
    format!("{major}.{minor}.{patch}")
}

/// Reads the official repository's release tags.
async fn latest_release(runtime: &Arc<GitRuntime>) -> AppResult<Option<(u64, u64, u64)>> {
    let output = runtime
        .global_command()
        .outside_repositories()
        .config("protocol.https.allow=always")
        .config("http.sslVerify=true")
        .config("credential.helper=")
        .network_env(PROXY_ENV)
        .args(["ls-remote", "--tags", "--refs"])
        .arg(format!("{REPOSITORY}.git"))
        .timeout(UPDATE_TIMEOUT)
        .run()
        .await?;
    if !output.success() {
        return Err(AppError::new(
            ErrorCode::NetworkUnavailable,
            "GitHub could not be reached to check for updates.",
        )
        .retryable());
    }
    Ok(newest_release(&String::from_utf8_lossy(&output.stdout)))
}

/// One of the texts Myostrata ships: its license, its notice, or the
/// third-party notices.
#[tauri::command]
pub async fn get_legal_text(window: Window, document: LegalDocument) -> AppResult<&'static str> {
    require_main(&window)?;
    Ok(document.text())
}

/// Opens an official page in the system browser.
#[tauri::command]
pub async fn open_official_link(window: Window, link: OfficialLink) -> AppResult<()> {
    require_main(&window)?;
    tauri_plugin_opener::open_url(link.url(), None::<&str>).map_err(|_| {
        AppError::new(
            ErrorCode::Io,
            "The browser could not be opened. The address is shown in About.",
        )
    })
}

/// Asks GitHub, on request, whether a newer release exists.
#[tauri::command]
pub async fn check_for_updates(
    window: Window,
    state: State<'_, AppState>,
) -> AppResult<UpdateCheck> {
    require_main(&window)?;
    let runtime = state.runtime().await?;
    let current = env!("CARGO_PKG_VERSION");
    let latest = latest_release(&runtime).await?;
    Ok(UpdateCheck {
        current: current.to_owned(),
        latest: latest.map(version_text),
        newer: latest
            .zip(release_version(current))
            .is_some_and(|(l, c)| l > c),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_only_plain_release_versions() {
        assert_eq!(release_version("1.2.3"), Some((1, 2, 3)));
        assert_eq!(release_version("0.10.0"), Some((0, 10, 0)));
        for invalid in [
            "1.2",
            "1.2.3.4",
            "1.2.3-rc.1",
            "01.2.3",
            "1..3",
            "a.b.c",
            "",
        ] {
            assert_eq!(release_version(invalid), None, "{invalid}");
        }
    }

    #[test]
    fn finds_the_newest_release_tag() {
        let listing = "a1\trefs/tags/v0.9.0\n\
                       b2\trefs/tags/v0.10.0\n\
                       c3\trefs/tags/v1.0.0-rc.1\n\
                       d4\trefs/tags/nightly\n\
                       e5\trefs/heads/v9.9.9\n";
        assert_eq!(newest_release(listing), Some((0, 10, 0)));
        assert_eq!(newest_release(""), None);
    }

    #[test]
    fn ships_its_license_texts() {
        assert!(LegalDocument::License
            .text()
            .contains("Apache License\n                           Version 2.0"));
        assert!(LegalDocument::Notice.text().contains("Myostrata"));
        assert!(LegalDocument::ThirdParty
            .text()
            .starts_with("# Third-party notices"));
    }

    #[test]
    fn links_only_to_the_official_repository() {
        for link in [
            OfficialLink::Repository,
            OfficialLink::Issues,
            OfficialLink::Releases,
        ] {
            assert!(link
                .url()
                .starts_with("https://github.com/FranEnguix/myostrata"));
        }
    }
}
