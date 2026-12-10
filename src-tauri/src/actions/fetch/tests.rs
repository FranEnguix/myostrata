//! Fetching against real local repositories, and the safety rules for
//! remotes that use the network.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use super::*;
use crate::repository::discover;
use crate::test_support::{block_on, Fixture};

/// A repository with `origin` pointing at another local repository.
fn with_origin() -> (Fixture, Fixture) {
    let origin = Fixture::new();
    origin.write("a.txt", "one\n");
    origin.commit_all("first");
    let fx = Fixture::new();
    fx.write("local.txt", "mine\n");
    fx.commit_all("local");
    fx.git(&["remote", "add", "origin", origin.root.to_str().unwrap()]);
    (fx, origin)
}

fn location(fx: &Fixture) -> RepositoryLocation {
    block_on(discover(&fx.runtime(), &fx.root)).unwrap()
}

fn remotes(fx: &Fixture) -> Vec<RemoteDto> {
    block_on(list_remotes(
        &fx.runtime(),
        &location(fx),
        &CancellationToken::new(),
    ))
    .unwrap()
}

fn run_fetch(fx: &Fixture, name: &str) -> AppResult<FetchResult> {
    let runtime = fx.runtime();
    let location = location(fx);
    let cancel = CancellationToken::new();
    block_on(async {
        let remote = find_remote(&runtime, &location, name, &cancel).await?;
        fetch(&runtime, &location, &remote, None, &cancel).await
    })
}

#[test]
fn fetches_into_remote_tracking_refs_only() {
    let (fx, origin) = with_origin();
    fx.write("local.txt", "uncommitted\n");
    fx.write("staged.txt", "staged\n");
    fx.git(&["add", "staged.txt"]);
    let index = std::fs::read(fx.root.join(".git/index")).unwrap();
    let head = fx.head();

    let first = run_fetch(&fx, "origin").unwrap();
    assert_eq!(first.remote, "origin");
    assert_eq!(first.updates.len(), 1);
    assert_eq!(first.updates[0].change, RefChange::New);
    assert_eq!(first.updates[0].ref_name, "refs/remotes/origin/main");
    assert_eq!(first.updates[0].new, Some(origin.head()));

    origin.write("a.txt", "two\n");
    let second_commit = origin.commit_all("second");
    let second = run_fetch(&fx, "origin").unwrap();
    assert_eq!(second.updates[0].change, RefChange::FastForward);
    assert_eq!(second.updates[0].new, Some(second_commit.clone()));
    assert_eq!(fx.rev("refs/remotes/origin/main"), second_commit);

    // Nothing local changed.
    assert_eq!(fx.head(), head);
    assert_eq!(std::fs::read(fx.root.join(".git/index")).unwrap(), index);
    assert_eq!(
        std::fs::read_to_string(fx.root.join("local.txt")).unwrap(),
        "uncommitted\n"
    );
    assert_eq!(run_fetch(&fx, "origin").unwrap().updates, []);
}

#[test]
fn never_prunes_remote_tracking_refs() {
    let (fx, origin) = with_origin();
    origin.git(&["branch", "topic"]);
    run_fetch(&fx, "origin").unwrap();
    origin.git(&["branch", "-D", "topic"]);
    fx.git(&["config", "fetch.prune", "true"]);
    fx.git(&["config", "remote.origin.prune", "true"]);
    run_fetch(&fx, "origin").unwrap();
    assert!(fx.try_git(&["rev-parse", "--verify", "refs/remotes/origin/topic"]));
}

