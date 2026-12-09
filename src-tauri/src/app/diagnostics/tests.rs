//! The diagnostic report holds only typed facts.

#![allow(clippy::unwrap_used)]

use super::*;

fn facts() -> Facts {
    let mut settings = Settings {
        recent_repositories: vec!["/home/someone/secret-project".into()],
        ..Settings::default()
    };
    settings.editor.executable = "/home/someone/bin/editor".into();
    Facts {
        app_version: "0.1.0",
        debug_build: false,
        os: "linux",
        arch: "x86_64",
        git: Ok("2.47.1".into()),
        git_no_lazy_fetch: true,
        git_sha256: true,
        settings: SettingsFacts::from(&settings),
        repository: Some(RepositoryFacts {
            object_format: ObjectFormat::Sha1,
            shallow: true,
            linked_worktree: false,
        }),
        watch: Some("file system events"),
        updates_paused: true,
        comparison_windows: 2,
        worktrees: vec![
            WorktreeState::Clean,
            WorktreeState::Clean,
            WorktreeState::Protected,
        ],
        tokens: vec![
            (TokenStorage::Secure, TokenStatus::Accepted),
            (TokenStorage::Session, TokenStatus::Unused),
        ],
        disk_cache_bytes: 3 * 1024 * 1024 + 1,
        errors: Vec::new(),
    }
}

#[test]
fn summarizes_versions_features_and_counts() {
    let report = render(&facts());
    for expected in [
        "Application: 0.1.0",
        "System: linux x86_64",
        "Git: 2.47.1 (lazy-fetch protection available, SHA-256 repositories supported)",
        "  automatic updates on, update checks off",
        "  disk cache on (512 MiB limit)",
        "editor system",
        "Repository: open (Sha1 objects, shallow)",
        "Live updates: file system events, paused",
        "Comparison windows open: 2",
        "Temporary worktrees: 2 unchanged, 1 kept, 0 interrupted",
        "Saved tokens: 1 in secure storage, 1 for this session (1 accepted, 0 rejected, 1 unused)",
        "Disk cache in use: 4 MiB",
        "Recent errors: none",
    ] {
        assert!(
            report.contains(expected),
            "missing {expected:?} in\n{report}"
        );
    }
    // Settings that name places are never part of the report.
    assert!(!report.contains("someone"));
}

#[test]
fn lists_recent_errors_by_command_and_code_only() {
    let mut facts = facts();
    facts.git = Err(ErrorCode::GitNotFound);
    facts.errors = vec![
        RecentError {
            command: "fetch_remote".into(),
            code: ErrorCode::AuthenticationRequired,
            seconds_ago: 30,
        },
        RecentError {
            command: "C:\\Users\\someone\\repo token=ghp_secret".into(),
            code: ErrorCode::Io,
            seconds_ago: 5,
        },
    ];
    let report = render(&facts);
    assert!(report.contains("Git: unavailable (GIT_NOT_FOUND)"));
    let newest = report.find("5 s ago: (other) failed with IO").unwrap();
    let older = report
        .find("30 s ago: fetch_remote failed with AUTHENTICATION_REQUIRED")
        .unwrap();
    assert!(newest < older);
    assert!(!report.contains("someone"));
    assert!(!report.contains("ghp_"));
}

#[test]
fn keeps_only_the_most_recent_errors() {
    let mut facts = facts();
    facts.errors = (0..50)
        .map(|i| RecentError {
            command: "compare_selection".into(),
            code: ErrorCode::StaleGeneration,
            seconds_ago: i,
        })
        .collect();
    let report = render(&facts);
    assert_eq!(
        report.matches("compare_selection failed").count(),
        MAX_ERRORS
    );
    assert!(report.contains("19 s ago"));
    assert!(!report.contains("20 s ago"));
}

#[test]
fn accepts_only_plain_command_names() {
    assert_eq!(command_name("open_in_editor"), "open_in_editor");
    for odd in [
        "",
        "Open",
        "a b",
        "../x",
        "x=1",
        &"a".repeat(MAX_COMMAND + 1),
    ] {
        assert_eq!(command_name(odd), "(other)", "{odd}");
    }
}
