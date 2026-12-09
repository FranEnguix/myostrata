//! Opening a compared file in the user's editor (spec §10.3).
//!
//! Only on the user's request, and only content that is exactly what the
//! comparison shows: a working-tree file whose bytes still match, or a
//! commit's file in a temporary worktree verified unchanged. Staged content
//! has no file of its own, so it is copied instead. The editor is the system's
//! text editor or a program the user chose by its full path, started directly
//! with separate arguments: never through a shell, never a program inside the
//! repository. What the editor does afterwards is up to the editor.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;
use ts_rs::TS;

use super::worktrees::{OpenedWorktree, Worktrees};
use crate::comparison::files::FileChange;
use crate::comparison::Comparison;
use crate::error::{AppError, AppResult, ErrorCode};
use crate::git::{GitRuntime, ObjectId, RepoPath};
use crate::repository::{normalize_verbatim, RepositoryLocation};
use crate::settings::{EditorKind, EditorSettings};
use crate::snapshot::worktree::current_file_id;
use crate::snapshot::{EntryKind, FileEntry, Snapshot, SnapshotSource};

/// Replaced by the file's full path in editor arguments.
const FILE: &str = "{file}";
/// Replaced by the line to show (1 when none is given).
const LINE: &str = "{line}";

/// Which content to open.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum EditRequest {
    /// Exactly the content shown, or nothing.
    Displayed,
    /// The working-tree file as it is now, even if it changed since it was
    /// shown. Live views only.
    Current,
    /// A commit's file, from a temporary worktree created if needed.
    Worktree,
}

/// What happened to a request to open a file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(tag = "outcome", rename_all = "camelCase")]
#[ts(export)]
pub enum EditorOutcome {
    /// The editor was started with `file`.
    #[serde(rename_all = "camelCase")]
    Opened {
        file: String,
        /// The temporary worktree that holds the file, for a commit's file.
        #[ts(optional = nullable)]
        worktree: Option<Box<OpenedWorktree>>,
    },
    /// The working-tree file no longer matches what is shown.
    Changed,
    /// The working-tree file is gone, or is no longer a regular file that can
    /// be read.
    Missing,
    /// Staged content exists only in Git's index: copy it instead.
    Staged,
    /// A commit's content: opening it needs a temporary worktree, created
    /// only on explicit request.
    #[serde(rename_all = "camelCase")]
    Historical { commit: ObjectId, label: String },
}

/// What opening one side of a file change needs, kept without its snapshot.
#[derive(Debug, Clone)]
pub struct SideFile {
    source: SnapshotSource,
    /// The endpoint's title, such as `main` or a short hash.
    label: String,
    path: RepoPath,
    kind: EntryKind,
    /// The content shown; `None` when it could not be read.
    id: Option<ObjectId>,
}

impl SideFile {
    /// One side of a file change; `None` when the file is not on that side.
    pub fn new(
        snapshot: &Snapshot,
        label: &str,
        path: Option<&RepoPath>,
        entry: Option<&FileEntry>,
    ) -> Option<Self> {
        let entry = entry?;
        Some(Self {
            source: snapshot.source.clone(),
            label: label.to_owned(),
            path: path?.clone(),
            kind: entry.kind,
            id: entry.content.id().cloned(),
        })
    }
}

/// Both sides of one file change, for windows that outlive the comparison.
#[derive(Debug, Clone)]
pub struct EditableFile {
    pub base: Option<SideFile>,
    pub target: Option<SideFile>,
}

impl EditableFile {
    pub fn new(comparison: &Comparison, change: &FileChange) -> Self {
        Self {
            base: SideFile::new(
                &comparison.base,
                &comparison.base_label.title,
                change.old_path.as_ref(),
                change.old.as_ref(),
            ),
            target: SideFile::new(
                &comparison.target,
                &comparison.target_label.title,
                change.new_path.as_ref(),
                change.new.as_ref(),
            ),
        }
    }
}