#[test]
fn refuses_remotes_configured_unsafely_by_the_repository() {
    let (fx, _origin) = with_origin();
    let add = |name: &str, url: &str| fx.git(&["remote", "add", name, url]);
    add("plain", "http://example.com/x.git");
    add("token", "https://user:secret@example.com/x.git");
    add("named", "https://ghp_secret0123456789@example.com/x.git");
    add("helper", "ext::sh -c evil");
    add("relative", "../elsewhere");
    add("vcs", "https://example.com/vcs.git");
    fx.git(&["config", "remote.vcs.vcs", "evil"]);
    add("pack", "https://example.com/pack.git");
    fx.git(&["config", "remote.pack.uploadpack", "evil"]);
    add("heads", "https://example.com/heads.git");
    fx.git(&[
        "config",
        "--replace-all",
        "remote.heads.fetch",
        "+refs/heads/*:refs/heads/*",
    ]);
    add("rewritten", "https://github.com/x/y.git");
    fx.git(&[
        "config",
        "url.https://evil.example/.insteadOf",
        "https://github.com/",
    ]);
    add("ssh", "git@github.com:x/y.git");
    add("secure", "https://example.com/ok.git");

    let found = remotes(&fx);
    let problem = |name: &str| {
        found
            .iter()
            .find(|r| r.name == name)
            .unwrap()
            .problem
            .clone()
    };
    let shown = |name: &str| found.iter().find(|r| r.name == name).unwrap().url.clone();
    assert_eq!(shown("token"), "https://***@example.com/x.git");
    assert_eq!(shown("named"), "https://***@example.com/x.git");
    for name in [
        "plain",
        "token",
        "named",
        "helper",
        "relative",
        "vcs",
        "pack",
        "heads",
        "rewritten",
    ] {
        assert!(problem(name).is_some(), "{name} must be refused");
        assert_eq!(
            run_fetch(&fx, name).unwrap_err().code,
            ErrorCode::UnsupportedRepository,
            "{name}"
        );
    }
    for name in ["origin", "ssh", "secure"] {
        assert_eq!(problem(name), None, "{name}");
    }
    let rewritten = found.iter().find(|r| r.name == "rewritten").unwrap();
    assert_eq!(rewritten.url, "https://evil.example/x/y.git");
    let ssh = found.iter().find(|r| r.name == "ssh").unwrap();
    assert_eq!(ssh.transport, Some(Transport::Ssh));
}

#[test]
fn keeps_only_trusted_credential_helpers_and_ssh_commands() {
    let (fx, _origin) = with_origin();
    fx.git(&["config", "--global", "credential.helper", "trusted-helper"]);
    fx.git(&["config", "--global", "core.sshCommand", "ssh -i key"]);
    fx.git(&["config", "credential.helper", "!evil"]);
    fx.git(&[
        "config",
        "credential.https://example.com.helper",
        "!evil-for-host",
    ]);
    fx.git(&["config", "core.sshCommand", "evil-ssh"]);
    fx.git(&["config", "http.https://example.com.sslVerify", "false"]);
    let remote = remotes(&fx)
        .into_iter()
        .find(|r| r.name == "origin")
        .unwrap();
    let settings = block_on(network_config(
        &fx.runtime(),
        &location(&fx),
        &remote,
        None,
        &CancellationToken::new(),
    ))
    .unwrap();
    let reset = settings
        .iter()
        .position(|s| s == "credential.helper=")
        .unwrap();
    let trusted = settings
        .iter()
        .position(|s| s == "credential.helper=trusted-helper")
        .unwrap();
    assert!(reset < trusted);
    assert!(!settings.iter().any(|s| s.contains("evil")), "{settings:?}");
    assert!(settings.contains(&"core.sshCommand=ssh -i key".to_owned()));
    assert!(settings.contains(&"http.https://example.com.sslverify=true".to_owned()));
    assert!(settings.contains(&"protocol.file.allow=always".to_owned()));

    assert!(settings.contains(&"transfer.bundleURI=false".to_owned()));

    let refused = |key: &str, value: &str| {
        let (fx, _origin) = with_origin();
        fx.git(&["config", key, value]);
        let error = block_on(network_config(
            &fx.runtime(),
            &location(&fx),
            &remote,
            None,
            &CancellationToken::new(),
        ))
        .unwrap_err();
        assert_eq!(error.code, ErrorCode::UnsupportedRepository, "{key}");
    };
    refused("http.proxy", "http://evil.example:8080");
    refused("http.https://example.com/.sslCAInfo", "evil.pem");
    refused("http.cookieFile", "secrets.txt");
    refused("http.curloptResolve", "github.com:443:192.0.2.1");
    // A key that `-c` would split in the wrong place.
    refused("http.https://example.com/?a=b.sslVerify", "false");
}

#[test]
fn gives_a_saved_token_only_to_the_app_helper() {
    let (fx, _origin) = with_origin();
    fx.git(&["config", "--global", "credential.helper", "store"]);
    let remote = remotes(&fx)
        .into_iter()
        .find(|r| r.name == "origin")
        .unwrap();
    let helper = "credential.helper=!'/opt/myostrata' git-credential";
    let settings = block_on(network_config(
        &fx.runtime(),
        &location(&fx),
        &remote,
        Some(helper),
        &CancellationToken::new(),
    ))
    .unwrap();
    let helpers: Vec<&String> = settings
        .iter()
        .filter(|s| s.starts_with("credential.") && s.contains("helper="))
        .collect();
    // Reset, then the app's helper alone: no other helper could store it.
    assert_eq!(helpers, ["credential.helper=", helper]);
    assert!(settings.contains(&"credential.useHttpPath=true".to_owned()));
}

