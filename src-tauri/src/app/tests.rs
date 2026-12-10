//! Session-level tests for A/B comparison semantics on real repositories.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use super::dto::ComparisonDto;
use super::session::RepoSession;
use crate::comparison::architecture::{ChangeStatus, SymbolMatchStrategy};
use crate::comparison::diagram::Perspective;
use crate::comparison::files::FileStatus;
use crate::error::ErrorCode;
use crate::repository::discover;
use crate::revisions::{Endpoint, Selection};
use crate::test_support::{block_on, Fixture};
use tokio_util::sync::CancellationToken;

fn branch(name: &str) -> Endpoint {
    Endpoint::LocalBranch {
        ref_name: format!("refs/heads/{name}"),
    }
}

fn open(fx: &Fixture) -> std::sync::Arc<RepoSession> {
    let runtime = fx.runtime();
    block_on(async {
        let location = discover(&runtime, &fx.root).await.unwrap();
        RepoSession::open(runtime, location).await.unwrap()
    })
}

fn compare(session: &RepoSession, a: Endpoint, b: Endpoint) -> ComparisonDto {
    block_on(async {
        session.set_selection(Selection { a, b }).await.unwrap();
        ComparisonDto::new(&session.compare_selection().await.unwrap())
    })
}

/// main: base + main.txt; feature: base + feature.txt (diverged).
fn diverged() -> Fixture {
    let fx = Fixture::new();
    fx.write("shared.txt", "base\n");
    fx.commit_all("base");
    fx.git(&["switch", "-q", "-c", "feature"]);
    fx.write("feature.txt", "feature\n");
    fx.write("shared.txt", "base\nfeature line\n");
    fx.commit_all("feature");
    fx.git(&["switch", "-q", "main"]);
    fx.write("main.txt", "main\n");
    fx.commit_all("main");
    fx
}

#[test]
fn divergent_branches_compare_exact_endpoints_without_merge_base() {
    let fx = diverged();
    let session = open(&fx);
    let result = compare(&session, branch("main"), branch("feature"));
    let status = |name: &str| {
        result
            .files
            .iter()
            .find(|f| f.new.as_ref().or(f.old.as_ref()).unwrap().path == name)
            .map(|f| f.status)
    };
    // Exact A → B: main.txt exists only in A, feature.txt only in B.
    assert_eq!(status("main.txt"), Some(FileStatus::Deleted));
    assert_eq!(status("feature.txt"), Some(FileStatus::Added));
    assert_eq!(status("shared.txt"), Some(FileStatus::Modified));
    let shared = result
        .files
        .iter()
        .find(|f| f.new.as_ref().is_some_and(|n| n.path == "shared.txt"))
        .unwrap();
    assert_eq!(shared.counts.unwrap().added, 1);
    assert_eq!(shared.counts.unwrap().removed, 0);
    assert!(result.complete);
    // Reading never checks anything out.
    assert_eq!(fx.git(&["rev-parse", "--abbrev-ref", "HEAD"]), "main");
}

#[test]
fn same_point_compares_against_working_tree() {
    let fx = diverged();
    fx.write("main.txt", "edited on disk\n");
    let session = open(&fx);
    let result = compare(&session, branch("main"), branch("main"));
    assert!(result.effective.same_point);
    assert_eq!(result.effective.target, Endpoint::WorkingTree);
    assert_eq!(result.files.len(), 1);
    assert_eq!(result.files[0].status, FileStatus::Modified);
}

#[test]
fn different_refs_at_same_commit_show_no_differences() {
    let fx = diverged();
    fx.git(&["branch", "twin", "main"]);
    fx.write("main.txt", "dirty working tree must not matter\n");
    let session = open(&fx);
    let result = compare(&session, branch("main"), branch("twin"));
    assert!(!result.effective.same_point);
    assert!(result.files.is_empty());

    let tip = fx.rev("main");
    let result = compare(&session, branch("main"), Endpoint::Commit { id: tip });
    assert!(result.files.is_empty());
}

