//! Choosing what to open and how the editor is started.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use super::*;
use crate::repository::discover;
use crate::snapshot::blob_id::blob_id;
use crate::test_support::{block_on, Fixture};

fn path(text: &str) -> RepoPath {
    RepoPath::from_git_bytes(text.as_bytes()).unwrap()
}

fn texts(args: &[OsString]) -> Vec<String> {
    args.iter()
        .map(|a| a.to_string_lossy().into_owned())
        .collect()
}

#[test]
fn fills_in_the_file_and_line() {
    let file = std::env::temp_dir().join("src").join("main.rs");
    let shown = file.to_str().unwrap();
    let template = |args: &[&str]| args.iter().map(|a| (*a).to_owned()).collect::<Vec<_>>();

    let args = arguments(&template(&["--goto", "{file}:{line}"]), &file, Some(42)).unwrap();
    assert_eq!(texts(&args), ["--goto".to_owned(), format!("{shown}:42")]);

    let args = arguments(&template(&["-n{line}", "{file}"]), &file, None).unwrap();
    assert_eq!(texts(&args), ["-n1".to_owned(), shown.to_owned()]);

    // No argument names the file: it comes last.
    let args = arguments(&template(&["--new-window"]), &file, Some(3)).unwrap();
    assert_eq!(texts(&args), ["--new-window".to_owned(), shown.to_owned()]);

    let args = arguments(&[], &file, None).unwrap();
    assert_eq!(texts(&args), [shown.to_owned()]);
}

/// A harmless program that ignores its arguments.
fn harmless_program() -> PathBuf {
    if cfg!(windows) {
        let windows = std::env::var_os("SystemRoot")
            .map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from);
        windows.join("System32").join("where.exe")
    } else {
        ["/usr/bin/true", "/bin/true"]
            .into_iter()
            .map(PathBuf::from)
            .find(|p| p.is_file())
            .unwrap()
    }
}

fn custom(executable: &Path, arguments: &[&str]) -> EditorSettings {
    EditorSettings {
        kind: EditorKind::Custom,
        executable: executable.to_string_lossy().into_owned(),
        arguments: arguments.iter().map(|a| (*a).to_owned()).collect(),
    }
}

#[test]
fn starts_only_a_program_given_by_its_full_path_outside_the_repository() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("notes.txt");
    let code = |result: AppResult<Invocation>| result.unwrap_err().code;

    let empty = EditorSettings {
        kind: EditorKind::Custom,
        ..EditorSettings::default()
    };
    assert_eq!(
        code(custom_editor(&empty, &file, None, &[])),
        ErrorCode::EditorUnavailable
    );
    assert_eq!(
        code(custom_editor(
            &custom(Path::new("editor"), &[]),
            &file,
            None,
            &[]
        )),
        ErrorCode::EditorUnavailable
    );
    assert_eq!(
        code(custom_editor(
            &custom(&dir.path().join("missing"), &[]),
            &file,
            None,
            &[]
        )),
        ErrorCode::EditorUnavailable
    );

    // A program inside a forbidden folder (the repository) is never run.
    let repository = dir.path().join("repo");
    std::fs::create_dir_all(repository.join("tools")).unwrap();
    let planted = repository
        .join("tools")
        .join(if cfg!(windows) { "edit.exe" } else { "edit" });
    std::fs::write(&planted, b"").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&planted, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    assert_eq!(
        code(custom_editor(
            &custom(&planted, &[]),
            &file,
            None,
            &[&repository]
        )),
        ErrorCode::ActionBlocked
    );

    let program = harmless_program();
    let invocation = custom_editor(
        &custom(&program, &["--line", "{line}"]),
        &file,
        Some(7),
        &[&repository],
    )
    .unwrap();
    assert_eq!(
        invocation.program,
        normalize_verbatim(program.canonicalize().unwrap())
    );
    assert_eq!(
        texts(&invocation.args),
        [
            "--line".to_owned(),
            "7".to_owned(),
            file.to_string_lossy().into_owned()
        ]
    );
}

#[cfg(windows)]
#[test]
fn refuses_scripts_that_run_through_the_command_shell() {
    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("code.cmd");
    std::fs::write(&script, b"@echo off\r\n").unwrap();
    let error =
        custom_editor(&custom(&script, &[]), &dir.path().join("a.txt"), None, &[]).unwrap_err();
    assert_eq!(error.code, ErrorCode::EditorUnavailable);
}

#[cfg(unix)]
#[test]
fn refuses_a_file_that_is_not_executable() {
    let dir = tempfile::tempdir().unwrap();
    let plain = dir.path().join("editor");
    std::fs::write(&plain, b"").unwrap();
    let error =
        custom_editor(&custom(&plain, &[]), &dir.path().join("a.txt"), None, &[]).unwrap_err();
    assert_eq!(error.code, ErrorCode::EditorUnavailable);
}

#[cfg(all(unix, not(target_os = "macos")))]
#[test]
fn accepts_only_plain_desktop_file_ids() {
    assert_eq!(
        desktop_id(b"org.gnome.TextEditor.desktop\n").as_deref(),
        Some("org.gnome.TextEditor.desktop")
    );
    assert_eq!(desktop_id(b""), None);
    assert_eq!(desktop_id(b"-x.desktop"), None);
    assert_eq!(desktop_id(b"gedit"), None);
    assert_eq!(desktop_id(b"a b.desktop"), None);
    assert_eq!(desktop_id(b"../../x.desktop"), None);
    assert_eq!(desktop_id(b"one.desktop\ntwo.desktop"), None);
}