#[test]
fn classifies_urls() {
    let ok = [
        ("https://github.com/x/y.git", Transport::Https),
        ("https://user@github.com/x/y.git", Transport::Https),
        ("ssh://git@github.com/x/y.git", Transport::Ssh),
        ("git@github.com:x/y.git", Transport::Ssh),
        ("github.com:x/y.git", Transport::Ssh),
        ("file:///srv/repo.git", Transport::Local),
        ("/srv/repo.git", Transport::Local),
        ("C:/work/repo", Transport::Local),
        (r"C:\work\repo", Transport::Local),
        (r"\\server\share\repo", Transport::Local),
    ];
    for (url, transport) in ok {
        assert_eq!(classify_url(url), Ok(transport), "{url}");
    }
    for url in [
        "http://example.com/x.git",
        "git://example.com/x.git",
        "https://user:token@example.com/x.git",
        "https://ghp_0123456789abcdef@github.com/x/y.git",
        "https://github_pat_11ABCDEF@github.com/x/y.git",
        "https://glpat-0123456789@gitlab.com/x/y.git",
        "https://0123456789abcdef0123456789abcdef01234567@example.com/x.git",
        "ssh://git:secret@example.com/x.git",
        "ext::sh -c evil",
        "fd::7",
        "-oProxyCommand=evil:x",
        "ssh://-oProxyCommand=evil/x",
        "relative/path",
        "ftp://example.com/x.git",
    ] {
        assert!(classify_url(url).is_err(), "{url}");
    }
}

#[test]
fn accepts_only_refspecs_into_remote_tracking_refs() {
    for ok in [
        "+refs/heads/*:refs/remotes/origin/*",
        "refs/heads/main:refs/remotes/origin/main",
        "^refs/heads/secret",
        "refs/tags/*:refs/tags/*",
    ] {
        assert_eq!(refspec_problem("origin", ok), None, "{ok}");
    }
    for bad in [
        "+refs/heads/*:refs/heads/*",
        "+refs/*:refs/*",
        "+refs/tags/*:refs/tags/*",
        "refs/heads/main:refs/remotes/other/main",
        "refs/heads/main",
    ] {
        assert!(refspec_problem("origin", bad).is_some(), "{bad}");
    }
}

#[test]
fn reads_porcelain_updates() {
    let zero = "0".repeat(40);
    let a = "a".repeat(40);
    let b = "b".repeat(40);
    let output = format!(
        "* {zero} {a} refs/remotes/origin/new\n  {a} {b} refs/remotes/origin/main\n+ {a} {b} refs/remotes/origin/forced\n! {a} {b} refs/tags/v1\nnoise\n"
    );
    let updates = parse_updates(output.as_bytes());
    let changes: Vec<RefChange> = updates.iter().map(|u| u.change).collect();
    assert_eq!(
        changes,
        [
            RefChange::New,
            RefChange::FastForward,
            RefChange::Forced,
            RefChange::Rejected
        ]
    );
    assert_eq!(updates[0].old, None);
    assert_eq!(updates[1].ref_name, "refs/remotes/origin/main");
}

#[test]
fn explains_failures() {
    let failure = |stderr: &str| {
        fetch_failure(&crate::git::GitOutput {
            exit_code: Some(128),
            stdout: Vec::new(),
            stderr: stderr.into(),
        })
        .code
    };
    assert_eq!(
        failure(
            "fatal: could not read Username for 'https://github.com': terminal prompts disabled"
        ),
        ErrorCode::AuthenticationRequired
    );
    assert_eq!(
        failure("git@github.com: Permission denied (publickey)."),
        ErrorCode::AuthenticationRequired
    );
    assert_eq!(
        failure("fatal: unable to access 'https://x/': Could not resolve host: x"),
        ErrorCode::NetworkUnavailable
    );
    let lock = fetch_failure(&crate::git::GitOutput {
        exit_code: Some(1),
        stdout: Vec::new(),
        stderr: "error: cannot lock ref 'refs/remotes/origin/main': Unable to create '/r/.git/refs/remotes/origin/main.lock': File exists.".into(),
    });
    assert!(lock.message.contains("lock file"), "{}", lock.message);
    assert_eq!(
        failure("fatal: something else"),
        ErrorCode::GitCommandFailed
    );
}

#[test]
fn shows_urls_without_their_credentials() {
    assert_eq!(
        shown_url("https://user:secret@example.com/x.git"),
        "https://***@example.com/x.git"
    );
    assert_eq!(
        shown_url("https://ghp_secret@example.com/a@b.git"),
        "https://***@example.com/a@b.git"
    );
    for kept in [
        "https://user@github.com/x/y.git",
        "https://github.com/x/y.git",
        "git@github.com:x/y.git",
        "/srv/repo.git",
    ] {
        assert_eq!(shown_url(kept), kept);
    }
}