#[test]
fn deleted_ref_is_unavailable_not_substituted() {
    let fx = diverged();
    let session = open(&fx);
    compare(&session, branch("main"), branch("feature"));
    fx.git(&["branch", "-D", "feature"]);
    let error = block_on(async {
        session
            .set_selection(Selection {
                a: branch("main"),
                b: branch("feature"),
            })
            .await
            .unwrap();
        session.compare_selection().await.unwrap_err()
    });
    assert_eq!(error.code, ErrorCode::EndpointUnavailable);
    assert!(error.message.contains("target (B)"));
}

#[test]
fn unborn_head_compares_empty_tree_to_working_tree() {
    let fx = Fixture::new();
    fx.write("new.rs", "fn main() {}\n");
    let session = open(&fx);
    let result = compare(&session, Endpoint::Head, Endpoint::WorkingTree);
    assert!(result.base.unborn);
    assert_eq!(result.files.len(), 1);
    assert_eq!(result.files[0].status, FileStatus::Added);
}

#[test]
fn renamed_file_is_detected_as_moved() {
    let fx = Fixture::new();
    let body: String = (0..40).map(|i| format!("line number {i}\n")).collect();
    fx.write("old/name.txt", &body);
    fx.commit_all("init");
    fx.remove("old/name.txt");
    fx.write("new/renamed.txt", format!("{body}one more line\n"));
    let session = open(&fx);
    let result = compare(&session, Endpoint::Head, Endpoint::WorkingTree);
    assert_eq!(result.files.len(), 1);
    let moved = &result.files[0];
    assert_eq!(moved.status, FileStatus::Moved);
    assert!(moved.modified);
    assert_eq!(moved.old.as_ref().unwrap().path, "old/name.txt");
    assert_eq!(moved.new.as_ref().unwrap().path, "new/renamed.txt");
    assert_eq!(moved.counts.unwrap().added, 1);
}

#[test]
fn superseded_generation_is_rejected() {
    let fx = diverged();
    let session = open(&fx);
    let (first, second) = block_on(async {
        let a = session.compare_selection();
        let b = session.compare_selection();
        tokio::join!(a, b)
    });
    // Exactly the newest generation is published.
    assert!(second.is_ok());
    if let Err(error) = first {
        assert!(matches!(
            error.code,
            ErrorCode::StaleGeneration | ErrorCode::Cancelled
        ));
    }
}

/// Every file under `.git` with its exact bytes, to prove nothing was written.
fn git_dir_state(fx: &Fixture) -> std::collections::BTreeMap<String, Vec<u8>> {
    fn walk(
        dir: &std::path::Path,
        base: &std::path::Path,
        out: &mut std::collections::BTreeMap<String, Vec<u8>>,
    ) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(&path, base, out);
            } else {
                let key = path
                    .strip_prefix(base)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                out.insert(key, std::fs::read(&path).unwrap());
            }
        }
    }
    let mut out = std::collections::BTreeMap::new();
    let git_dir = fx.root.join(".git");
    walk(&git_dir, &git_dir, &mut out);
    out
}

/// Canary scripts must be executable: Git on Unix skips scripts that are not,
/// and the test would then prove nothing.
fn make_executable(path: &std::path::Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    #[cfg(not(unix))]
    let _ = path;
}

