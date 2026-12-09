//! Data transferred over IPC. TypeScript bindings are generated from these
//! types (`npm run bindings`); never hand-edit the generated files.

use serde::Serialize;
use ts_rs::TS;

use super::session::ComparisonSide;
use crate::analysis::snapshot::AnalysisProgress;
use crate::comparison::files::{
    CountLimitation, FileChange, FileStatus, LineCounts, MatchStrategy,
};
use crate::comparison::{Comparison, EndpointLabel};
use crate::diff::{DiffLimit, DiffRow, EolSummary, Hunk, Terminator, TextKind};
use crate::error::AppError;
use crate::git::executable::GitInstallation;
use crate::git::ObjectId;
use crate::repository::RepositorySummary;
use crate::revisions::commit::Signature;
use crate::revisions::history::Segment;
use crate::revisions::{EffectivePair, RefKind, RefSnapshot, Selection};
use crate::settings::Settings;
use crate::snapshot::{EntryKind, SnapshotDiagnostic, UnavailableReason};

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct EnvironmentDto {
    pub app_version: String,
    /// The operating system: `windows`, `macos`, `linux` or another Rust
    /// `std::env::consts::OS` value.
    pub platform: String,
    #[ts(optional = nullable)]
    pub git: Option<GitInstallation>,
    #[ts(optional = nullable)]
    pub git_error: Option<AppError>,
    pub settings: Settings,
    #[ts(optional = nullable)]
    pub settings_notice: Option<String>,
}

/// Where Myostrata keeps its files, and the limits it works within.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct StorageInfoDto {
    pub settings_file: String,
    pub worktrees_dir: String,
    pub cache_dir: String,
    /// Bytes the disk cache uses now.
    #[ts(type = "number")]
    pub cache_used_bytes: u64,
    pub limits: LimitsDto,
}

