//! Repository-backed tests for discovery, refs and history.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::HashSet;

use tokio_util::sync::CancellationToken;

use super::history::{assign_lanes, list_commits};
use super::refs::{read_refs, HeadState, RefKind};
use crate::error::ErrorCode;
use crate::git::{ObjectFormat, ObjectReader};
use crate::repository::discover;
use crate::test_support::{block_on, Fixture};

#[test]
fn discovers_root_from_subdirectory() {
    let fx = Fixture::new();
    fx.write("src/lib.rs", "pub fn a() {}\n");
    fx.commit_all("init");
    let location = block_on(discover(&fx.runtime(), &fx.root.join("src"))).unwrap();
    assert_eq!(location.worktree_root, fx.root);
    assert!(!location.is_linked_worktree());
    assert_eq!(location.object_format, ObjectFormat::Sha1);
    assert!(!location.is_shallow);
}

#[test]
fn rejects_bare_repository_and_git_dir() {
    let fx = Fixture::new();
    fx.commit_all("init");
    let bare = fx.dir.path().join("bare.git");
    fx.git(&["clone", "-q", "--bare", ".", bare.to_str().unwrap()]);
    let error = block_on(discover(&fx.runtime(), &bare)).unwrap_err();
    assert_eq!(error.code, ErrorCode::BareRepository);

    let error = block_on(discover(&fx.runtime(), &fx.root.join(".git"))).unwrap_err();
    assert_eq!(error.code, ErrorCode::NotARepository);
}

#[test]
fn rejects_plain_directory() {
    let fx = Fixture::new();
    let plain = fx.dir.path().join("plain");
    std::fs::create_dir_all(&plain).unwrap();
    let error = block_on(discover(&fx.runtime(), &plain)).unwrap_err();
    assert_eq!(error.code, ErrorCode::NotARepository);
}

#[test]
fn accepts_local_borrowed_object_stores_and_refuses_unverifiable_ones() {
    let fx = Fixture::new();
    fx.write("a.txt", "1");
    fx.commit_all("init");
    let shared = fx.dir.path().join("shared");
    fx.git(&["clone", "-q", "--shared", ".", shared.to_str().unwrap()]);
    let alternates = shared.join(".git/objects/info/alternates");
    assert!(alternates.is_file());
    let location = block_on(discover(&fx.runtime(), &shared)).unwrap();
    assert_eq!(
        location.worktree_root,
        std::fs::canonicalize(&shared)
            .map(crate::repository::normalize_verbatim)
            .unwrap()
    );

    let refused = |contents: &str| {
        std::fs::write(&alternates, contents).unwrap();
        let error = block_on(discover(&fx.runtime(), &shared)).unwrap_err();
        assert_eq!(error.code, ErrorCode::UnsupportedRepository, "{contents:?}");
    };
    let missing = fx.dir.path().join("missing/objects");
    refused(&format!("{}\n", missing.display()));
    // A folder that exists but holds no object store.
    let plain = fx.dir.path().join("plain");
    std::fs::create_dir_all(&plain).unwrap();
    refused(&format!("{}\n", plain.display()));
    refused("\"quoted/objects\"\n");
    if cfg!(windows) {
        refused("\\\\server\\share\\objects\n");
    }
    // A chained store is checked as Git follows it.
    let nested = fx.root.join(".git/objects/info/alternates");
    std::fs::write(&nested, format!("{}\n", missing.display())).unwrap();
    refused(&format!(
        "# borrowed\n{}\n",
        fx.root.join(".git/objects").display()
    ));
    std::fs::remove_file(&nested).unwrap();

    // The list itself must be a plain file.
    std::fs::remove_file(&alternates).unwrap();
    std::fs::create_dir(&alternates).unwrap();
    let error = block_on(discover(&fx.runtime(), &shared)).unwrap_err();
    assert_eq!(error.code, ErrorCode::UnsupportedRepository);
}

#[test]
fn linked_worktree_has_its_own_head() {
    let fx = Fixture::new();
    fx.write("a.txt", "1");
    let first = fx.commit_all("first");
    fx.write("a.txt", "2");
    fx.commit_all("second");
    let linked = fx.dir.path().join("linked");
    fx.git(&[
        "worktree",
        "add",
        "-q",
        "--detach",
        linked.to_str().unwrap(),
        first.as_str(),
    ]);

    let runtime = fx.runtime();
    let location = block_on(discover(&runtime, &linked)).unwrap();
    assert!(location.is_linked_worktree());
    assert_ne!(location.git_dir, location.common_dir);

    let reader = ObjectReader::new(runtime.clone(), &location.worktree_root);
    let refs = block_on(read_refs(&runtime, &location.worktree_root, &reader)).unwrap();
    assert_eq!(refs.head, HeadState::Detached { commit: first });
}