/// Passive analysis must never run repository-controlled programs (hooks,
/// filters, textconv, fsmonitor, external diff, pager, signature tools) and
/// must never write to the repository.
#[test]
fn passive_analysis_runs_no_repository_programs_and_writes_nothing() {
    let fx = Fixture::new();
    fx.write("tracked.txt", "one\ntwo\n");
    fx.write("other.rs", "fn main() {}\n");
    fx.commit_all("base");
    fx.write("tracked.txt", "one\nthree\n");
    fx.git(&["add", "tracked.txt"]);
    fx.write("tracked.txt", "one\nthree\nfour\n");
    fx.write("untracked.txt", "new\n");

    // Canaries: each would create a marker file if Git ever executed it.
    let markers = tempfile::tempdir().unwrap();
    let marker_dir = markers.path().to_string_lossy().replace('\\', "/");
    let canary = |name: &str| format!("sh -c 'touch \"{marker_dir}/{name}\"; cat'");
    let script = |name: &str| {
        let path = markers.path().join(format!("{name}.sh"));
        std::fs::write(&path, format!("#!/bin/sh\ntouch \"{marker_dir}/{name}\"\n")).unwrap();
        make_executable(&path);
        path.to_string_lossy().replace('\\', "/")
    };
    fx.write(
        ".gitattributes",
        "* filter=canary diff=canary merge=canary\n",
    );
    fx.git(&["config", "filter.canary.clean", &canary("clean")]);
    fx.git(&["config", "filter.canary.smudge", &canary("smudge")]);
    fx.git(&["config", "filter.canary.process", &canary("process")]);
    fx.git(&["config", "diff.canary.textconv", &canary("textconv")]);
    fx.git(&["config", "diff.canary.command", &canary("diffcommand")]);
    fx.git(&["config", "diff.external", &script("external")]);
    fx.git(&["config", "core.fsmonitor", &script("fsmonitor")]);
    fx.git(&["config", "core.pager", &canary("pager")]);
    fx.git(&["config", "gpg.program", &script("gpg")]);
    fx.git(&["config", "log.showSignature", "true"]);
    let hooks = fx.dir.path().join("hooks");
    std::fs::create_dir_all(&hooks).unwrap();
    for hook in [
        "post-checkout",
        "post-index-change",
        "reference-transaction",
        "pre-auto-gc",
        "post-commit",
    ] {
        let path = hooks.join(hook);
        std::fs::write(
            &path,
            format!("#!/bin/sh\ntouch \"{marker_dir}/hook-{hook}\"\n"),
        )
        .unwrap();
        make_executable(&path);
    }
    fx.git(&[
        "config",
        "core.hooksPath",
        &hooks.to_string_lossy().replace('\\', "/"),
    ]);
    let before = git_dir_state(&fx);

    let session = open(&fx);
    let head = fx.head();
    for (a, b) in [
        (Endpoint::Head, Endpoint::WorkingTree),
        (Endpoint::Index, Endpoint::WorkingTree),
        (Endpoint::Head, Endpoint::Index),
        (Endpoint::Commit { id: head }, Endpoint::WorkingTree),
    ] {
        let result = compare(&session, a, b);
        assert!(!result.files.is_empty());
        block_on(async {
            let comparison = session.comparison(result.comparison_id).await.unwrap();
            for file in &result.files {
                super::file_diff::file_diff(&session, &comparison, file.id as usize)
                    .await
                    .unwrap();
            }
            session
                .architecture(&comparison, Perspective::Combined, None)
                .await
                .unwrap();
        });
    }
    block_on(async {
        session.history().await.unwrap();
        session.refresh_refs().await.unwrap();
    });

    let fired: Vec<_> = std::fs::read_dir(markers.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| !name.ends_with(".sh"))
        .collect();
    assert!(
        fired.is_empty(),
        "repository-controlled programs ran: {fired:?}"
    );
    assert!(
        before == git_dir_state(&fx),
        "the .git directory was modified"
    );

    // Control: ordinary Git in the same repository does run the canaries, so
    // the absence of markers above is meaningful.
    fx.try_git(&["status"]);
    let control = std::fs::read_dir(markers.path())
        .unwrap()
        .filter(|e| {
            !e.as_ref()
                .unwrap()
                .file_name()
                .to_string_lossy()
                .ends_with(".sh")
        })
        .count();
    assert!(control > 0, "the canaries did not fire under plain Git");
}

