//! Git itself runs the Myostrata executable as its credential helper, through
//! Git's shell, and receives the saved token only for the host and
//! repository it was saved for.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

use myostrata_lib::auth::broker::Broker;
use myostrata_lib::auth::helper::helper_setting;
use myostrata_lib::auth::tokens::{TokenAccount, TokenStatus, TokenStorage};
use zeroize::Zeroizing;

const SECRET: &str = "github_pat_INTEGRATIONSECRET";

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap()
}

fn start(runtime: &tokio::runtime::Runtime) -> Broker {
    let account = TokenAccount {
        id: "it".into(),
        host: "github.com".into(),
        repository: Some("octo/repo".into()),
        username: "octocat".into(),
        storage: TokenStorage::Session,
        status: TokenStatus::Unused,
        saved_at_ms: 0,
        used_at_ms: None,
    };
    runtime
        .block_on(Broker::start(account, Zeroizing::new(SECRET.into())))
        .unwrap()
}

/// Runs `git credential <action>` with only the app's helper, isolated from
/// machine-wide configuration and prompts.
fn git_credential(broker: &Broker, action: &str, input: &str) -> (bool, String) {
    let dir = tempfile::tempdir().unwrap();
    let global = dir.path().join("gitconfig");
    std::fs::write(&global, "").unwrap();
    // `MYOSTRATA_TEST_HELPER` checks another build, such as a Windows GUI
    // subsystem one, with the same test.
    let executable = std::env::var_os("MYOSTRATA_TEST_HELPER").map_or_else(
        || env!("CARGO_BIN_EXE_myostrata").into(),
        std::path::PathBuf::from,
    );
    let helper = helper_setting(&executable).unwrap();
    let mut child = Command::new("git")
        .args([
            "-c",
            "credential.helper=",
            "-c",
            &helper,
            "-c",
            "credential.useHttpPath=true",
            "-c",
            "credential.interactive=false",
            "credential",
            action,
        ])
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", &global)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GCM_INTERACTIVE", "never")
        .env_remove("GIT_ASKPASS")
        .env_remove("SSH_ASKPASS")
        .envs(broker.env())
        .current_dir(dir.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    let output = child.wait_with_output().unwrap();
    (
        output.status.success(),
        String::from_utf8_lossy(&output.stdout).into_owned(),
    )
}

#[test]
fn git_gets_the_token_through_the_helper_for_its_scope_only() {
    let runtime = runtime();
    let broker = start(&runtime);

    let (ok, output) = git_credential(
        &broker,
        "fill",
        "protocol=https\nhost=github.com\npath=octo/repo.git\n\n",
    );
    assert!(ok, "{output}");
    assert!(output.contains("username=octocat\n"), "{output}");
    assert!(output.contains(&format!("password={SECRET}\n")), "{output}");

    for request in [
        "protocol=https\nhost=example.com\npath=octo/repo.git\n\n",
        "protocol=https\nhost=github.com\npath=octo/other.git\n\n",
    ] {
        let (ok, output) = git_credential(&broker, "fill", request);
        assert!(!ok, "{request}");
        assert!(!output.contains(SECRET), "{request}");
    }

    let accepted = format!(
        "protocol=https\nhost=github.com\npath=octo/repo.git\nusername=octocat\npassword={SECRET}\n\n"
    );
    let (ok, _) = git_credential(&broker, "approve", &accepted);
    assert!(ok);
    assert_eq!(
        runtime.block_on(broker.finish()),
        Some(TokenStatus::Accepted)
    );
}