/// Everything opening a file needs besides the file.
pub struct EditContext<'a> {
    pub runtime: &'a Arc<GitRuntime>,
    pub location: &'a RepositoryLocation,
    pub worktrees: &'a Worktrees,
    pub editor: &'a EditorSettings,
    pub cancel: &'a CancellationToken,
    /// The request comes from a frozen window: only the exact content shown
    /// may be opened.
    pub frozen: bool,
}

/// Opens `file` as `request` asks, or says why it was not opened. The caller
/// holds the repository action lock when `request` is
/// [`EditRequest::Worktree`], which may create a worktree.
pub async fn open_file(
    ctx: &EditContext<'_>,
    file: &SideFile,
    request: EditRequest,
    line: Option<u32>,
) -> AppResult<EditorOutcome> {
    match file.kind {
        EntryKind::File | EntryKind::Executable => {}
        EntryKind::Symlink => {
            return Err(AppError::new(
                ErrorCode::ActionBlocked,
                "This is a symbolic link. It is not opened, so its target is never followed.",
            ))
        }
        EntryKind::Gitlink => {
            return Err(AppError::new(
                ErrorCode::ActionBlocked,
                "This is a submodule's commit pointer, not a file to open.",
            ))
        }
    }
    match (&file.source, request) {
        (SnapshotSource::Index, _) => Ok(EditorOutcome::Staged),
        (SnapshotSource::EmptyTree, _) => Err(AppError::invalid_argument(
            "This file is not on that side of the comparison.",
        )),
        (SnapshotSource::WorkingTree, EditRequest::Worktree) => Err(AppError::invalid_argument(
            "Working-tree files are opened where they are.",
        )),
        (SnapshotSource::WorkingTree, request) => {
            if request == EditRequest::Current && ctx.frozen {
                return Err(AppError::new(
                    ErrorCode::ActionBlocked,
                    "A frozen window opens only the exact content it shows. Copy it instead, or open the file from a live view.",
                ));
            }
            let root = ctx.location.worktree_root.clone();
            let Some((host, current)) = current_file(&root, &file.path, ctx).await? else {
                return Ok(EditorOutcome::Missing);
            };
            if request == EditRequest::Displayed && file.id.as_ref() != Some(&current) {
                return Ok(EditorOutcome::Changed);
            }
            launch(ctx, &host, &root, line).await?;
            Ok(EditorOutcome::Opened {
                file: host.to_string_lossy().into_owned(),
                worktree: None,
            })
        }
        (SnapshotSource::Commit { commit, .. }, EditRequest::Worktree) => {
            // `open` verifies the worktree (new or reused) is exactly its
            // commit, so its file is the commit's file as Git checks it out.
            let opened = ctx
                .worktrees
                .open(ctx.runtime, ctx.location, commit, &file.label, ctx.cancel)
                .await?;
            let root = PathBuf::from(&opened.worktree.path);
            let Some((host, _)) = current_file(&root, &file.path, ctx).await? else {
                return Err(AppError::new(
                    ErrorCode::ActionBlocked,
                    "The temporary worktree does not hold this file as a regular file, so it is not opened.",
                ));
            };
            launch(ctx, &host, &root, line).await?;
            Ok(EditorOutcome::Opened {
                file: host.to_string_lossy().into_owned(),
                worktree: Some(Box::new(opened)),
            })
        }
        (SnapshotSource::Commit { commit, .. }, _) => Ok(EditorOutcome::Historical {
            commit: commit.clone(),
            label: file.label.clone(),
        }),
    }
}

/// The file at `path` under `root` and its blob ID, when it is a regular
/// file reached through real folders.
async fn current_file(
    root: &Path,
    path: &RepoPath,
    ctx: &EditContext<'_>,
) -> AppResult<Option<(PathBuf, ObjectId)>> {
    let root = root.to_path_buf();
    let path = path.clone();
    let format = ctx.location.object_format;
    tokio::task::spawn_blocking(move || {
        let id = current_file_id(&root, &path, format)?;
        Some((path.to_host_path(&root)?, id))
    })
    .await
    .map_err(|_| AppError::internal("Checking the file stopped unexpectedly."))
}

