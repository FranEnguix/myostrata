//! The broker and the helper's client side, over a real channel.

use super::*;
use crate::auth::helper;
use crate::auth::tokens::TokenStorage;
use crate::test_support::block_on;

const SECRET: &str = "github_pat_TESTSECRET";

fn account(repository: Option<&str>) -> TokenAccount {
    TokenAccount {
        id: "a1".into(),
        host: "github.com".into(),
        repository: repository.map(Into::into),
        username: "octocat".into(),
        storage: TokenStorage::Session,
        status: TokenStatus::Unused,
        saved_at_ms: 0,
        used_at_ms: None,
    }
}

fn start(repository: Option<&str>) -> Broker {
    block_on(Broker::start(
        account(repository),
        Zeroizing::new(SECRET.to_owned()),
    ))
    .unwrap()
}

/// What the helper prints for `action` with Git's `request`.
fn ask(broker: &Broker, key: Option<&str>, action: &str, request: &str) -> String {
    let env = broker.env();
    let endpoint = env[0].1.clone();
    let key = key.map_or_else(|| env[1].1.to_string_lossy().into_owned(), str::to_owned);
    let mut output = Vec::new();
    helper::run(
        &endpoint,
        &key,
        action,
        &mut request.as_bytes(),
        &mut output,
    )
    .unwrap();
    String::from_utf8(output).unwrap()
}

#[test]
fn answers_only_requests_for_the_saved_scope() {
    let broker = start(Some("octo/repo"));
    let granted = "username=octocat\npassword=github_pat_TESTSECRET\n\n";
    assert_eq!(
        ask(
            &broker,
            None,
            "get",
            "protocol=https\nhost=GitHub.com\npath=Octo/Repo.git\n"
        ),
        granted
    );
    for request in [
        // Another host, including one that only starts like it.
        "protocol=https\nhost=github.com.evil.example\npath=octo/repo.git\n",
        "protocol=https\nhost=gitlab.com\npath=octo/repo.git\n",
        // Not HTTPS.
        "protocol=http\nhost=github.com\npath=octo/repo.git\n",
        // Another repository, or none named.
        "protocol=https\nhost=github.com\npath=octo/other.git\n",
        "protocol=https\nhost=github.com\n",
    ] {
        assert_eq!(ask(&broker, None, "get", request), "\n", "{request}");
    }
    // A caller without the key gets nothing.
    assert_eq!(
        ask(
            &broker,
            Some("0000"),
            "get",
            "protocol=https\nhost=github.com\npath=octo/repo.git\n"
        ),
        "\n"
    );
    assert_eq!(block_on(broker.finish()), None);
}

#[test]
fn stops_answering_after_a_few_requests() {
    let broker = start(None);
    let request = "protocol=https\nhost=github.com\npath=any/repo.git\n";
    for _ in 0..MAX_ANSWERS {
        assert!(ask(&broker, None, "get", request).contains(SECRET));
    }
    assert_eq!(ask(&broker, None, "get", request), "\n");
}

#[test]
fn reports_whether_the_remote_accepted_the_token() {
    let broker = start(None);
    let base = "protocol=https\nhost=github.com\npath=x/y.git\nusername=octocat\n";
    // Store and erase calls print nothing and need the token itself.
    assert_eq!(
        ask(&broker, None, "store", &format!("{base}password=other\n")),
        ""
    );
    assert_eq!(block_on(broker.finish()), None);

    let broker = start(None);
    ask(
        &broker,
        None,
        "store",
        &format!("{base}password={SECRET}\n"),
    );
    assert_eq!(block_on(broker.finish()), Some(TokenStatus::Accepted));

    let broker = start(None);
    ask(
        &broker,
        None,
        "erase",
        &format!("{base}password={SECRET}\n"),
    );
    assert_eq!(block_on(broker.finish()), Some(TokenStatus::Rejected));
}

#[test]
fn closes_the_channel_when_the_fetch_ends() {
    let broker = start(None);
    let env = broker.env();
    assert_eq!(block_on(broker.finish()), None);
    let mut output = Vec::new();
    let result = helper::run(
        &env[0].1,
        &env[1].1.to_string_lossy(),
        "get",
        &mut "protocol=https\nhost=github.com\n".as_bytes(),
        &mut output,
    );
    assert!(result.is_err());
    assert!(output.is_empty());
}