#[test]
fn symbols_follow_renamed_files_and_working_tree_edits() {
    let fx = Fixture::new();
    let store = "class Store:\n    def __init__(self):\n        self.items = []\n\n    \
                 def add(self, item):\n        self.items.append(item)\n";
    let main = "from .store import Store\n\n\ndef run():\n    return Store()\n";
    fx.write("app/store.py", store);
    fx.write("app/main.py", main);
    fx.commit_all("base");
    fx.remove("app/store.py");
    fx.write(
        "app/storage.py",
        store.replace("self.items.append(item)", "self.items.insert(0, item)"),
    );
    fx.write("app/main.py", main.replace(".store", ".storage"));
    let session = open(&fx);
    let result = compare(&session, Endpoint::Head, Endpoint::WorkingTree);
    let architecture = block_on(async {
        let comparison = session.comparison(result.comparison_id).await.unwrap();
        session
            .compare_architecture(&comparison, CancellationToken::new(), None)
            .await
            .unwrap()
    });
    let store = architecture
        .symbols
        .iter()
        .find(|c| c.target.as_deref() == Some("app/storage.py#class:Store"))
        .expect("Store is in B");
    assert_eq!(store.base.as_deref(), Some("app/store.py#class:Store"));
    assert_eq!(store.strategy, Some(SymbolMatchStrategy::Relocation));
    assert_eq!(store.status, ChangeStatus::Modified);
    assert!(store.moved && !store.renamed);
    assert_eq!(store.members.len(), 1, "{:?}", store.members);
    assert_eq!(store.members[0].target.as_deref(), Some("fn:add"));
    let run = architecture
        .symbols
        .iter()
        .find(|c| c.target.as_deref() == Some("app/main.py#fn:run"))
        .unwrap();
    assert_eq!(run.status, ChangeStatus::Unchanged);
    assert_eq!(architecture.totals.edges_added, 0);
    assert_eq!(architecture.totals.edges_removed, 0);
    assert!(!architecture.limited);
}

#[test]
fn architecture_is_built_once_per_generation_and_stops_when_superseded() {
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::Arc;

    let fx = Fixture::new();
    fx.write("app/models.py", "class User:\n    pass\n");
    fx.commit_all("base");
    fx.write("app/models.py", "class User:\n    name = 1\n");
    let session = open(&fx);
    let first = compare(&session, Endpoint::Head, Endpoint::WorkingTree);
    block_on(async {
        let comparison = session.comparison(first.comparison_id).await.unwrap();
        let reports = Arc::new(AtomicU32::new(0));
        let counter = reports.clone();
        let progress: super::session::ArchitectureProgress = Arc::new(move |_, _| {
            counter.fetch_add(1, Ordering::Relaxed);
        });
        let one = session
            .architecture(&comparison, Perspective::Combined, Some(progress))
            .await
            .unwrap();
        let two = session
            .architecture(&comparison, Perspective::Combined, None)
            .await
            .unwrap();
        assert!(Arc::ptr_eq(&one, &two), "computed once");
        assert!(reports.load(Ordering::Relaxed) > 0, "progress was reported");
        let user = one
            .nodes
            .iter()
            .find(|n| n.id == "app/models.py#class:User")
            .unwrap();
        assert_eq!(user.status, ChangeStatus::Modified);
    });

    // A newer generation stops the previous one's pending work.
    let older = compare(&session, Endpoint::Head, Endpoint::WorkingTree);
    let _newer = compare(&session, Endpoint::Head, Endpoint::Index);
    block_on(async {
        let comparison = session.comparison(older.comparison_id).await.unwrap();
        let error = session
            .architecture(&comparison, Perspective::Combined, None)
            .await
            .unwrap_err();
        assert_eq!(error.code, ErrorCode::Cancelled);
        assert!(comparison.architecture.get().is_none(), "nothing cached");
        assert!(comparison.diagrams.iter().all(|d| d.get().is_none()));
    });
}

