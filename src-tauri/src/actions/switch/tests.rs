//! Branch switching against real repositories.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use super::*;
use crate::repository::discover;
use crate::test_support::{block_on, Fixture};

/// `main` with `shared.txt`; `feature` adds `feature.txt` and edits
/// `shared.txt`. `main` is checked out.
fn branches() -> Fixture {
    let fx = Fixture::new();
    fx.write("shared.txt", "base\n");
    fx.commit_all("base");
    fx.git(&["switch", "-q", "-c", "feature"]);
    fx.write("shared.txt", "feature\n");
    fx.write("feature.txt", "only on feature\n");
    fx.commit_all("feature");
    fx.git(&["switch", "-q", "main"]);
    fx
}

fn location(fx: &Fixture) -> RepositoryLocation {
    block_on(discover(&fx.runtime(), &fx.root)).unwrap()
}

fn check(fx: &Fixture, destination: &str) -> SwitchCheck {
    block_on(check_switch(
        &fx.runtime(),
        &location(fx),
        destination,
        &CancellationToken::new(),
    ))
    .unwrap()
}

fn switch(fx: &Fixture, destination: &str) -> SwitchOutcome {
    block_on(switch_branch(
        &fx.runtime(),
        &location(fx),
        destination,
        &CancellationToken::new(),
    ))
    .unwrap()
}

fn kinds(check: &SwitchCheck) -> Vec<String> {
    check
        .blockers
        .iter()
        .map(|b| {
            serde_json::to_value(b).unwrap()["kind"]
                .as_str()
                .unwrap()
                .to_owned()
        })
        .collect()
}

fn read(fx: &Fixture, path: &str) -> String {
    std::fs::read_to_string(fx.root.join(path)).unwrap()
}

#[test]
fn switches_a_clean_worktree_to_an_existing_branch() {
    let fx = branches();
    let ready = check(&fx, "refs/heads/feature");
    assert_eq!(ready.blockers, []);
    assert_eq!(ready.current_ref.as_deref(), Some("refs/heads/main"));
    assert_eq!(ready.current_commit, Some(fx.rev("main")));
    assert_eq!(ready.destination_commit, Some(fx.rev("feature")));
    assert_eq!(ready.changed_files, 2);

    assert_eq!(
        switch(&fx, "refs/heads/feature"),
        SwitchOutcome::Switched {
            ref_name: "refs/heads/feature".into()
        }
    );
    assert_eq!(
        fx.git(&["symbolic-ref", "HEAD"]).trim(),
        "refs/heads/feature"
    );
    assert_eq!(read(&fx, "shared.txt"), "feature\n");
    assert_eq!(read(&fx, "feature.txt"), "only on feature\n");
}

#[test]
fn refuses_missing_current_and_invalid_destinations() {
    let fx = branches();
    assert_eq!(kinds(&check(&fx, "refs/heads/main")), ["alreadyCurrent"]);
    assert_eq!(kinds(&check(&fx, "refs/heads/nope")), ["missingBranch"]);
    for invalid in [
        "refs/tags/v1",
        "feature",
        "refs/heads/-x",
        "refs/heads/a..b",
    ] {
        assert_eq!(kinds(&check(&fx, invalid)), ["missingBranch"], "{invalid}");
    }
    let empty = Fixture::new();
    assert!(kinds(&check(&empty, "refs/heads/feature")).contains(&"noCommits".to_owned()));
}

#[test]
fn reports_every_kind_of_local_work_and_never_switches_over_it() {
    let fx = branches();
    fx.write("staged.txt", "new\n");
    fx.git(&["add", "staged.txt"]);
    fx.write("shared.txt", "edited\n");
    fx.write("loose.txt", "untracked\n");
    let blocked = check(&fx, "refs/heads/feature");
    assert_eq!(
        kinds(&blocked),
        ["stagedChanges", "unstagedChanges", "untrackedFiles"]
    );
    match &blocked.blockers[1] {
        SwitchBlocker::UnstagedChanges { paths } => {
            assert_eq!(paths.count, 1);
            assert_eq!(paths.examples, ["shared.txt"]);
        }
        other => panic!("{other:?}"),
    }
    assert!(matches!(
        switch(&fx, "refs/heads/feature"),
        SwitchOutcome::Blocked { .. }
    ));
    assert_eq!(fx.git(&["symbolic-ref", "HEAD"]).trim(), "refs/heads/main");
    assert_eq!(read(&fx, "shared.txt"), "edited\n");
}