struct Setup {
    fx: Fixture,
    location: RepositoryLocation,
    worktrees: Worktrees,
    editor: EditorSettings,
    commit: ObjectId,
}

fn setup() -> Setup {
    let fx = Fixture::new();
    fx.write("src/lib.rs", "pub fn one() {}\n");
    let commit = fx.commit_all("first");
    let location = block_on(discover(&fx.runtime(), &fx.root)).unwrap();
    let worktrees = Worktrees::new(&fx.dir.path().join("data"));
    Setup {
        editor: custom(&harmless_program(), &["{file}"]),
        fx,
        location,
        worktrees,
        commit,
    }
}

impl Setup {
    fn open(
        &self,
        file: &SideFile,
        request: EditRequest,
        frozen: bool,
    ) -> AppResult<EditorOutcome> {
        let runtime = self.fx.runtime();
        let cancel = CancellationToken::new();
        let ctx = EditContext {
            runtime: &runtime,
            location: &self.location,
            worktrees: &self.worktrees,
            editor: &self.editor,
            cancel: &cancel,
            frozen,
        };
        block_on(open_file(&ctx, file, request, Some(1)))
    }

    fn side(&self, source: SnapshotSource, text: &str) -> SideFile {
        SideFile {
            source,
            label: "main".into(),
            path: path("src/lib.rs"),
            kind: EntryKind::File,
            id: Some(blob_id(self.location.object_format, text.as_bytes())),
        }
    }

    fn commit_source(&self) -> SnapshotSource {
        SnapshotSource::Commit {
            commit: self.commit.clone(),
            tree: self.fx.rev("HEAD^{tree}"),
        }
    }
}

#[test]
fn opens_a_working_tree_file_only_while_it_matches_what_is_shown() {
    let s = setup();
    let shown = s.side(SnapshotSource::WorkingTree, "pub fn one() {}\n");
    match s.open(&shown, EditRequest::Displayed, false).unwrap() {
        EditorOutcome::Opened { file, worktree } => {
            assert!(Path::new(&file).starts_with(&s.location.worktree_root));
            assert!(file.ends_with("lib.rs"));
            assert_eq!(worktree, None);
        }
        other => panic!("unexpected {other:?}"),
    }

    s.fx.write("src/lib.rs", "pub fn two() {}\n");
    assert_eq!(
        s.open(&shown, EditRequest::Displayed, false).unwrap(),
        EditorOutcome::Changed
    );
    assert_eq!(
        s.open(&shown, EditRequest::Displayed, true).unwrap(),
        EditorOutcome::Changed
    );
    // The current file, on explicit request, from a live view only.
    assert!(matches!(
        s.open(&shown, EditRequest::Current, false).unwrap(),
        EditorOutcome::Opened { .. }
    ));
    assert_eq!(
        s.open(&shown, EditRequest::Current, true).unwrap_err().code,
        ErrorCode::ActionBlocked
    );

    s.fx.remove("src/lib.rs");
    assert_eq!(
        s.open(&shown, EditRequest::Displayed, false).unwrap(),
        EditorOutcome::Missing
    );
    assert_eq!(
        s.open(&shown, EditRequest::Current, false).unwrap(),
        EditorOutcome::Missing
    );
}

#[test]
fn offers_a_copy_of_staged_content_and_never_opens_links() {
    let s = setup();
    let staged = s.side(SnapshotSource::Index, "pub fn one() {}\n");
    assert_eq!(
        s.open(&staged, EditRequest::Displayed, false).unwrap(),
        EditorOutcome::Staged
    );
    assert_eq!(
        s.open(&staged, EditRequest::Current, false).unwrap(),
        EditorOutcome::Staged
    );

    let mut link = s.side(SnapshotSource::WorkingTree, "target");
    link.kind = EntryKind::Symlink;
    assert_eq!(
        s.open(&link, EditRequest::Displayed, false)
            .unwrap_err()
            .code,
        ErrorCode::ActionBlocked
    );
}

#[test]
fn opens_a_commit_file_from_a_verified_worktree_only_on_request() {
    let s = setup();
    // The working tree moved on; the commit's file must come from the commit.
    s.fx.write("src/lib.rs", "pub fn edited() {}\n");
    let historical = s.side(s.commit_source(), "pub fn one() {}\n");
    assert_eq!(
        s.open(&historical, EditRequest::Displayed, true).unwrap(),
        EditorOutcome::Historical {
            commit: s.commit.clone(),
            label: "main".into()
        }
    );
    assert!(
        s.worktrees.root().read_dir().is_err(),
        "nothing is created before the request"
    );

    let EditorOutcome::Opened { file, worktree } =
        s.open(&historical, EditRequest::Worktree, true).unwrap()
    else {
        panic!("not opened");
    };
    let worktree = worktree.unwrap();
    assert_eq!(worktree.worktree.commit, s.commit);
    assert!(Path::new(&file).starts_with(&worktree.worktree.path));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "pub fn one() {}\n");

    // The same commit again reuses the verified worktree.
    let EditorOutcome::Opened {
        worktree: again, ..
    } = s.open(&historical, EditRequest::Worktree, true).unwrap()
    else {
        panic!("not opened");
    };
    assert!(again.unwrap().reused);
}