#[test]
fn symbol_windows_show_paired_excerpts_with_original_lines() {
    use super::dto::FileDiffContent;
    use super::symbol_diff::{symbol_diff, MemberRef, SidePresence, SymbolSubject};

    let fx = Fixture::new();
    fx.write(
        "Cargo.toml",
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    );
    fx.write("src/lib.rs", "pub mod model;\npub mod ops;\n");
    let model = "pub struct User {\n    pub name: String,\n}\n\nimpl User {\n    \
                 pub fn new(name: String) -> Self {\n        Self { name }\n    }\n}\n";
    let ops =
        "use crate::model::User;\n\nimpl User {\n    pub fn greet(&self) -> String {\n        \
               format!(\"hi {}\", self.name)\n    }\n}\n";
    fx.write("src/model.rs", model);
    fx.write("src/ops.rs", ops);
    fx.commit_all("base");
    fx.write(
        "src/model.rs",
        model.replace(
            "    pub name: String,\n",
            "    pub name: String,\n    pub age: u8,\n",
        ),
    );
    fx.write("src/ops.rs", ops.replace("hi {}", "hello {}"));
    let session = open(&fx);
    let result = compare(&session, Endpoint::Head, Endpoint::WorkingTree);
    block_on(async {
        let comparison = session.comparison(result.comparison_id).await.unwrap();
        let compared = session
            .compared_architecture(&comparison, None)
            .await
            .unwrap();
        let user = compared
            .target
            .architecture
            .symbols
            .iter()
            .find(|s| s.symbol.name == "User")
            .expect("User is in B");
        let change = compared
            .changes
            .symbols
            .iter()
            .find(|c| c.target.as_deref() == Some(user.symbol.id.as_str()))
            .unwrap();

        // The whole declaration: its own lines first, then the impl blocks.
        let subject =
            SymbolSubject::new(&compared, change.base.clone(), change.target.clone(), None)
                .unwrap();
        let view = symbol_diff(&session, &comparison, &compared, &subject)
            .await
            .unwrap()
            .expect("User is located");
        assert_eq!(view.status, ChangeStatus::Modified);
        assert_eq!(
            (view.left, view.right),
            (SidePresence::Present, SidePresence::Present)
        );
        let first = view.excerpts[0].right.as_ref().unwrap();
        assert_eq!((first.path.as_str(), first.first_line), ("src/model.rs", 1));
        assert!(
            view.excerpts.iter().any(|e| e
                .right
                .as_ref()
                .is_some_and(|r| r.path == "src/ops.rs" && r.first_line == 3)),
            "{:?}",
            view.excerpts
        );
        let paths: Vec<_> = view
            .files
            .iter()
            .filter_map(|f| f.new_path.as_deref())
            .collect();
        assert_eq!(paths, ["src/model.rs", "src/ops.rs"]);
        let FileDiffContent::Text { right, .. } = &view.content else {
            panic!("expected text");
        };
        assert_eq!(right.lines.len(), view.right_numbers.len());
        assert_eq!(right.lines[0], "pub struct User {");
        // Lines keep their numbers in the file: `impl User` in ops.rs is line 3.
        let at = right
            .lines
            .iter()
            .rposition(|l| l == "impl User {")
            .unwrap();
        assert_eq!(view.right_numbers[at], 3);

        // A member window shows only that member's lines.
        let greet = user
            .symbol
            .members
            .iter()
            .find(|m| m.name == "greet")
            .unwrap();
        let member = SymbolSubject::new(
            &compared,
            change.base.clone(),
            change.target.clone(),
            Some(MemberRef {
                id: greet.id.clone(),
                in_target: true,
            }),
        )
        .unwrap();
        assert!(member.title.ends_with("User::greet"), "{}", member.title);
        let view = symbol_diff(&session, &comparison, &compared, &member)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(view.status, ChangeStatus::Modified);
        assert!(view
            .excerpts
            .iter()
            .all(|e| e.right.as_ref().is_some_and(|r| r.path == "src/ops.rs")));
        let FileDiffContent::Text {
            left,
            added,
            removed,
            ..
        } = &view.content
        else {
            panic!("expected text");
        };
        assert_eq!((*added, *removed), (1, 1));
        assert_eq!(left.lines[0], "    pub fn greet(&self) -> String {");
        assert_eq!(view.left_numbers[0], 4);

        // A new field: present in B only, all added.
        let age = user
            .symbol
            .members
            .iter()
            .find(|m| m.name == "age")
            .unwrap();
        let added_member = SymbolSubject::new(
            &compared,
            change.base.clone(),
            change.target.clone(),
            Some(MemberRef {
                id: age.id.clone(),
                in_target: true,
            }),
        )
        .unwrap();
        let view = symbol_diff(&session, &comparison, &compared, &added_member)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(view.status, ChangeStatus::Added);
        assert_eq!(
            (view.left, view.right),
            (SidePresence::Absent, SidePresence::Present)
        );
        assert_eq!(view.right_numbers, [3]);

        // Unknown identifiers are rejected rather than substituted.
        assert!(SymbolSubject::new(&compared, None, Some("nothing".into()), None).is_err());
    });
}