/// Starts the configured editor on `file`, with `cwd` as its folder.
async fn launch(
    ctx: &EditContext<'_>,
    file: &Path,
    cwd: &Path,
    line: Option<u32>,
) -> AppResult<()> {
    let invocation = match ctx.editor.kind {
        EditorKind::System => system_editor(file).await?,
        EditorKind::Custom => {
            let roots = ctx.worktrees.roots();
            let mut forbidden = vec![
                ctx.location.worktree_root.as_path(),
                ctx.location.git_dir.as_path(),
                ctx.location.common_dir.as_path(),
            ];
            forbidden.extend(roots.iter().map(PathBuf::as_path));
            custom_editor(ctx.editor, file, line, &forbidden)?
        }
    };
    invocation.spawn(cwd)
}

/// A program and its arguments, run directly.
#[derive(Debug, PartialEq, Eq)]
struct Invocation {
    program: PathBuf,
    args: Vec<OsString>,
}

impl Invocation {
    fn spawn(self, cwd: &Path) -> AppResult<()> {
        let mut child = std::process::Command::new(&self.program)
            .args(&self.args)
            .current_dir(cwd)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|error| {
                unavailable(format!("The editor could not be started: {error}."))
                    .with_details(self.program.display().to_string())
            })?;
        // Reap it whenever it exits: an editor may run for hours.
        let _ = std::thread::Builder::new()
            .name("editor".into())
            .spawn(move || {
                let _ = child.wait();
            });
        Ok(())
    }
}

fn unavailable(message: impl Into<String>) -> AppError {
    AppError::new(ErrorCode::EditorUnavailable, message)
}

/// The editor the user chose, checked: a program given by its full path,
/// outside every folder in `forbidden`.
fn custom_editor(
    editor: &EditorSettings,
    file: &Path,
    line: Option<u32>,
    forbidden: &[&Path],
) -> AppResult<Invocation> {
    let chosen = editor.executable.trim();
    if chosen.is_empty() {
        return Err(unavailable(
            "No editor program is chosen. Choose one in Settings, under Code comparison, or use the system editor.",
        ));
    }
    let chosen = Path::new(chosen);
    if !chosen.is_absolute() {
        return Err(unavailable(
            "The editor program must be given by its full path. Choose it again in Settings, under Code comparison.",
        ));
    }
    let program = chosen.canonicalize().map(normalize_verbatim).map_err(|_| {
        unavailable(
            "The editor program was not found. Choose it again in Settings, under Code comparison.",
        )
    })?;
    let inside = forbidden
        .iter()
        .filter_map(|root| root.canonicalize().ok().map(normalize_verbatim))
        .any(|root| program.starts_with(root));
    if inside {
        return Err(AppError::new(
            ErrorCode::ActionBlocked,
            "The editor program lies inside the repository or a temporary worktree, so Myostrata does not run it.",
        ));
    }
    #[cfg(target_os = "macos")]
    {
        let bundle = program.is_dir()
            && program
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("app"));
        if bundle {
            // An application bundle opens the file itself; it takes no
            // arguments.
            return Ok(Invocation {
                program: PathBuf::from("/usr/bin/open"),
                args: vec!["-a".into(), program.into(), file.into()],
            });
        }
    }
    check_program(&program)?;
    Ok(Invocation {
        program,
        args: arguments(&editor.arguments, file, line)?,
    })
}

#[cfg(windows)]
fn check_program(program: &Path) -> AppResult<()> {
    let runnable = program.is_file()
        && program
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("exe") || e.eq_ignore_ascii_case("com"));
    if runnable {
        Ok(())
    } else {
        Err(unavailable(
            "Choose the editor's program file (.exe). Scripts such as .cmd or .bat files run through the command shell, so they are not used.",
        ))
    }
}