#[test]
fn unborn_head_has_no_commit() {
    let fx = Fixture::new();
    let runtime = fx.runtime();
    let reader = ObjectReader::new(runtime.clone(), &fx.root);
    let refs = block_on(read_refs(&runtime, &fx.root, &reader)).unwrap();
    assert_eq!(
        refs.head,
        HeadState::Branch {
            ref_name: "refs/heads/main".into(),
            commit: None
        }
    );
    assert!(refs.refs.is_empty());
    assert!(refs.tip_commits().is_empty());
}

#[test]
fn lists_branches_tags_and_unsupported_tag_targets() {
    let fx = Fixture::new();
    fx.write("a.txt", "1");
    let first = fx.commit_all("first");
    fx.git(&["tag", "light"]);
    fx.git(&["tag", "-a", "annotated", "-m", "annotated tag"]);
    fx.git(&["tag", "-a", "nested", "-m", "nested", "annotated"]);
    let tree = fx.rev("HEAD^{tree}");
    fx.git(&["tag", "tree-tag", tree.as_str()]);
    fx.git(&["branch", "feature"]);
    fx.write("a.txt", "2");
    fx.commit_all("second");

    let runtime = fx.runtime();
    let reader = ObjectReader::new(runtime.clone(), &fx.root);
    let refs = block_on(read_refs(&runtime, &fx.root, &reader)).unwrap();

    let feature = refs.find("refs/heads/feature").unwrap();
    assert_eq!(feature.kind, RefKind::LocalBranch);
    assert_eq!(feature.commit.as_ref(), Some(&first));
    assert!(!feature.checked_out);
    assert!(refs.find("refs/heads/main").unwrap().checked_out);

    for tag in ["refs/tags/light", "refs/tags/annotated", "refs/tags/nested"] {
        let entry = refs.find(tag).unwrap();
        assert_eq!(entry.kind, RefKind::Tag);
        assert_eq!(entry.commit.as_ref(), Some(&first), "{tag}");
    }
    let tree_tag = refs.find("refs/tags/tree-tag").unwrap();
    assert!(tree_tag.commit.is_none());
    assert!(tree_tag.unsupported_reason.is_some());
}

#[test]
fn history_includes_all_refs_with_merge_lanes() {
    let fx = Fixture::new();
    fx.write("a.txt", "base");
    let base = fx.commit_all("base");
    fx.git(&["switch", "-q", "-c", "feature"]);
    fx.write("b.txt", "feature");
    let feature = fx.commit_all("feature work");
    fx.git(&["switch", "-q", "main"]);
    fx.write("c.txt", "main");
    fx.commit_all("main work");
    fx.git(&["merge", "-q", "--no-ff", "-m", "merge feature", "feature"]);
    let merge = fx.head();
    fx.git(&["switch", "-q", "-c", "side", base.as_str()]);
    fx.write("d.txt", "side");
    let side = fx.commit_all("side work");
    fx.git(&["switch", "-q", "main"]);

    let runtime = fx.runtime();
    let reader = ObjectReader::new(runtime.clone(), &fx.root);
    let refs = block_on(read_refs(&runtime, &fx.root, &reader)).unwrap();
    let commits = block_on(list_commits(
        &runtime,
        &fx.root,
        &refs.tip_commits(),
        CancellationToken::new(),
    ))
    .unwrap();
    assert_eq!(commits.len(), 5);
    let graph = assign_lanes(commits, &HashSet::new());
    let merge_row = &graph.rows[graph.position(&merge).unwrap()];
    assert_eq!(merge_row.parents.len(), 2);
    assert!(graph.position(&side).is_some());
    assert!(graph.position(&feature).is_some());
    // Topological order: every commit appears before its parents.
    for (index, row) in graph.rows.iter().enumerate() {
        for parent in &row.parents {
            assert!(graph.position(parent).unwrap() > index);
        }
    }
    assert_eq!(graph.rows.last().unwrap().id, base);
}

#[test]
fn sha256_repository_is_supported() {
    let fx = Fixture::with_init_args(&["--object-format=sha256"]);
    fx.write("a.txt", "x");
    let head = fx.commit_all("init");
    assert_eq!(head.as_str().len(), 64);
    let runtime = fx.runtime();
    let location = block_on(discover(&runtime, &fx.root)).unwrap();
    assert_eq!(location.object_format, ObjectFormat::Sha256);
    let reader = ObjectReader::new(runtime.clone(), &fx.root);
    let refs = block_on(read_refs(&runtime, &fx.root, &reader)).unwrap();
    assert_eq!(refs.head.commit(), Some(&head));
}