#[test]
fn disk_cache_follows_the_settings_and_is_shared_while_unchanged() {
    let dir = tempfile::tempdir().unwrap();
    let state = super::AppState::new(super::AppPaths {
        config_dir: dir.path().join("config"),
        data_dir: dir.path().join("data"),
    });
    let mut settings = crate::settings::Settings::default();
    let first = state.disk_cache(&settings).unwrap();
    assert_eq!(first.limit(), 512 << 20);
    assert!(std::sync::Arc::ptr_eq(
        &first,
        &state.disk_cache(&settings).unwrap()
    ));

    settings.disk_cache_mib = 64;
    let smaller = state.disk_cache(&settings).unwrap();
    assert_eq!(smaller.limit(), 64 << 20);
    assert!(!std::sync::Arc::ptr_eq(&first, &smaller));

    settings.disk_cache_enabled = false;
    assert!(state.disk_cache(&settings).is_none());
}

#[test]
fn quitting_asks_the_interface_once_and_never_after_it_confirms() {
    let asked = super::Quitting::default();
    assert!(asked.hold());
    // A second request goes through, so a stuck interface cannot block quitting.
    assert!(!asked.hold());

    let confirmed = super::Quitting::default();
    confirmed.confirm();
    assert!(!confirmed.hold());
}

#[test]
fn concurrent_comparisons_of_the_same_commits_share_their_snapshots_and_files() {
    let fx = diverged();
    let session = open(&fx);
    let selection = Selection {
        a: branch("feature"),
        b: branch("main"),
    };
    let comparisons = block_on(async {
        let mut tasks = tokio::task::JoinSet::new();
        for _ in 0..5 {
            let session = session.clone();
            let selection = selection.clone();
            tasks.spawn(async move {
                session
                    .compare_detached(selection, CancellationToken::new())
                    .await
                    .unwrap()
            });
        }
        let mut done = Vec::new();
        while let Some(comparison) = tasks.join_next().await {
            done.push(comparison.unwrap());
        }
        done
    });
    let first = &comparisons[0];
    for other in &comparisons[1..] {
        // One capture of each tree, not one per window.
        assert!(std::sync::Arc::ptr_eq(&first.base, &other.base));
        assert!(std::sync::Arc::ptr_eq(&first.target, &other.target));
        assert_eq!(first.files.len(), other.files.len());
        assert_ne!(first.id, other.id);
    }
    assert!(first.files.iter().any(|f| f.status == FileStatus::Added));
}

/// Every command checks which window called it, so a comparison window cannot
/// reach the main window's actions and the main window cannot read a
/// comparison window's data. Only these read-only commands serve both.
#[test]
fn every_command_checks_the_window_that_called_it() {
    const SHARED: &[&str] = &["get_environment", "get_live_state"];
    const CHECKS: &[&str] = &[
        "require_main(&window)",
        "compare_label(&window)",
        "editable(&state, &window",
    ];
    let sources = [
        include_str!("about.rs"),
        include_str!("accounts.rs"),
        include_str!("commands.rs"),
        include_str!("diagnostics.rs"),
        include_str!("editor.rs"),
        include_str!("export.rs"),
        include_str!("live.rs"),
        include_str!("windows.rs"),
    ];
    let mut commands = 0;
    let mut unchecked = Vec::new();
    for source in sources {
        for chunk in source.split("#[tauri::command]").skip(1) {
            let body = chunk.split("\n}\n").next().unwrap();
            let name = body
                .split("fn ")
                .nth(1)
                .and_then(|rest| rest.split(['(', '<']).next())
                .unwrap()
                .trim();
            commands += 1;
            let checked = CHECKS.iter().any(|check| body.contains(check));
            if checked == SHARED.contains(&name) {
                unchecked.push(name.to_owned());
            }
        }
    }
    assert!(commands > 50, "found only {commands} commands");
    assert!(
        unchecked.is_empty(),
        "commands without a window check, or shared commands that gained one: {unchecked:?}"
    );
}