#[cfg(unix)]
fn check_program(program: &Path) -> AppResult<()> {
    use std::os::unix::fs::PermissionsExt;
    let runnable = std::fs::metadata(program)
        .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0);
    if runnable {
        Ok(())
    } else {
        Err(unavailable(
            "The chosen editor is not a program that can be run.",
        ))
    }
}

/// The editor's arguments with `{file}` and `{line}` replaced; the file is
/// added last when no argument names it.
fn arguments(template: &[String], file: &Path, line: Option<u32>) -> AppResult<Vec<OsString>> {
    let line = line.unwrap_or(1).max(1).to_string();
    let mut named = false;
    let mut args = Vec::with_capacity(template.len() + 1);
    for argument in template {
        if argument == FILE {
            args.push(file.as_os_str().to_owned());
            named = true;
            continue;
        }
        let mut text = argument.replace(LINE, &line);
        if text.contains(FILE) {
            let path = file.to_str().ok_or_else(|| {
                AppError::invalid_argument(
                    "This file's path cannot be written inside an editor argument. Use {file} as an argument of its own.",
                )
            })?;
            text = text.replace(FILE, path);
            named = true;
        }
        args.push(text.into());
    }
    if !named {
        args.push(file.as_os_str().to_owned());
    }
    Ok(args)
}

/// Notepad, from the Windows folder.
#[cfg(windows)]
#[allow(clippy::unused_async)]
async fn system_editor(file: &Path) -> AppResult<Invocation> {
    let windows = std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    let notepad = windows.join("System32").join("notepad.exe");
    if !notepad.is_file() {
        return Err(unavailable(
            "Notepad was not found. Choose an editor in Settings, under Code comparison.",
        ));
    }
    Ok(Invocation {
        program: notepad,
        args: vec![file.into()],
    })
}

/// The default text editor, through `open -t`.
#[cfg(target_os = "macos")]
#[allow(clippy::unused_async)]
async fn system_editor(file: &Path) -> AppResult<Invocation> {
    Ok(Invocation {
        program: PathBuf::from("/usr/bin/open"),
        args: vec!["-t".into(), file.into()],
    })
}

/// The default application for plain text, found with `xdg-mime` and
/// started with `gtk-launch`. The file's own type is not used, so a script
/// is never handed to whatever runs scripts.
#[cfg(all(unix, not(target_os = "macos")))]
async fn system_editor(file: &Path) -> AppResult<Invocation> {
    let not_found = || {
        unavailable(
            "No default text editor could be found (xdg-mime and gtk-launch are needed). Choose an editor in Settings, under Code comparison.",
        )
    };
    let lookup = find_program("xdg-mime").ok_or_else(not_found)?;
    let launcher = find_program("gtk-launch").ok_or_else(not_found)?;
    let output = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        tokio::process::Command::new(&lookup)
            .args(["query", "default", "text/plain"])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .output(),
    )
    .await
    .map_err(|_| not_found())?
    .map_err(|_| not_found())?;
    let id = desktop_id(&output.stdout).ok_or_else(not_found)?;
    Ok(Invocation {
        program: launcher,
        args: vec![id.into(), file.into()],
    })
}

/// A program on `PATH`, from absolute folders only.
#[cfg(all(unix, not(target_os = "macos")))]
fn find_program(name: &str) -> Option<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join(name))
        .find(|candidate| {
            std::fs::metadata(candidate)
                .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
        })
}

/// A desktop file ID as `xdg-mime` prints it, such as
/// `org.gnome.TextEditor.desktop`.
#[cfg(all(unix, not(target_os = "macos")))]
fn desktop_id(output: &[u8]) -> Option<String> {
    let text = std::str::from_utf8(output).ok()?.trim();
    let valid = text.len() <= 255
        && text.ends_with(".desktop")
        && !text.starts_with(['-', '.'])
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'));
    valid.then(|| text.to_owned())
}

#[cfg(test)]
mod tests;