#[test]
fn refuses_operations_flags_and_branches_used_elsewhere() {
    let fx = branches();
    fx.write("other.txt", "o\n");
    fx.commit_all("other");
    fx.git(&["update-index", "--skip-worktree", "shared.txt"]);
    fx.git(&["update-index", "--assume-unchanged", "other.txt"]);
    std::fs::write(fx.root.join(".git/MERGE_HEAD"), fx.rev("feature").as_str()).unwrap();
    let elsewhere = fx.dir.path().join("elsewhere");
    fx.git(&["branch", "-q", "topic"]);
    fx.git(&[
        "worktree",
        "add",
        "-q",
        elsewhere.to_str().unwrap(),
        "topic",
    ]);
    let blocked = check(&fx, "refs/heads/topic");
    assert_eq!(
        kinds(&blocked),
        [
            "checkedOutElsewhere",
            "operationInProgress",
            "skipWorktree",
            "assumeUnchanged"
        ]
    );
}

#[test]
fn refuses_to_write_over_or_into_ignored_files_and_to_change_submodules() {
    let fx = Fixture::new();
    fx.write(".gitignore", "build/\nnotes.txt\n");
    fx.write("a.txt", "a\n");
    let base = fx.commit_all("base");
    fx.git(&["switch", "-q", "-c", "feature"]);
    fx.write("build/out.txt", "tracked on feature\n");
    fx.write("notes.txt", "tracked on feature\n");
    fx.git(&["add", "-f", "build/out.txt", "notes.txt"]);
    let cacheinfo = format!("160000,{base},vendor/sub");
    fx.git(&["update-index", "--add", "--cacheinfo", &cacheinfo]);
    fx.git(&["commit", "-q", "-m", "feature"]);
    fx.git(&["switch", "-q", "main"]);
    // Ignored files the switch would replace.
    fx.write("build/out.txt", "local build output\n");
    fx.write("notes.txt", "my notes\n");

    let blocked = check(&fx, "refs/heads/feature");
    assert_eq!(kinds(&blocked), ["submodules", "ignoredFiles"]);
    match &blocked.blockers[1] {
        SwitchBlocker::IgnoredFiles { paths } => {
            assert_eq!(paths.examples, ["build/out.txt", "notes.txt"]);
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(read(&fx, "notes.txt"), "my notes\n");
}

#[test]
fn checks_and_switches_never_run_repository_filters() {
    let fx = branches();
    fx.write(".gitattributes", "*.txt filter=probe\n");
    fx.commit_all("attributes");
    fx.git(&[
        "config",
        "filter.probe.clean",
        "echo ran > ../clean-ran; cat",
    ]);
    fx.git(&[
        "config",
        "filter.probe.smudge",
        "echo ran > ../smudge-ran; cat",
    ]);
    // Same contents, new timestamp: comparing it would run the clean filter.
    fx.write("shared.txt", "base\n");
    let blocked = check(&fx, "refs/heads/feature");
    assert!(kinds(&blocked).contains(&"filters".to_owned()));
    assert!(matches!(
        switch(&fx, "refs/heads/feature"),
        SwitchOutcome::Blocked { .. }
    ));
    let parent = fx.root.parent().unwrap();
    assert!(!parent.join("clean-ran").exists(), "a clean filter ran");
    assert!(!parent.join("smudge-ran").exists(), "a smudge filter ran");
}

#[test]
fn finds_ignored_entries_in_the_way() {
    let ignored = [
        "build/".to_owned(),
        "notes.txt".to_owned(),
        "Cache/".to_owned(),
    ];
    let written = [
        "build/out.txt",
        "notes.txt",
        "notes.txt/inner",
        "cache/x",
        "src/build/y",
        "Cache",
    ];
    assert_eq!(
        ignored_conflicts(&written, &ignored, false),
        ["build/out.txt", "notes.txt", "notes.txt/inner", "Cache"]
    );
    assert_eq!(
        ignored_conflicts(&written, &ignored, true),
        [
            "build/out.txt",
            "notes.txt",
            "notes.txt/inner",
            "cache/x",
            "Cache"
        ]
    );
    // A file written where an ignored directory holds files.
    let deep = ["out/gen/a.o".to_owned()];
    assert_eq!(ignored_conflicts(&["out/gen"], &deep, false), ["out/gen"]);
}

#[test]
fn finds_paths_that_differ_only_in_case() {
    let tree = [
        "README.md",
        "Readme.md",
        "src/A.rs",
        "Src/b.rs",
        "docs/x.md",
    ]
    .map(String::from);
    assert_eq!(case_collisions(&tree), ["Readme.md", "Src"]);
}

#[test]
fn reads_worktree_listings() {
    let listing = [
        "worktree /repo",
        "HEAD abc",
        "branch refs/heads/main",
        "worktree /other",
        "HEAD def",
        "branch refs/heads/topic",
        "worktree /detached",
        "HEAD 123",
        "detached",
    ]
    .map(String::from);
    assert_eq!(
        checked_out_elsewhere(&listing, "refs/heads/topic").as_deref(),
        Some("/other")
    );
    assert_eq!(checked_out_elsewhere(&listing, "refs/heads/x"), None);
}
