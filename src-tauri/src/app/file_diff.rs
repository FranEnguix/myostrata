//! Builds the two-sided text diff of one file change. Shared by the main
//! window and comparison windows so both show identical rows and counts.

use std::sync::Arc;

use super::dto::{FileChangeDto, FileDiffContent, FileDiffDto, TextSideDto};
use super::session::RepoSession;
use crate::comparison::Comparison;
use crate::diff::{classify, diff_lines, has_bom, line_text, Line, TextKind};
use crate::error::{AppError, AppResult};
use crate::snapshot::content::Loaded;
use crate::snapshot::{Content, FileEntry, UnavailableReason};

/// The diff of `comparison.files[index]`.
pub async fn file_diff(
    session: &RepoSession,
    comparison: &Comparison,
    index: usize,
) -> AppResult<FileDiffDto> {
    let change = comparison
        .files
        .get(index)
        .ok_or_else(|| AppError::invalid_argument("Unknown file in this comparison."))?;

    let left = load_side(session, change.old.as_ref()).await?;
    let right = load_side(session, change.new.as_ref()).await?;
    let content = match (&left, &right) {
        (Side::Bytes(l), Side::Bytes(r))
            if classify(l) == TextKind::Utf8 && classify(r) == TextKind::Utf8 =>
        {
            match diff_lines(l, r) {
                Ok(diff) => FileDiffContent::Text {
                    left: text_side(l, &diff.left_lines),
                    right: text_side(r, &diff.right_lines),
                    rows: diff.rows,
                    hunks: diff.hunks,
                    added: diff.added,
                    removed: diff.removed,
                    eol: diff.eol,
                },
                Err(limit) => FileDiffContent::NoText {
                    left_kind: Some(TextKind::Utf8),
                    right_kind: Some(TextKind::Utf8),
                    left_unavailable: None,
                    right_unavailable: None,
                    limit: Some(limit),
                },
            }
        }
        _ => FileDiffContent::NoText {
            left_kind: left.kind(),
            right_kind: right.kind(),
            left_unavailable: left.unavailable(),
            right_unavailable: right.unavailable(),
            limit: None,
        },
    };
    Ok(FileDiffDto {
        comparison_id: comparison.id,
        file: FileChangeDto::new(index, change),
        base: comparison.base_label.clone(),
        target: comparison.target_label.clone(),
        content,
    })
}

enum Side {
    Bytes(Arc<[u8]>),
    Unavailable(UnavailableReason),
}

impl Side {
    fn kind(&self) -> Option<TextKind> {
        match self {
            Self::Bytes(bytes) => Some(classify(bytes)),
            Self::Unavailable(_) => None,
        }
    }

    fn unavailable(&self) -> Option<UnavailableReason> {
        match self {
            Self::Unavailable(reason) => Some(*reason),
            Self::Bytes(_) => None,
        }
    }
}

/// Loads one side; an absent side is an empty buffer (all lines added/removed).
async fn load_side(session: &RepoSession, entry: Option<&FileEntry>) -> AppResult<Side> {
    let Some(entry) = entry else {
        return Ok(Side::Bytes(Arc::from(&b""[..])));
    };
    if let Content::Gitlink { commit } = &entry.content {
        // Show submodule pointers the way Git does, as text.
        let text = format!("Subproject commit {commit}\n");
        return Ok(Side::Bytes(Arc::from(text.as_bytes())));
    }
    Ok(match session.store.load(&entry.content).await? {
        Loaded::Bytes(bytes) => Side::Bytes(bytes),
        Loaded::Unavailable(reason) => Side::Unavailable(reason),
    })
}

fn text_side(bytes: &[u8], lines: &[Line]) -> TextSideDto {
    TextSideDto {
        lines: lines
            .iter()
            .enumerate()
            .map(|(index, line)| line_text(bytes, line, index == 0))
            .collect(),
        terminators: lines.iter().map(|line| line.terminator).collect(),
        bom: has_bom(bytes),
    }
}
