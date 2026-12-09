use super::*;
use crate::test_support::{block_on, Fixture};

fn records(entries: &[(&str, &str, &str)]) -> Vec<u8> {
    let mut output = Vec::new();
    for (scope, key, value) in entries {
        output.extend_from_slice(format!("{scope}\0{key}\n{value}\0").as_bytes());
    }
    output
}

#[test]
fn finds_the_helpers_git_asks_for_github() {
    let output = records(&[
        ("system", "credential.helper", "manager"),
        ("global", "credential.helper", ""),
        ("global", "credential.helper", "osxkeychain"),
        ("global", "credential.https://github.com.helper", ""),
        (
            "global",
            "credential.https://github.com.helper",
            "!gh auth git-credential",
        ),
        ("global", "credential.https://gitlab.com.helper", "other"),
        ("local", "credential.helper", "!evil"),
        ("command", "credential.helper", ""),
    ]);
    // The empty values clear what came before; the repository's and the
    // command line's entries are not the user's.
    assert_eq!(effective_helpers(&output), ["!gh auth git-credential"]);

    let output = records(&[
        (
            "system",
            "credential.helper",
            "C:/Program\\ Files/Git/mingw64/bin/git-credential-manager.exe",
        ),
        (
            "global",
            "credential.https://github.com/octo/repo.helper",
            "scoped",
        ),
    ]);
    let helpers = effective_helpers(&output);
    assert_eq!(helpers.len(), 1);
    assert!(is_gcm(&helpers[0]));
    assert!(is_gcm("manager-core"));
    assert!(!is_gcm("store"));
}

#[test]
fn accepts_only_plain_account_names() {
    for name in ["octocat", "octo-cat", "user@example.com", "a.b_c"] {
        assert!(valid_account(name), "{name}");
    }
    for name in ["", "-x", "--url", "a b", "a\nb", "a;b"] {
        assert!(!valid_account(name), "{name}");
    }
    let error = block_on(sign_in(
        &Fixture::new().runtime(),
        Some("--url=https://evil.example"),
        &CancellationToken::new(),
    ))
    .unwrap_err();
    assert_eq!(error.code, ErrorCode::InvalidArgument);
}

#[test]
fn runs_where_no_repository_can_be_found() {
    let fx = Fixture::new();
    let neutral = fx.root.join("neutral");
    std::fs::create_dir_all(&neutral).unwrap();
    let runtime = Arc::new(GitRuntime::new(
        fx.runtime().executable().to_path_buf(),
        neutral.clone(),
        true,
    ));
    let probe = |command: crate::git::command::GitCommand| {
        block_on(command.args(["rev-parse", "--is-inside-work-tree"]).run())
            .unwrap()
            .success()
    };
    // The folder is inside a repository, yet Git does not find it.
    assert!(probe(runtime.command(&neutral)));
    assert!(!probe(runtime.global_command().outside_repositories()));
}
