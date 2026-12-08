//! Staging-area entries via `git ls-files --stage`, plus intent-to-add flags
//! read from the index file (which `ls-files` does not report).

use std::collections::HashSet;
use std::path::Path;
use std::sync::Arc;

use tokio_util::sync::CancellationToken;

use super::{
    now_ms, Content, EntryKind, FileEntry, Snapshot, SnapshotDiagnostic, SnapshotSource,
    UnavailableReason,
};
use crate::error::AppResult;
use crate::git::{split_nul, GitRuntime, ObjectFormat, ObjectId, RepoPath};

/// One raw index entry.
#[derive(Debug, Clone)]
pub struct IndexEntry {
    pub path: RepoPath,
    pub kind: EntryKind,
    pub id: ObjectId,
    /// 0 for a normal entry, 1–3 for conflict stages.
    pub stage: u8,
    pub skip_worktree: bool,
    /// Marked assume-unchanged: Git does not check the file for changes.
    pub assume_unchanged: bool,
    pub intent_to_add: bool,
}

/// All entries of the worktree's index.
#[derive(Debug, Clone, Default)]
pub struct IndexListing {
    pub entries: Vec<IndexEntry>,
    pub diagnostics: Vec<SnapshotDiagnostic>,
    /// False when intent-to-add flags could not be determined.
    pub intent_to_add_known: bool,
}

/// Lists index entries for the worktree whose per-worktree Git directory is
/// `git_dir`.
pub async fn list_index(
    runtime: &Arc<GitRuntime>,
    worktree_root: &Path,
    git_dir: &Path,
    format: ObjectFormat,
    cancel: CancellationToken,
) -> AppResult<IndexListing> {
    let output = runtime
        .command(worktree_root)
        .args(["ls-files", "-z", "--stage", "-v"])
        .output_limit(1024 * 1024 * 1024)
        .cancel_token(cancel)
        .run_success()
        .await?;
    let ita = std::fs::read(git_dir.join("index"))
        .ok()
        .and_then(|bytes| intent_to_add_paths(&bytes, format));

    let mut listing = IndexListing {
        intent_to_add_known: ita.is_some(),
        ..IndexListing::default()
    };
    let ita = ita.unwrap_or_default();
    for record in split_nul(&output) {
        match parse_ls_files_record(record) {
            Some((tag, mode, id, stage, raw_path)) => {
                let display = String::from_utf8_lossy(raw_path).into_owned();
                let (Some(path), Some(kind)) = (
                    RepoPath::from_git_bytes(raw_path),
                    EntryKind::from_mode(mode),
                ) else {
                    listing.diagnostics.push(SnapshotDiagnostic {
                        path: display,
                        message: "The index entry has an unsupported path or mode and was skipped."
                            .into(),
                    });
                    continue;
                };
                listing.entries.push(IndexEntry {
                    intent_to_add: ita.contains(raw_path),
                    path,
                    kind,
                    id,
                    stage,
                    skip_worktree: tag.eq_ignore_ascii_case(&b'S'),
                    // `-v` spells the tag in lowercase for assume-unchanged.
                    assume_unchanged: tag.is_ascii_lowercase(),
                });
            }
            None => listing.diagnostics.push(SnapshotDiagnostic {
                path: String::new(),
                message: "Git returned an index entry Myostrata could not read.".into(),
            }),
        }
    }
    if !listing.intent_to_add_known {
        listing.diagnostics.push(SnapshotDiagnostic {
            path: String::new(),
            message: "Intent-to-add entries could not be identified in this index format; they appear as empty staged files.".into(),
        });
    }
    Ok(listing)
}

/// Builds the staging-area snapshot: stage-0 blobs; conflicted and
/// intent-to-add paths are explicit unavailable entries.
pub fn index_snapshot(listing: &IndexListing) -> Snapshot {
    let mut snapshot = Snapshot::empty(SnapshotSource::Index);
    snapshot
        .diagnostics
        .extend(listing.diagnostics.iter().cloned());
    for entry in &listing.entries {
        let content = if entry.stage != 0 {
            Content::Unavailable {
                reason: UnavailableReason::Conflicted,
                size: None,
            }
        } else if entry.intent_to_add {
            Content::Unavailable {
                reason: UnavailableReason::IntentToAdd,
                size: None,
            }
        } else if entry.kind == EntryKind::Gitlink {
            Content::Gitlink {
                commit: entry.id.clone(),
            }
        } else {
            Content::Blob {
                id: entry.id.clone(),
                size: None,
            }
        };
        // Conflict stages share a path; the first one creates the entry.
        snapshot
            .entries
            .entry(entry.path.clone())
            .or_insert(FileEntry {
                kind: entry.kind,
                content,
            });
    }
    snapshot.captured_at_ms = now_ms();
    snapshot
}

/// `(tag, mode, id, stage, path)` of one `ls-files --stage -v` record.
type LsFilesRecord<'a> = (u8, &'a [u8], ObjectId, u8, &'a [u8]);

