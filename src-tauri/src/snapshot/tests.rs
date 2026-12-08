//! Repository-backed snapshot tests.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::sync::Arc;

use tokio_util::sync::CancellationToken;

use super::content::{ContentStore, Loaded};
use super::index::index_snapshot;
use super::tree::{capture_tree, commit_tree};
use super::worktree::capture_worktree;
use super::{Content, EntryKind, ReadLimits, Snapshot, UnavailableReason};
use crate::git::{ObjectReader, RepoPath};
use crate::repository::discover;
use crate::test_support::{block_on, Fixture};

fn path(text: &str) -> RepoPath {
    RepoPath::from_git_bytes(text.as_bytes()).unwrap()
}

struct Captured {
    head: Snapshot,
    index: Snapshot,
    worktree: Snapshot,
    store: ContentStore,
}

fn capture_all(fx: &Fixture) -> Captured {
    let runtime = fx.runtime();
    block_on(async {
        let location = discover(&runtime, &fx.root).await.unwrap();
        let reader = Arc::new(ObjectReader::new(runtime.clone(), &location.worktree_root));
        let head_commit = fx.head();
        let tree = commit_tree(&reader, &head_commit).await.unwrap();
        let head = capture_tree(
            &runtime,
            &fx.root,
            &head_commit,
            &tree,
            CancellationToken::new(),
        )
        .await
        .unwrap();
        let (worktree, listing) = capture_worktree(
            &runtime,
            &location,
            ReadLimits::default(),
            CancellationToken::new(),
        )
        .await
        .unwrap();
        let index = index_snapshot(&listing);
        let store = ContentStore::new(reader, ReadLimits::default(), 1024 * 1024);
        Captured {
            head,
            index,
            worktree,
            store,
        }
    })
}

fn text(store: &ContentStore, content: &Content) -> String {
    match block_on(store.load(content)).unwrap() {
        Loaded::Bytes(bytes) => String::from_utf8(bytes.to_vec()).unwrap(),
        Loaded::Unavailable(reason) => panic!("unavailable: {reason:?}"),
    }
}

#[test]
fn head_index_and_working_tree_hold_independent_values() {
    let fx = Fixture::new();
    fx.write(".gitignore", "ignored.txt\n*.log\n");
    fx.write("a.txt", "10");
    fx.write("tracked.log", "tracked but ignored");
    fx.git(&["add", "-f", ".gitignore", "a.txt", "tracked.log"]);
    fx.git(&["commit", "-q", "-m", "init"]);
    fx.write("a.txt", "20");
    fx.git(&["add", "a.txt"]);
    fx.write("a.txt", "30");
    fx.write("untracked.txt", "u");
    fx.write("ignored.txt", "i");
    fx.write("other.log", "ignored untracked");

    let c = capture_all(&fx);
    let a = path("a.txt");
    assert_eq!(text(&c.store, &c.head.entries[&a].content), "10");
    assert_eq!(text(&c.store, &c.index.entries[&a].content), "20");
    assert_eq!(text(&c.store, &c.worktree.entries[&a].content), "30");

    assert!(c.worktree.entries.contains_key(&path("untracked.txt")));
    assert!(!c.index.entries.contains_key(&path("untracked.txt")));
    assert!(!c.worktree.entries.contains_key(&path("ignored.txt")));
    assert!(!c.worktree.entries.contains_key(&path("other.log")));
    // A tracked file matching an ignore rule stays in the working tree.
    assert!(c.worktree.entries.contains_key(&path("tracked.log")));
    assert!(c.worktree.is_complete());
}

#[test]
fn staged_deletion_and_deleted_files() {
    let fx = Fixture::new();
    fx.write("keep.txt", "k");
    fx.write("unstaged-delete.txt", "x");
    fx.write("staged-delete.txt", "y");
    fx.write("cached-only.txt", "z");
    fx.commit_all("init");
    fx.remove("unstaged-delete.txt");
    fx.git(&["rm", "-q", "staged-delete.txt"]);
    fx.git(&["rm", "-q", "--cached", "cached-only.txt"]);

    let c = capture_all(&fx);
    // Deleted on disk only: in index, absent from working tree.
    assert!(c.index.entries.contains_key(&path("unstaged-delete.txt")));
    assert!(!c
        .worktree
        .entries
        .contains_key(&path("unstaged-delete.txt")));
    // Staged deletion: absent from both.
    assert!(!c.index.entries.contains_key(&path("staged-delete.txt")));
    assert!(!c.worktree.entries.contains_key(&path("staged-delete.txt")));
    // Removed from the index but still on disk: an untracked working file.
    assert!(!c.index.entries.contains_key(&path("cached-only.txt")));
    assert!(c.worktree.entries.contains_key(&path("cached-only.txt")));
    assert_eq!(c.head.entries.len(), 4);
}

