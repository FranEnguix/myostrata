//! Managed worktrees against real repositories.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use super::*;
use crate::repository::discover;
use crate::test_support::{block_on, Fixture};

struct Setup {
    fx: Fixture,
    worktrees: Worktrees,
    location: RepositoryLocation,
}

fn setup() -> Setup {
    let fx = Fixture::new();
    fx.write(".gitignore", "*.log\n");
    fx.write("src/lib.rs", "pub fn one() {}\n");
    fx.commit_all("first");
    let location = block_on(discover(&fx.runtime(), &fx.root)).unwrap();
    let worktrees = Worktrees::new(&fx.dir.path().join("data"));
    Setup {
        fx,
        worktrees,
        location,
    }
}

impl Setup {
    fn open(&self, commit: &ObjectId) -> AppResult<OpenedWorktree> {
        block_on(self.worktrees.open(
            &self.fx.runtime(),
            &self.location,
            commit,
            "main",
            &CancellationToken::new(),
        ))
    }

    fn remove(&self, id: &str) -> AppResult<ManagedWorktree> {
        block_on(self.worktrees.remove(&self.fx.runtime(), id))
    }

    fn list(&self) -> Vec<ManagedWorktree> {
        block_on(self.worktrees.list(&self.fx.runtime())).unwrap()
    }

    fn git_in(&self, worktree: &ManagedWorktree, args: &[&str]) -> String {
        self.fx.git_in(Path::new(&worktree.path), args)
    }

    fn registered(&self, worktree: &ManagedWorktree) -> bool {
        block_on(registered(
            &self.fx.runtime(),
            &self.location.common_dir,
            Path::new(&worktree.path),
        ))
        .unwrap()
    }
}

#[test]
fn creates_reuses_and_removes_a_clean_worktree() {
    let s = setup();
    // The original worktree is dirty; it must stay exactly as it is.
    s.fx.write("src/lib.rs", "pub fn edited() {}\n");
    let head = s.fx.head();
    let opened = s.open(&head).unwrap();
    assert!(!opened.reused);
    assert_eq!(opened.unconverted, None);
    let worktree = opened.worktree;
    assert_eq!(worktree.state, WorktreeState::Clean);
    assert!(worktree.this_session);
    let path = PathBuf::from(&worktree.path);
    assert_eq!(
        std::fs::read_to_string(path.join("src/lib.rs")).unwrap(),
        "pub fn one() {}\n"
    );
    assert!(path.starts_with(canonical(&s.fx.dir.path().join("data/worktrees")).unwrap()));
    assert!(s.registered(&worktree));
    assert_eq!(s.git_in(&worktree, &["rev-parse", "HEAD"]), head.as_str());
    assert!(!s
        .fx
        .try_git(&["-C", &worktree.path, "symbolic-ref", "-q", "HEAD"]));

    let again = s.open(&head).unwrap();
    assert!(again.reused);
    assert_eq!(again.worktree.id, worktree.id);

    let removed = s.remove(&worktree.id).unwrap();
    assert_eq!(removed.id, worktree.id);
    assert!(!path.exists());
    assert!(!path.parent().unwrap().exists());
    assert!(!s.registered(&worktree));
    assert_eq!(s.list(), []);
    assert_eq!(
        std::fs::read_to_string(s.fx.root.join("src/lib.rs")).unwrap(),
        "pub fn edited() {}\n"
    );
}

#[test]
fn stays_at_its_commit_when_the_branch_advances() {
    let s = setup();
    let first = s.fx.head();
    let worktree = s.open(&first).unwrap().worktree;
    s.fx.write("src/lib.rs", "pub fn two() {}\n");
    let second = s.fx.commit_all("second");
    assert_eq!(s.git_in(&worktree, &["rev-parse", "HEAD"]), first.as_str());
    assert!(s.open(&first).unwrap().reused);
    let newer = s.open(&second).unwrap();
    assert!(!newer.reused);
    assert_ne!(newer.worktree.id, worktree.id);
    assert_eq!(s.list().len(), 2);
}

#[test]
fn keeps_every_kind_of_change_and_never_reuses_a_changed_worktree() {
    let s = setup();
    let head = s.fx.head();
    type Change = fn(&Setup, &ManagedWorktree);
    let changes: [(&str, Change); 5] = [
        ("modified", |_, w| {
            std::fs::write(Path::new(&w.path).join("src/lib.rs"), "changed\n").unwrap();
        }),
        ("ignored", |_, w| {
            std::fs::write(Path::new(&w.path).join("debug.log"), "log\n").unwrap();
        }),
        ("untracked", |_, w| {
            std::fs::write(Path::new(&w.path).join("notes.txt"), "mine\n").unwrap();
        }),
        ("staged", |s, w| {
            std::fs::write(Path::new(&w.path).join("new.rs"), "x\n").unwrap();
            s.git_in(w, &["add", "new.rs"]);
        }),
        ("moved and back", |s, w| {
            std::fs::write(Path::new(&w.path).join("src/lib.rs"), "work\n").unwrap();
            s.git_in(w, &["commit", "-q", "-am", "work in the worktree"]);
            s.git_in(w, &["checkout", "-q", "--detach", w.commit.as_str()]);
        }),
    ];
    for (name, change) in changes {
        let worktree = s.open(&head).unwrap().worktree;
        change(&s, &worktree);
        let error = s.remove(&worktree.id).unwrap_err();
        assert_eq!(error.code, ErrorCode::ActionBlocked, "{name}");
        assert!(Path::new(&worktree.path).exists(), "{name}");
        let listed = s.list().into_iter().find(|w| w.id == worktree.id).unwrap();
        assert_eq!(listed.state, WorktreeState::Protected, "{name}");
        assert!(listed.note.is_some(), "{name}");
        // Opening the commit again gives a fresh worktree.
        assert_ne!(s.open(&head).unwrap().worktree.id, worktree.id, "{name}");
        for other in s.list() {
            if other.state == WorktreeState::Clean {
                s.remove(&other.id).unwrap();
            }
        }
    }
}

