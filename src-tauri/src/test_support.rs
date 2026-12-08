//! Helpers for tests that need real Git repositories.
//!
//! Fixtures are created in temporary directories with Git configuration fully
//! isolated from the developer's machine (no global or system config, fixed
//! identity and dates). Fixture setup runs Git directly; the code under test
//! must use [`crate::git::GitRuntime`].

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

use crate::git::executable::locate_git;
use crate::git::{GitRuntime, ObjectId};

/// A temporary repository for tests. The directory is deleted on drop.
pub struct Fixture {
    pub dir: tempfile::TempDir,
    pub root: PathBuf,
    global_config: PathBuf,
    clock: std::cell::Cell<i64>,
}

impl Fixture {
    /// Creates an empty repository with `main` as its initial branch.
    pub fn new() -> Self {
        Self::with_init_args(&[])
    }

    pub fn with_init_args(extra: &[&str]) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root =
            crate::repository::normalize_verbatim(dir.path().canonicalize().unwrap()).join("repo");
        std::fs::create_dir_all(&root).unwrap();
        let global_config = dir.path().join("gitconfig");
        std::fs::write(&global_config, "").unwrap();
        let fixture = Self {
            dir,
            root,
            global_config,
            clock: std::cell::Cell::new(1_700_000_000),
        };
        let mut args = vec!["init", "-q", "-b", "main"];
        args.extend_from_slice(extra);
        args.push(".");
        fixture.git(&args);
        fixture
    }

    /// Runs Git in the fixture with isolated configuration; panics on failure.
    pub fn git(&self, args: &[&str]) -> String {
        self.git_in(&self.root, args)
    }

    pub fn git_in(&self, cwd: &Path, args: &[&str]) -> String {
        let output = self.git_output(cwd, args);
        assert!(
            output.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).trim().to_owned()
    }

    /// Runs Git and returns whether it succeeded, for commands expected to fail.
    pub fn try_git(&self, args: &[&str]) -> bool {
        self.git_output(&self.root, args).status.success()
    }

    fn git_output(&self, cwd: &Path, args: &[&str]) -> std::process::Output {
        let time = self.clock.get();
        self.clock.set(time + 60);
        let date = format!("{time} +0000");
        let mut command = Command::new(git_path());
        // Start from a clean environment so nothing from the developer's
        // shell (GIT_DIR, GIT_CONFIG_PARAMETERS, ...) influences fixtures.
        command.env_clear();
        for key in ["PATH", "SYSTEMROOT", "TEMP", "TMP", "HOME", "USERPROFILE"] {
            if let Some(value) = std::env::var_os(key) {
                command.env(key, value);
            }
        }
        command
            .args(args)
            .current_dir(cwd)
            .env("GIT_CONFIG_GLOBAL", &self.global_config)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_AUTHOR_NAME", "Test Author")
            .env("GIT_AUTHOR_EMAIL", "author@example.invalid")
            .env("GIT_COMMITTER_NAME", "Test Committer")
            .env("GIT_COMMITTER_EMAIL", "committer@example.invalid")
            .env("GIT_AUTHOR_DATE", &date)
            .env("GIT_COMMITTER_DATE", &date)
            .env("GIT_TERMINAL_PROMPT", "0")
            .output()
            .expect("git runs")
    }

    /// Writes a file (creating parent directories) relative to the root.
    pub fn write(&self, path: &str, contents: impl AsRef<[u8]>) {
        let full = self.root.join(path);
        std::fs::create_dir_all(full.parent().unwrap()).unwrap();
        std::fs::write(full, contents).unwrap();
    }

    pub fn remove(&self, path: &str) {
        std::fs::remove_file(self.root.join(path)).unwrap();
    }

    /// Stages everything and commits; returns the new commit ID.
    pub fn commit_all(&self, message: &str) -> ObjectId {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-q", "--allow-empty", "-m", message]);
        self.head()
    }

    pub fn head(&self) -> ObjectId {
        ObjectId::parse(&self.git(&["rev-parse", "HEAD"])).unwrap()
    }

    pub fn rev(&self, spec: &str) -> ObjectId {
        ObjectId::parse(&self.git(&["rev-parse", spec])).unwrap()
    }

    /// A Git runtime for code under test, isolated from machine-wide Git
    /// configuration like the fixture itself.
    pub fn runtime(&self) -> Arc<GitRuntime> {
        let hooks = self.dir.path().join("empty-hooks");
        std::fs::create_dir_all(&hooks).unwrap();
        Arc::new(GitRuntime::new(git_path(), hooks, true).with_isolated_config(&self.global_config))
    }
}

fn git_path() -> PathBuf {
    locate_git(None).expect("Git must be installed to run repository tests")
}

/// Runs an async test body on one runtime shared by all tests, like the
/// application's single long-lived runtime. (Child-process pipes are bound to
/// the runtime that created them; on Unix they stop working once it is dropped.)
pub fn block_on<F: std::future::Future>(future: F) -> F::Output {
    static RUNTIME: std::sync::OnceLock<tokio::runtime::Runtime> = std::sync::OnceLock::new();
    RUNTIME
        .get_or_init(|| {
            tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
                .unwrap()
        })
        .block_on(future)
}
