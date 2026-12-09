use super::*;

#[test]
fn reads_https_targets() {
    let target = |url: &str| https_target(url).map(|t| (t.host, t.path));
    assert_eq!(
        target("https://GitHub.com/Octo/Repo.git"),
        Some(("github.com".into(), "octo/repo".into()))
    );
    assert_eq!(
        target("https://user@github.com:443/octo/repo/?x=1"),
        Some(("github.com".into(), "octo/repo".into()))
    );
    assert_eq!(
        target("HTTPS://git.example.com:8443/group/sub/repo"),
        Some(("git.example.com:8443".into(), "group/sub/repo".into()))
    );
    assert_eq!(
        target("https://github.com"),
        Some(("github.com".into(), String::new()))
    );
    for url in [
        "http://github.com/octo/repo",
        "ssh://git@github.com/octo/repo",
        "git@github.com:octo/repo.git",
        "https:///octo/repo",
        "https://-evil/octo",
        "https://bad host/x",
    ] {
        assert_eq!(target(url), None, "{url}");
    }
}

#[test]
fn validates_repository_scopes() {
    assert_eq!(parse_repository_scope("  ").unwrap(), None);
    assert_eq!(
        parse_repository_scope("/Octo-Org/octo.repo.git/").unwrap(),
        Some("octo-org/octo.repo".into())
    );
    assert_eq!(
        parse_repository_scope("group/sub_group/repo").unwrap(),
        Some("group/sub_group/repo".into())
    );
    for bad in [
        "octo/../repo",
        "octo//repo",
        "octo/re po",
        "octo/repo?x",
        "https://github.com/x",
    ] {
        assert!(parse_repository_scope(bad).is_err(), "{bad}");
    }
}