#[test]
fn cleans_up_clean_worktrees_and_keeps_the_rest() {
    let s = setup();
    let first = s.fx.head();
    s.fx.write("src/lib.rs", "pub fn two() {}\n");
    let second = s.fx.commit_all("second");
    let clean = s.open(&first).unwrap().worktree;
    let changed = s.open(&second).unwrap().worktree;
    std::fs::write(Path::new(&changed.path).join("debug.log"), "keep me\n").unwrap();

    let kept = block_on(s.worktrees.clean_up(&s.fx.runtime()));
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].id, changed.id);
    assert!(!Path::new(&clean.path).exists());
    assert_eq!(
        std::fs::read_to_string(Path::new(&changed.path).join("debug.log")).unwrap(),
        "keep me\n"
    );
    assert_eq!(s.list().len(), 1);
}

#[test]
fn creates_worktrees_in_a_chosen_folder_and_keeps_managing_them() {
    let s = setup();
    let chosen = s.fx.dir.path().join("chosen");
    std::fs::create_dir(&chosen).unwrap();
    let resolved = block_on(check_folder(&s.fx.runtime(), &chosen)).unwrap();
    assert_eq!(resolved, canonical(&chosen).unwrap());
    s.worktrees.set_folder(Some(resolved.clone()));
    assert_eq!(s.worktrees.root(), resolved);

    let head = s.fx.head();
    let worktree = s.open(&head).unwrap().worktree;
    assert!(Path::new(&worktree.path).starts_with(&resolved));
    assert_eq!(worktree.root.as_deref(), Some(&*resolved.to_string_lossy()));
    // The manifest stays in the data folder.
    assert!(s
        .fx
        .dir
        .path()
        .join("data/worktrees/manifest.json")
        .exists());
    assert!(!resolved.join("manifest.json").exists());

    // Back to the default folder: the worktree stays managed where it is.
    s.worktrees.set_folder(None);
    assert!(s.worktrees.roots().contains(&resolved));
    assert_eq!(s.list()[0].state, WorktreeState::Clean);
    assert!(s.open(&head).unwrap().reused);
    s.remove(&worktree.id).unwrap();
    assert!(!Path::new(&worktree.path).exists());
    // The chosen folder itself is left in place, empty.
    assert_eq!(std::fs::read_dir(&resolved).unwrap().count(), 0);
}

#[test]
fn refuses_worktree_folders_that_are_not_plain_folders_outside_repositories() {
    let s = setup();
    let runtime = s.fx.runtime();
    let refused = |path: &Path| block_on(check_folder(&runtime, path)).unwrap_err().code;
    assert_eq!(refused(Path::new("relative")), ErrorCode::InvalidArgument);
    assert_eq!(
        refused(&s.fx.dir.path().join("missing")),
        ErrorCode::RepositoryUnavailable
    );
    let file = s.fx.dir.path().join("file.txt");
    std::fs::write(&file, "x").unwrap();
    assert_eq!(refused(&file), ErrorCode::ActionBlocked);
    let nested = s.fx.root.join("src/nested");
    std::fs::create_dir_all(&nested).unwrap();
    assert_eq!(refused(&nested), ErrorCode::ActionBlocked);
    let head = s.fx.head();
    let worktree = s.open(&head).unwrap().worktree;
    assert_eq!(
        refused(&Path::new(&worktree.path).join("src")),
        ErrorCode::ActionBlocked
    );
    #[cfg(unix)]
    {
        let target = s.fx.dir.path().join("target");
        std::fs::create_dir(&target).unwrap();
        let link = s.fx.dir.path().join("link");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        assert_eq!(refused(&link), ErrorCode::ActionBlocked);
    }

    // A folder that becomes unsafe after it was chosen is refused when used.
    s.fx.write("src/lib.rs", "pub fn two() {}\n");
    let second = s.fx.commit_all("second");
    s.worktrees.set_folder(Some(nested.clone()));
    assert_eq!(s.open(&second).unwrap_err().code, ErrorCode::ActionBlocked);
    assert_eq!(std::fs::read_dir(&nested).unwrap().count(), 0);
}