#[test]
fn intent_to_add_skip_worktree_gitlink_and_nested_repository() {
    let fx = Fixture::new();
    fx.write("skip.txt", "s");
    fx.write("base.txt", "b");
    let base = fx.commit_all("init");
    fx.write("ita.txt", "pending");
    fx.git(&["add", "-N", "ita.txt"]);
    fx.git(&["update-index", "--skip-worktree", "skip.txt"]);
    fx.remove("skip.txt");
    let cacheinfo = format!("160000,{base},vendor/sub");
    fx.git(&["update-index", "--add", "--cacheinfo", &cacheinfo]);
    let nested = fx.root.join("nested");
    std::fs::create_dir_all(&nested).unwrap();
    fx.git_in(&nested, &["init", "-q"]);

    let c = capture_all(&fx);
    let ita = &c.index.entries[&path("ita.txt")];
    assert!(matches!(
        ita.content,
        Content::Unavailable {
            reason: UnavailableReason::IntentToAdd,
            ..
        }
    ));
    assert_eq!(
        text(&c.store, &c.worktree.entries[&path("ita.txt")].content),
        "pending"
    );

    let skip = &c.worktree.entries[&path("skip.txt")];
    assert!(matches!(
        skip.content,
        Content::Unavailable {
            reason: UnavailableReason::NotMaterialized,
            ..
        }
    ));

    let sub = &c.worktree.entries[&path("vendor/sub")];
    assert_eq!(sub.kind, EntryKind::Gitlink);
    assert!(matches!(&sub.content, Content::Gitlink { commit } if *commit == base));

    assert!(c
        .worktree
        .diagnostics
        .iter()
        .any(|d| d.path.starts_with("nested") && d.message.contains("Nested repository")));
}

#[test]
fn conflicted_paths_are_unavailable_in_index_but_readable_on_disk() {
    let fx = Fixture::new();
    fx.write("c.txt", "base\n");
    fx.commit_all("base");
    fx.git(&["switch", "-q", "-c", "other"]);
    fx.write("c.txt", "other\n");
    fx.commit_all("other");
    fx.git(&["switch", "-q", "main"]);
    fx.write("c.txt", "main\n");
    fx.commit_all("main");
    assert!(!fx.try_git(&["merge", "other"]), "merge must conflict");

    let c = capture_all(&fx);
    assert!(matches!(
        c.index.entries[&path("c.txt")].content,
        Content::Unavailable {
            reason: UnavailableReason::Conflicted,
            ..
        }
    ));
    assert!(text(&c.store, &c.worktree.entries[&path("c.txt")].content).contains("<<<<<<<"));
}

#[test]
fn passive_capture_leaves_repository_state_untouched() {
    let fx = Fixture::new();
    fx.write("a.txt", "1");
    fx.commit_all("init");
    fx.write("a.txt", "2");
    fx.write("new.txt", "n");
    let git_dir = fx.root.join(".git");
    let index_before = std::fs::read(git_dir.join("index")).unwrap();
    let head_before = std::fs::read(git_dir.join("HEAD")).unwrap();
    let _ = capture_all(&fx);
    assert_eq!(std::fs::read(git_dir.join("index")).unwrap(), index_before);
    assert_eq!(std::fs::read(git_dir.join("HEAD")).unwrap(), head_before);
    assert_eq!(std::fs::read(fx.root.join("a.txt")).unwrap(), b"2");
}

#[test]
fn large_files_are_hashed_but_not_retained() {
    let fx = Fixture::new();
    fx.write("big.bin", vec![7_u8; 4096]);
    fx.commit_all("init");
    let runtime = fx.runtime();
    let limits = ReadLimits {
        max_file_bytes: 1024,
        max_hash_bytes: 1024 * 1024,
    };
    let (worktree, _) = block_on(async {
        let location = discover(&runtime, &fx.root).await.unwrap();
        capture_worktree(&runtime, &location, limits, CancellationToken::new())
            .await
            .unwrap()
    });
    let big = &worktree.entries[&path("big.bin")];
    assert!(matches!(big.content, Content::Hashed { size: 4096, .. }));
    // Identity still matches the committed blob.
    let committed = fx.rev("HEAD:big.bin");
    assert_eq!(big.content.id(), Some(&committed));
}

#[cfg(windows)]
#[test]
fn junctioned_parent_directory_is_never_read_through() {
    let fx = Fixture::new();
    fx.write("real/x.txt", "inside");
    fx.commit_all("init");
    let outside = fx.dir.path().join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(outside.join("x.txt"), "SECRET").unwrap();
    std::fs::remove_dir_all(fx.root.join("real")).unwrap();
    let status = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(fx.root.join("real"))
        .arg(&outside)
        .output()
        .unwrap();
    assert!(status.status.success());

    let c = capture_all(&fx);
    let entry = &c.worktree.entries[&path("real/x.txt")];
    assert!(matches!(
        entry.content,
        Content::Unavailable {
            reason: UnavailableReason::NotARegularFile,
            ..
        }
    ));
}

#[cfg(unix)]
#[test]
fn symlinked_parent_directory_is_never_read_through() {
    let fx = Fixture::new();
    fx.write("real/x.txt", "inside");
    fx.commit_all("init");
    let outside = fx.dir.path().join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(outside.join("x.txt"), "SECRET").unwrap();
    std::fs::remove_dir_all(fx.root.join("real")).unwrap();
    std::os::unix::fs::symlink(&outside, fx.root.join("real")).unwrap();

    let c = capture_all(&fx);
    let entry = &c.worktree.entries[&path("real/x.txt")];
    assert!(matches!(
        entry.content,
        Content::Unavailable {
            reason: UnavailableReason::NotARegularFile,
            ..
        }
    ));
}

#[test]
fn unborn_repository_has_index_and_working_tree() {
    let fx = Fixture::new();
    fx.write("staged.txt", "s");
    fx.git(&["add", "staged.txt"]);
    fx.write("loose.txt", "l");
    let runtime = fx.runtime();
    let (worktree, listing) = block_on(async {
        let location = discover(&runtime, &fx.root).await.unwrap();
        capture_worktree(
            &runtime,
            &location,
            ReadLimits::default(),
            CancellationToken::new(),
        )
        .await
        .unwrap()
    });
    let index = index_snapshot(&listing);
    assert_eq!(index.entries.len(), 1);
    assert_eq!(worktree.entries.len(), 2);
}