/// A commit's change for the history: root against the empty tree, a commit
/// against its parent, a merge against its first parent only, and a commit
/// at the edge of a shallow clone as unavailable rather than empty.
#[test]
fn commit_changes_compare_with_the_first_parent_only() {
    let fx = Fixture::new();
    fx.write("app/store.py", "class Store:\n    pass\n");
    let root = fx.commit_all("root");
    fx.write(
        "app/store.py",
        "class Store:\n    def add(self, item):\n        return item\n",
    );
    fx.write("app/cache.py", "class Cache:\n    pass\n");
    let second = fx.commit_all("second");
    fx.git(&["checkout", "-q", "-b", "side"]);
    fx.write("app/side.py", "class Side:\n    pass\n");
    fx.commit_all("side");
    fx.git(&["checkout", "-q", "-"]);
    fx.write("app/main.py", "def run():\n    return 1\n");
    fx.commit_all("main");
    fx.git(&["merge", "-q", "--no-ff", "-m", "merge", "side"]);
    let merge = fx.head();

    let session = open(&fx);
    let changes = |id: &crate::git::ObjectId| {
        block_on(session.commit_changes(id, &CancellationToken::new())).unwrap()
    };
    let status = |c: &super::commit_changes::CommitChangesDto, name: &str| {
        c.components
            .iter()
            .find(|x| x.name == name)
            .map(|x| x.status)
    };

    let first = changes(&root);
    assert_eq!(first.parent, None);
    assert_eq!(status(&first, "Store"), Some(ChangeStatus::Added));
    assert_eq!(
        status(&first, "store"),
        Some(ChangeStatus::Added),
        "the module"
    );
    assert_eq!(first.total, first.added);
    assert_eq!(first.total as usize, first.components.len());

    let next = changes(&second);
    assert_eq!(next.parent.as_ref(), Some(&root));
    assert_eq!(status(&next, "Cache"), Some(ChangeStatus::Added));
    assert_eq!(status(&next, "Store"), Some(ChangeStatus::Modified));
    let store = next.components.iter().find(|x| x.name == "Store").unwrap();
    assert_eq!(store.path, "app/store.py");
    assert!(store.lines.is_some());
    // Added declarations are listed first.
    assert_eq!(next.components[0].status, ChangeStatus::Added);

    // The merge brings Side into main's line; main.py came before it.
    let merged = changes(&merge);
    assert!(merged.unavailable.is_none());
    assert_eq!(status(&merged, "Side"), Some(ChangeStatus::Added));
    assert_eq!(status(&merged, "run"), None);
    assert_eq!(status(&merged, "main"), None);
    // Computed once and shared.
    assert!(std::sync::Arc::ptr_eq(
        &block_on(session.commit_changes(&merge, &CancellationToken::new())).unwrap(),
        &block_on(session.commit_changes(&merge, &CancellationToken::new())).unwrap()
    ));

    let shallow = fx.dir.path().join("shallow");
    let source = format!(
        "file://{}",
        fx.root.display().to_string().replace('\\', "/")
    );
    fx.git(&[
        "clone",
        "-q",
        "--depth",
        "1",
        &source,
        shallow.to_str().unwrap(),
    ]);
    let runtime = fx.runtime();
    let clone = block_on(async {
        let location = discover(&runtime, &shallow).await.unwrap();
        RepoSession::open(runtime, location).await.unwrap()
    });
    let edge = block_on(clone.commit_changes(&merge, &CancellationToken::new())).unwrap();
    assert!(edge.unavailable.is_some());
    assert_eq!(edge.total, 0);
    assert!(edge.components.is_empty());
}