/// Parses `<tag> SP <mode> SP <id> SP <stage>\t<path>`.
fn parse_ls_files_record(record: &[u8]) -> Option<LsFilesRecord<'_>> {
    let tab = record.iter().position(|&b| b == b'\t')?;
    let (meta, path) = (&record[..tab], &record[tab + 1..]);
    let mut fields = meta.split(|&b| b == b' ');
    let tag = *fields.next()?.first()?;
    let mode = fields.next()?;
    let id = ObjectId::parse_bytes(fields.next()?)?;
    let stage = std::str::from_utf8(fields.next()?)
        .ok()?
        .parse::<u8>()
        .ok()?;
    Some((tag, mode, id, stage, path))
}

/// Extended-flag bit marking an intent-to-add entry.
const CE_INTENT_TO_ADD: u16 = 0x2000;
const CE_EXTENDED: u16 = 0x4000;

/// Reads the paths flagged intent-to-add from raw index bytes (versions 2–4).
///
/// Returns `None` for formats this reader does not handle (unknown versions,
/// split indexes, truncated data); callers then report the flag as unknown.
pub fn intent_to_add_paths(data: &[u8], format: ObjectFormat) -> Option<HashSet<Vec<u8>>> {
    let hash_len = format.hex_len() / 2;
    if data.get(0..4)? != b"DIRC" {
        return None;
    }
    let version = u32::from_be_bytes(data.get(4..8)?.try_into().ok()?);
    if !(2..=4).contains(&version) {
        return None;
    }
    let count = u32::from_be_bytes(data.get(8..12)?.try_into().ok()?);
    let mut pos = 12_usize;
    let mut previous: Vec<u8> = Vec::new();
    let mut result = HashSet::new();
    for _ in 0..count {
        let start = pos;
        pos = pos.checked_add(40 + hash_len)?;
        let flags = u16::from_be_bytes(data.get(pos..pos + 2)?.try_into().ok()?);
        pos += 2;
        let mut extended = 0_u16;
        if flags & CE_EXTENDED != 0 {
            if version < 3 {
                return None;
            }
            extended = u16::from_be_bytes(data.get(pos..pos + 2)?.try_into().ok()?);
            pos += 2;
        }
        let path = if version == 4 {
            let (strip, used) = read_offset_varint(data.get(pos..)?)?;
            pos += used;
            let nul = data.get(pos..)?.iter().position(|&b| b == 0)?;
            let keep = previous.len().checked_sub(usize::try_from(strip).ok()?)?;
            let mut path = previous[..keep].to_vec();
            path.extend_from_slice(&data[pos..pos + nul]);
            pos += nul + 1;
            path
        } else {
            let nul = data.get(pos..)?.iter().position(|&b| b == 0)?;
            let path = data[pos..pos + nul].to_vec();
            pos += nul;
            // Entries are NUL-padded to a multiple of eight bytes.
            pos = start + ((pos - start + 8) & !7);
            path
        };
        if extended & CE_INTENT_TO_ADD != 0 {
            result.insert(path.clone());
        }
        previous = path;
    }
    // A split index stores most entries in a shared file; flags here would be
    // incomplete, so report the format as unsupported.
    let trailer = data.len().checked_sub(hash_len)?;
    while pos + 8 <= trailer {
        let signature = &data[pos..pos + 4];
        let size = usize::try_from(u32::from_be_bytes(
            data.get(pos + 4..pos + 8)?.try_into().ok()?,
        ))
        .ok()?;
        if signature == b"link" {
            return None;
        }
        pos = pos.checked_add(8 + size)?;
    }
    Some(result)
}

/// Git's offset varint (used by index v4 path compression).
fn read_offset_varint(bytes: &[u8]) -> Option<(u64, usize)> {
    let mut iter = bytes.iter();
    let mut byte = *iter.next()?;
    let mut value = u64::from(byte & 0x7f);
    let mut used = 1;
    while byte & 0x80 != 0 {
        byte = *iter.next()?;
        used += 1;
        value = value.checked_add(1)?.checked_shl(7)? | u64::from(byte & 0x7f);
    }
    Some((value, used))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_tagged_stage_records() {
        let (tag, mode, _, stage, path) = parse_ls_files_record(
            b"S 100644 78981922613b2afb6025042ff6bd878ac1994e85 0\tdir/skip.txt",
        )
        .unwrap();
        assert_eq!(tag, b'S');
        assert_eq!(mode, b"100644");
        assert_eq!(stage, 0);
        assert_eq!(path, b"dir/skip.txt");
    }

    #[test]
    fn offset_varint_matches_git_encoding() {
        assert_eq!(read_offset_varint(&[0x05]), Some((5, 1)));
        // 128 encodes as 0x80 0x00 in Git's offset varint.
        assert_eq!(read_offset_varint(&[0x80, 0x00]), Some((128, 2)));
        assert_eq!(read_offset_varint(&[0x80]), None);
    }

    #[test]
    fn rejects_non_index_data() {
        assert!(intent_to_add_paths(b"not an index", ObjectFormat::Sha1).is_none());
    }
}