/// Fixed limits, in bytes.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct LimitsDto {
    /// Larger files are not compared line by line.
    #[ts(type = "number")]
    pub diff_file_bytes: u64,
    /// Larger working-tree files are not read at all.
    #[ts(type = "number")]
    pub hash_file_bytes: u64,
    /// Larger source files are listed but not analyzed.
    #[ts(type = "number")]
    pub parse_file_bytes: u64,
    /// Memory for file contents, per repository.
    #[ts(type = "number")]
    pub content_memory_bytes: u64,
    /// Memory for extracted models and analyses, per repository.
    #[ts(type = "number")]
    pub analysis_memory_bytes: u64,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct OpenedRepositoryDto {
    pub session_id: String,
    pub repository: RepositorySummary,
    pub refs: RefSnapshot,
    pub selection: SelectionDto,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct SelectionDto {
    pub selection: Selection,
    pub effective: EffectivePair,
}

impl From<Selection> for SelectionDto {
    fn from(selection: Selection) -> Self {
        Self {
            effective: selection.effective(),
            selection,
        }
    }
}

/// A ref decoration on a history row.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct RefLabelDto {
    pub kind: RefKind,
    pub ref_name: String,
    pub short_name: String,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct HistoryRowDto {
    pub id: ObjectId,
    pub short_id: String,
    pub parents: Vec<ObjectId>,
    pub lane: u16,
    pub color: u8,
    pub width: u16,
    pub segments: Vec<Segment>,
    pub is_merge: bool,
    pub shallow_boundary: bool,
    pub subject: String,
    #[ts(optional = nullable)]
    pub author: Option<Signature>,
    pub refs: Vec<RefLabelDto>,
    pub is_head: bool,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct HistoryPageDto {
    pub offset: u32,
    pub rows: Vec<HistoryRowDto>,
    /// Total number of commits reachable from the shown refs.
    pub total: u32,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct CommitDetailsDto {
    pub id: ObjectId,
    pub tree: ObjectId,
    pub parents: Vec<ObjectId>,
    #[ts(optional = nullable)]
    pub author: Option<Signature>,
    #[ts(optional = nullable)]
    pub committer: Option<Signature>,
    pub message: String,
    pub shallow_boundary: bool,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct FileSideDto {
    pub path: String,
    /// The path bytes are not valid UTF-8 and `path` is a lossy rendering.
    pub lossy_path: bool,
    pub kind: EntryKind,
    #[ts(optional = nullable)]
    pub unavailable: Option<UnavailableReason>,
    #[ts(optional = nullable)]
    pub object_id: Option<ObjectId>,
    #[ts(optional = nullable, type = "number")]
    pub size: Option<u64>,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct FileChangeDto {
    /// Index of the change within its comparison.
    pub id: u32,
    #[ts(optional = nullable)]
    pub old: Option<FileSideDto>,
    #[ts(optional = nullable)]
    pub new: Option<FileSideDto>,
    pub status: FileStatus,
    pub modified: bool,
    pub strategy: MatchStrategy,
    #[ts(optional = nullable)]
    pub similarity: Option<u32>,
    #[ts(optional = nullable)]
    pub counts: Option<LineCounts>,
    #[ts(optional = nullable)]
    pub count_limitation: Option<CountLimitation>,
}

fn side_dto(
    path: Option<&crate::git::RepoPath>,
    entry: Option<&crate::snapshot::FileEntry>,
) -> Option<FileSideDto> {
    let (path, entry) = (path?, entry?);
    let unavailable = match &entry.content {
        crate::snapshot::Content::Unavailable { reason, .. } => Some(*reason),
        _ => None,
    };
    Some(FileSideDto {
        path: path.display(),
        lossy_path: !path.is_utf8(),
        kind: entry.kind,
        unavailable,
        object_id: entry.content.id().cloned(),
        size: entry.content.size(),
    })
}

impl FileChangeDto {
    pub fn new(id: usize, change: &FileChange) -> Self {
        Self {
            id: u32::try_from(id).unwrap_or(u32::MAX),
            old: side_dto(change.old_path.as_ref(), change.old.as_ref()),
            new: side_dto(change.new_path.as_ref(), change.new.as_ref()),
            status: change.status,
            modified: change.modified,
            strategy: change.strategy,
            similarity: change.similarity,
            counts: change.counts,
            count_limitation: change.count_limitation,
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ChangeTotals {
    pub changed_files: u32,
    pub added_lines: u32,
    pub removed_lines: u32,
    /// Changed files whose line counts are unknown (binary, unavailable, ...).
    pub uncounted_files: u32,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ComparisonDto {
    pub comparison_id: u32,
    pub selection: Selection,
    pub effective: EffectivePair,
    pub base: EndpointLabel,
    pub target: EndpointLabel,
    /// Changed files only; unchanged files are omitted.
    pub files: Vec<FileChangeDto>,
    pub totals: ChangeTotals,
    pub complete: bool,
    pub diagnostics: Vec<SnapshotDiagnostic>,
    #[ts(type = "number")]
    pub created_at_ms: i64,
}

impl ComparisonDto {
    pub fn new(comparison: &Comparison) -> Self {
        let files: Vec<FileChangeDto> = comparison
            .files
            .iter()
            .enumerate()
            .filter(|(_, change)| change.is_change())
            .map(|(index, change)| FileChangeDto::new(index, change))
            .collect();
        let mut totals = ChangeTotals {
            changed_files: u32::try_from(files.len()).unwrap_or(u32::MAX),
            added_lines: 0,
            removed_lines: 0,
            uncounted_files: 0,
        };
        for file in &files {
            match file.counts {
                Some(counts) => {
                    totals.added_lines = totals.added_lines.saturating_add(counts.added);
                    totals.removed_lines = totals.removed_lines.saturating_add(counts.removed);
                }
                None if file.status != FileStatus::ModeChanged
                    && !(file.status == FileStatus::Moved && !file.modified) =>
                {
                    totals.uncounted_files += 1;
                }
                None => {}
            }
        }
        let mut diagnostics = comparison.base.diagnostics.clone();
        if !std::sync::Arc::ptr_eq(&comparison.base, &comparison.target) {
            diagnostics.extend(comparison.target.diagnostics.iter().cloned());
        }
        let complete = comparison.base.is_complete()
            && comparison.target.is_complete()
            && comparison
                .files
                .iter()
                .all(|f| f.status != FileStatus::Unknown);
        Self {
            comparison_id: comparison.id,
            selection: comparison.selection.clone(),
            effective: comparison.effective.clone(),
            base: comparison.base_label.clone(),
            target: comparison.target_label.clone(),
            files,
            totals,
            complete,
            diagnostics,
            created_at_ms: comparison.created_at_ms,
        }
    }
}

/// One side of a text diff.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct TextSideDto {
    pub lines: Vec<String>,
    pub terminators: Vec<Terminator>,
    pub bom: bool,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(tag = "type", rename_all = "camelCase")]
#[ts(export)]
pub enum FileDiffContent {
    Text {
        left: TextSideDto,
        right: TextSideDto,
        rows: Vec<DiffRow>,
        hunks: Vec<Hunk>,
        added: u32,
        removed: u32,
        eol: EolSummary,
    },
    /// No text diff: binary, unsupported encoding, too large or unavailable.
    #[serde(rename_all = "camelCase")]
    NoText {
        #[ts(optional = nullable)]
        left_kind: Option<TextKind>,
        #[ts(optional = nullable)]
        right_kind: Option<TextKind>,
        #[ts(optional = nullable)]
        left_unavailable: Option<UnavailableReason>,
        #[ts(optional = nullable)]
        right_unavailable: Option<UnavailableReason>,
        #[ts(optional = nullable)]
        limit: Option<DiffLimit>,
    },
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct FileDiffDto {
    pub comparison_id: u32,
    pub file: FileChangeDto,
    pub base: EndpointLabel,
    pub target: EndpointLabel,
    pub content: FileDiffContent,
}

/// Analysis progress for one side of a comparison's architecture.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ArchitectureProgressEvent {
    pub comparison_id: u32,
    pub side: ComparisonSide,
    #[serde(flatten)]
    #[ts(flatten)]
    pub progress: AnalysisProgress,
}