#[test]
fn measures_worktrees_without_following_links() {
    let s = setup();
    assert_eq!(s.worktrees.usage_folders(), (0, 0, Vec::new()));
    let head = s.fx.head();
    let worktree = s.open(&head).unwrap().worktree;
    let (count, kept, folders) = s.worktrees.usage_folders();
    assert_eq!((count, kept), (1, 0));
    assert_eq!(folders, [PathBuf::from(&worktree.path)]);
    let (before, partial) = disk_usage(&folders);
    assert!(!partial);
    // Checked-out files plus the `.git` file that points at the repository.
    assert!(before >= "pub fn one() {}\n".len() as u64 + "*.log\n".len() as u64);

    std::fs::write(
        Path::new(&worktree.path).join("debug.log"),
        "x".repeat(1000),
    )
    .unwrap();
    assert_eq!(disk_usage(&folders).0, before + 1000);
    #[cfg(unix)]
    {
        // A link to a large folder outside adds nothing.
        let outside = s.fx.dir.path().join("outside");
        std::fs::create_dir(&outside).unwrap();
        std::fs::write(outside.join("big"), "y".repeat(5000)).unwrap();
        std::os::unix::fs::symlink(&outside, Path::new(&worktree.path).join("link")).unwrap();
        assert_eq!(disk_usage(&folders).0, before + 1000);
    }
}

#[test]
fn reconciles_leftovers_after_a_restart() {
    let s = setup();
    let head = s.fx.head();
    let worktree = s.open(&head).unwrap().worktree;
    let path = PathBuf::from(&worktree.path);
    // Simulate a later run.
    s.worktrees.start_session();
    let listed = s.list();
    assert_eq!(listed.len(), 1);
    assert!(!listed[0].this_session);
    assert_eq!(listed[0].state, WorktreeState::Clean);

    // A worktree deleted by hand that Git still lists stays protected.
    std::fs::remove_dir_all(&path).unwrap();
    let missing = s.list();
    assert_eq!(missing[0].state, WorktreeState::Protected);
    // Once Git forgets it too, so does Myostrata.
    s.fx.git(&["worktree", "prune"]);
    assert_eq!(s.list(), []);
}

#[test]
fn never_manages_unrecorded_folders_and_sets_a_damaged_manifest_aside() {
    let s = setup();
    let head = s.fx.head();
    let worktree = s.open(&head).unwrap().worktree;
    let manifest = s.fx.dir.path().join("data/worktrees/manifest.json");
    std::fs::write(&manifest, b"{ damaged").unwrap();
    assert_eq!(s.list(), []);
    assert!(Path::new(&worktree.path).exists());
    let aside = std::fs::read_dir(s.fx.dir.path().join("data/worktrees"))
        .unwrap()
        .flatten()
        .any(|e| {
            e.file_name()
                .to_string_lossy()
                .starts_with("manifest.damaged-")
        });
    assert!(aside);
    assert_eq!(
        s.remove(&worktree.id).unwrap_err().code,
        ErrorCode::InvalidArgument
    );
    assert!(Path::new(&worktree.path).exists());
}

#[test]
fn refuses_commits_that_need_content_filters_and_runs_none() {
    let s = setup();
    s.fx.write(".gitattributes", "*.bin filter=probe\n*.big filter=lfs\n");
    s.fx.write("data.bin", "raw\n");
    s.fx.write("asset.big", "pointer\n");
    let commit = s.fx.commit_all("filtered");

    // Without a configured driver, files are checked out as stored.
    let opened = s.open(&commit).unwrap();
    let unconverted = opened.unconverted.unwrap();
    assert_eq!(unconverted.examples, ["asset.big", "data.bin"]);

    s.fx.git(&[
        "config",
        "filter.probe.smudge",
        "echo ran > ../../../smudge-ran; cat",
    ]);
    s.fx.write("data.bin", "raw 2\n");
    let filtered = s.fx.commit_all("filtered again");
    let error = s.open(&filtered).unwrap_err();
    assert_eq!(error.code, ErrorCode::UnsupportedRepository);
    assert_eq!(error.details.as_deref(), Some("data.bin"));
    assert_eq!(s.list().len(), 1);
    let data = s.fx.dir.path().join("data");
    for dir in std::iter::once(data.as_path()).chain(s.fx.dir.path().ancestors().take(3)) {
        assert!(!dir.join("smudge-ran").exists());
    }
}

#[test]
fn reports_missing_commits() {
    let s = setup();
    let missing = ObjectId::parse(&"1".repeat(40)).unwrap();
    assert_eq!(s.open(&missing).unwrap_err().code, ErrorCode::ObjectMissing);
    assert_eq!(s.list(), []);
}

#[test]
fn derives_safe_folder_names() {
    assert_eq!(folder_name("my repo (copy)"), "my-repo--copy");
    assert_eq!(folder_name("..."), "repository");
    assert_eq!(folder_name("naïve"), "na-ve");
    assert_eq!(folder_name("app.v2"), "app.v2");
}
