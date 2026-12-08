//! Raw object access through a long-running `git cat-file --batch-command`.
//!
//! `cat-file` without `--filters`/`--textconv` returns stored object bytes and
//! never runs smudge filters, textconv drivers or LFS. Lazy fetching is disabled
//! by the command boundary, so a missing object is reported, never downloaded.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout};
use tokio::sync::Mutex;

use super::command::GitRuntime;
use super::object_id::ObjectId;
use crate::error::{AppError, AppResult, ErrorCode};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ObjectKind {
    Blob,
    Tree,
    Commit,
    Tag,
}

impl ObjectKind {
    fn parse(value: &str) -> Option<Self> {
        match value {
            "blob" => Some(Self::Blob),
            "tree" => Some(Self::Tree),
            "commit" => Some(Self::Commit),
            "tag" => Some(Self::Tag),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ObjectInfo {
    Found {
        id: ObjectId,
        kind: ObjectKind,
        size: u64,
    },
    Missing,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ObjectContent {
    Found { kind: ObjectKind, bytes: Vec<u8> },
    TooLarge { kind: ObjectKind, size: u64 },
    Missing,
}

struct BatchProcess {
    // Held so the process is killed when the reader is dropped.
    _child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
}

/// Serialized access to one `cat-file` process for a repository.
pub struct ObjectReader {
    runtime: Arc<GitRuntime>,
    worktree_root: PathBuf,
    process: Mutex<Option<BatchProcess>>,
}

impl ObjectReader {
    pub fn new(runtime: Arc<GitRuntime>, worktree_root: &Path) -> Self {
        Self {
            runtime,
            worktree_root: worktree_root.to_path_buf(),
            process: Mutex::new(None),
        }
    }

    fn spawn(&self) -> AppResult<BatchProcess> {
        let mut command = self
            .runtime
            .command(&self.worktree_root)
            .args(["cat-file", "--batch-command"])
            .build_process();
        command.stdin(std::process::Stdio::piped());
        command.stderr(std::process::Stdio::null());
        let mut child = command.spawn().map_err(|error| {
            AppError::new(ErrorCode::GitNotFound, "Git could not be started.")
                .with_details(format!("{:?}", error.kind()))
        })?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| AppError::internal("cat-file stdin unavailable"))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| AppError::internal("cat-file stdout unavailable"))?;
        Ok(BatchProcess {
            _child: child,
            stdin,
            stdout: BufReader::new(stdout),
        })
    }

    /// Sends one command, starting a new process once if the current one can
    /// no longer accept input (it exited, or its pipe is closed). Nothing has
    /// been read at that point, so retrying cannot desynchronize the protocol.
    async fn send(&self, slot: &mut Option<BatchProcess>, verb: &str, spec: &str) -> AppResult<()> {
        let process = ensure(slot, || self.spawn())?;
        if write_command(process, verb, spec).await.is_ok() {
            return Ok(());
        }
        *slot = None;
        let process = ensure(slot, || self.spawn())?;
        write_command(process, verb, spec).await
    }

    /// Returns object type and size without reading content.
    pub async fn info(&self, spec: &str) -> AppResult<ObjectInfo> {
        validate_spec(spec)?;
        let mut guard = self.process.lock().await;
        let result = async {
            self.send(&mut guard, "info", spec).await?;
            let process = ensure(&mut guard, || self.spawn())?;
            read_header(process).await
        }
        .await;
        if result.is_err() {
            // A protocol or I/O failure leaves the stream in an unknown state.
            *guard = None;
        }
        result.map(|header| match header {
            Header::Found { id, kind, size } => ObjectInfo::Found { id, kind, size },
            Header::Missing => ObjectInfo::Missing,
        })
    }

    /// Reads an object's raw bytes if its size is within `limit`.
    pub async fn read(&self, id: &ObjectId, limit: u64) -> AppResult<ObjectContent> {
        let (kind, size) = match self.info(id.as_str()).await? {
            ObjectInfo::Missing => return Ok(ObjectContent::Missing),
            ObjectInfo::Found { kind, size, .. } => (kind, size),
        };
        if size > limit {
            return Ok(ObjectContent::TooLarge { kind, size });
        }
        let mut guard = self.process.lock().await;
        let result = async {
            self.send(&mut guard, "contents", id.as_str()).await?;
            let process = ensure(&mut guard, || self.spawn())?;
            match read_header(process).await? {
                Header::Missing => Ok(ObjectContent::Missing),
                Header::Found { kind, size, .. } => {
                    let len = usize::try_from(size).map_err(|_| {
                        AppError::new(ErrorCode::LimitExceeded, "Object too large.")
                    })?;
                    let mut bytes = vec![0_u8; len];
                    process
                        .stdout
                        .read_exact(&mut bytes)
                        .await
                        .map_err(|e| AppError::io("Reading a Git object", &e))?;
                    let mut newline = [0_u8; 1];
                    process
                        .stdout
                        .read_exact(&mut newline)
                        .await
                        .map_err(|e| AppError::io("Reading a Git object", &e))?;
                    Ok(ObjectContent::Found { kind, bytes })
                }
            }
        }
        .await;
        if result.is_err() {
            *guard = None;
        }
        result
    }
}

fn ensure(
    slot: &mut Option<BatchProcess>,
    spawn: impl FnOnce() -> AppResult<BatchProcess>,
) -> AppResult<&mut BatchProcess> {
    if slot.is_none() {
        *slot = Some(spawn()?);
    }
    slot.as_mut()
        .ok_or_else(|| AppError::internal("cat-file process unavailable"))
}

/// Object specifications are full IDs or `<refname>^{commit}`-style peel
/// expressions built by Myostrata from validated ref names. Anything with
/// whitespace or control characters could desynchronize the protocol.
fn validate_spec(spec: &str) -> AppResult<()> {
    if spec.is_empty() || spec.starts_with('-') || spec.bytes().any(|b| b <= b' ' || b == 0x7f) {
        return Err(AppError::invalid_argument("Invalid object specification."));
    }
    Ok(())
}

async fn write_command(process: &mut BatchProcess, verb: &str, spec: &str) -> AppResult<()> {
    let line = format!("{verb} {spec}\n");
    process
        .stdin
        .write_all(line.as_bytes())
        .await
        .map_err(|e| AppError::io("Writing to Git", &e))?;
    process
        .stdin
        .flush()
        .await
        .map_err(|e| AppError::io("Writing to Git", &e))
}

enum Header {
    Found {
        id: ObjectId,
        kind: ObjectKind,
        size: u64,
    },
    Missing,
}

async fn read_header(process: &mut BatchProcess) -> AppResult<Header> {
    let mut line = String::new();
    let read = process
        .stdout
        .read_line(&mut line)
        .await
        .map_err(|e| AppError::io("Reading from Git", &e))?;
    if read == 0 {
        return Err(AppError::new(
            ErrorCode::GitCommandFailed,
            "Git object reader exited unexpectedly.",
        )
        .retryable());
    }
    parse_header(line.trim_end_matches('\n'))
}

fn parse_header(line: &str) -> AppResult<Header> {
    if line.ends_with(" missing") || line.ends_with(" ambiguous") {
        return Ok(Header::Missing);
    }
    let mut parts = line.split(' ');
    let id = parts.next().and_then(ObjectId::parse);
    let kind = parts.next().and_then(ObjectKind::parse);
    let size = parts.next().and_then(|s| s.parse::<u64>().ok());
    match (id, kind, size, parts.next()) {
        (Some(id), Some(kind), Some(size), None) => Ok(Header::Found { id, kind, size }),
        _ => Err(AppError::new(
            ErrorCode::GitCommandFailed,
            "Unexpected output from the Git object reader.",
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_found_and_missing_headers() {
        let found = parse_header("4b825dc642cb6eb9a060e54bf8d69288fbee4904 tree 0").unwrap();
        assert!(matches!(
            found,
            Header::Found {
                kind: ObjectKind::Tree,
                size: 0,
                ..
            }
        ));
        assert!(matches!(
            parse_header("deadbeef missing").unwrap(),
            Header::Missing
        ));
        assert!(parse_header("garbage").is_err());
    }

    #[test]
    fn rejects_specs_that_could_desync_protocol() {
        assert!(validate_spec("abc def").is_err());
        assert!(validate_spec("abc\ninfo x").is_err());
        assert!(validate_spec("--batch").is_err());
        assert!(validate_spec("refs/heads/main^{commit}").is_ok());
    }
}
