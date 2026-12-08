//! Deterministic line diffs shared by file counts, the Changed files view and
//! comparison windows, so every surface reports the same numbers.
//!
//! Lines are compared exactly, including their terminators: an LF/CRLF change
//! is a real change and is summarized explicitly. Nothing is normalized.

use serde::Serialize;
use similar::{capture_diff_slices, Algorithm, DiffOp};
use ts_rs::TS;

/// Largest number of lines diffed per side.
pub const MAX_DIFF_LINES: usize = 200_000;

/// How a byte buffer can be presented.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum TextKind {
    /// Valid UTF-8 (optionally with a byte-order mark).
    Utf8,
    /// Contains NUL bytes in its first 8000 bytes (Git's heuristic).
    Binary,
    /// Not valid UTF-8; shown as metadata only, never as guessed text.
    UnsupportedEncoding,
}

const UTF8_BOM: &[u8] = b"\xEF\xBB\xBF";

/// Classifies bytes using Git's binary heuristic and UTF-8 validity.
pub fn classify(bytes: &[u8]) -> TextKind {
    let probe = &bytes[..bytes.len().min(8000)];
    if probe.contains(&0) {
        TextKind::Binary
    } else if std::str::from_utf8(bytes).is_ok() {
        TextKind::Utf8
    } else {
        TextKind::UnsupportedEncoding
    }
}

/// Line terminator as stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum Terminator {
    Lf,
    CrLf,
    /// Last line without a trailing newline.
    None,
}

/// One line of a buffer: byte range of its content (without terminator).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Line {
    pub start: usize,
    pub end: usize,
    pub terminator: Terminator,
}

/// Splits bytes into lines, keeping exact terminator information. An empty
/// buffer has zero lines. A leading UTF-8 BOM belongs to the first line's bytes.
pub fn split_lines(bytes: &[u8]) -> Vec<Line> {
    let mut lines = Vec::new();
    let mut start = 0;
    for (index, &byte) in bytes.iter().enumerate() {
        if byte == b'\n' {
            let (end, terminator) = if index > start && bytes[index - 1] == b'\r' {
                (index - 1, Terminator::CrLf)
            } else {
                (index, Terminator::Lf)
            };
            lines.push(Line {
                start,
                end,
                terminator,
            });
            start = index + 1;
        }
    }
    if start < bytes.len() {
        lines.push(Line {
            start,
            end: bytes.len(),
            terminator: Terminator::None,
        });
    }
    lines
}

/// Full bytes of a line including its terminator (the comparison key).
fn line_with_terminator<'a>(bytes: &'a [u8], line: &Line) -> &'a [u8] {
    let end = match line.terminator {
        Terminator::Lf => line.end + 1,
        Terminator::CrLf => line.end + 2,
        Terminator::None => line.end,
    };
    &bytes[line.start..end]
}

/// A row of the aligned two-sided view. Line indexes are 0-based; display
/// numbers are `index + 1`. A missing side is synthetic filler.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct DiffRow {
    #[ts(optional = nullable)]
    pub left: Option<u32>,
    #[ts(optional = nullable)]
    pub right: Option<u32>,
    /// Hunk this row belongs to; `None` for equal rows.
    #[ts(optional = nullable)]
    pub hunk: Option<u32>,
}

/// A contiguous edit block, as a range of rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Hunk {
    pub first_row: u32,
    /// Exclusive.
    pub end_row: u32,
    pub removed: u32,
    pub added: u32,
}

/// Line-ending facts for both sides.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct EolSummary {
    pub left_lf: u32,
    pub left_crlf: u32,
    pub left_missing_final_newline: bool,
    pub right_lf: u32,
    pub right_crlf: u32,
    pub right_missing_final_newline: bool,
    /// Every difference disappears when line terminators are ignored.
    pub only_line_endings_differ: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineDiff {
    pub left_lines: Vec<Line>,
    pub right_lines: Vec<Line>,
    pub rows: Vec<DiffRow>,
    pub hunks: Vec<Hunk>,
    pub added: u32,
    pub removed: u32,
    pub eol: EolSummary,
}

/// Why a diff was not computed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum DiffLimit {
    TooManyLines,
}

/// Diffs two buffers line by line (Myers). Deletions and additions inside one
/// edit block are aligned by ordinal position, and the shorter side is padded
/// with filler rows that carry no source line.
pub fn diff_lines(left: &[u8], right: &[u8]) -> Result<LineDiff, DiffLimit> {
    let left_lines = split_lines(left);
    let right_lines = split_lines(right);
    if left_lines.len() > MAX_DIFF_LINES || right_lines.len() > MAX_DIFF_LINES {
        return Err(DiffLimit::TooManyLines);
    }
    let left_keys: Vec<&[u8]> = left_lines
        .iter()
        .map(|l| line_with_terminator(left, l))
        .collect();
    let right_keys: Vec<&[u8]> = right_lines
        .iter()
        .map(|l| line_with_terminator(right, l))
        .collect();
    let ops = capture_diff_slices(Algorithm::Myers, &left_keys, &right_keys);

    let mut rows: Vec<DiffRow> = Vec::with_capacity(left_lines.len().max(right_lines.len()));
    let mut hunks: Vec<Hunk> = Vec::new();
    let mut added = 0_u32;
    let mut removed = 0_u32;
    // Adjacent non-equal ops form one hunk.
    let mut open_hunk: Option<Hunk> = None;
    let close = |open: &mut Option<Hunk>, hunks: &mut Vec<Hunk>| {
        if let Some(hunk) = open.take() {
            hunks.push(hunk);
        }
    };

    for op in ops {
        let (old_index, old_len, new_index, new_len) = match op {
            DiffOp::Equal {
                old_index,
                new_index,
                len,
            } => {
                close(&mut open_hunk, &mut hunks);
                for offset in 0..len {
                    rows.push(DiffRow {
                        left: Some(to_u32(old_index + offset)),
                        right: Some(to_u32(new_index + offset)),
                        hunk: None,
                    });
                }
                continue;
            }
            DiffOp::Delete {
                old_index,
                old_len,
                new_index,
            } => (old_index, old_len, new_index, 0),
            DiffOp::Insert {
                old_index,
                new_index,
                new_len,
            } => (old_index, 0, new_index, new_len),
            DiffOp::Replace {
                old_index,
                old_len,
                new_index,
                new_len,
            } => (old_index, old_len, new_index, new_len),
        };
        let hunk_id = to_u32(hunks.len());
        let hunk = open_hunk.get_or_insert(Hunk {
            first_row: to_u32(rows.len()),
            end_row: to_u32(rows.len()),
            removed: 0,
            added: 0,
        });
        for offset in 0..old_len.max(new_len) {
            rows.push(DiffRow {
                left: (offset < old_len).then(|| to_u32(old_index + offset)),
                right: (offset < new_len).then(|| to_u32(new_index + offset)),
                hunk: Some(hunk_id),
            });
        }
        hunk.end_row = to_u32(rows.len());
        hunk.removed += to_u32(old_len);
        hunk.added += to_u32(new_len);
        removed += to_u32(old_len);
        added += to_u32(new_len);
    }
    close(&mut open_hunk, &mut hunks);

    let eol = eol_summary(left, &left_lines, right, &right_lines, added + removed > 0);
    Ok(LineDiff {
        left_lines,
        right_lines,
        rows,
        hunks,
        added,
        removed,
        eol,
    })
}

fn eol_summary(
    left: &[u8],
    left_lines: &[Line],
    right: &[u8],
    right_lines: &[Line],
    differs: bool,
) -> EolSummary {
    let count =
        |lines: &[Line], t: Terminator| to_u32(lines.iter().filter(|l| l.terminator == t).count());
    let content = |bytes: &[u8], lines: &[Line]| -> Vec<Vec<u8>> {
        lines
            .iter()
            .map(|l| bytes[l.start..l.end].to_vec())
            .collect()
    };
    EolSummary {
        left_lf: count(left_lines, Terminator::Lf),
        left_crlf: count(left_lines, Terminator::CrLf),
        left_missing_final_newline: left_lines
            .last()
            .is_some_and(|l| l.terminator == Terminator::None),
        right_lf: count(right_lines, Terminator::Lf),
        right_crlf: count(right_lines, Terminator::CrLf),
        right_missing_final_newline: right_lines
            .last()
            .is_some_and(|l| l.terminator == Terminator::None),
        only_line_endings_differ: differs
            && content(left, left_lines) == content(right, right_lines),
    }
}

/// Counts only (no rows), for summaries.
pub fn count_changes(left: &[u8], right: &[u8]) -> Result<(u32, u32), DiffLimit> {
    diff_lines(left, right).map(|d| (d.added, d.removed))
}

fn to_u32(value: usize) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

/// Decodes a line's content for display. Callers only use this for buffers
/// classified as UTF-8; a leading BOM is excluded from the first line's text.
pub fn line_text(bytes: &[u8], line: &Line, is_first: bool) -> String {
    let mut slice = &bytes[line.start..line.end];
    if is_first && slice.starts_with(UTF8_BOM) {
        slice = &slice[UTF8_BOM.len()..];
    }
    String::from_utf8_lossy(slice).into_owned()
}

/// Whether the buffer starts with a UTF-8 byte-order mark.
pub fn has_bom(bytes: &[u8]) -> bool {
    bytes.starts_with(UTF8_BOM)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_lines_preserving_terminators() {
        let lines = split_lines(b"a\r\nb\nc");
        assert_eq!(
            lines.iter().map(|l| l.terminator).collect::<Vec<_>>(),
            vec![Terminator::CrLf, Terminator::Lf, Terminator::None]
        );
        assert!(split_lines(b"").is_empty());
        assert_eq!(split_lines(b"\n").len(), 1);
    }

    #[test]
    fn identical_buffers_have_no_hunks() {
        let diff = diff_lines(b"a\nb\n", b"a\nb\n").unwrap();
        assert_eq!((diff.added, diff.removed), (0, 0));
        assert!(diff.hunks.is_empty());
        assert_eq!(diff.rows.len(), 2);
    }

    #[test]
    fn replacement_counts_one_removal_and_one_addition() {
        let diff = diff_lines(b"a\nb\nc\n", b"a\nB\nc\n").unwrap();
        assert_eq!((diff.added, diff.removed), (1, 1));
        assert_eq!(diff.hunks.len(), 1);
        // Removed and added lines are aligned on one row.
        assert_eq!(
            diff.rows[1],
            DiffRow {
                left: Some(1),
                right: Some(1),
                hunk: Some(0)
            }
        );
    }

    #[test]
    fn shorter_side_is_padded_with_filler() {
        let diff = diff_lines(b"x\n", b"y\nz\nw\n").unwrap();
        assert_eq!((diff.added, diff.removed), (3, 1));
        assert_eq!(diff.rows.len(), 3);
        assert_eq!(diff.rows[1].left, None);
        assert_eq!(diff.rows[2].right, Some(2));
    }

    #[test]
    fn separate_edits_form_separate_hunks() {
        let diff = diff_lines(b"1\n2\n3\n4\n5\n", b"1\nX\n3\n4\nY\n").unwrap();
        assert_eq!(diff.hunks.len(), 2);
        assert_eq!(diff.rows[1].hunk, Some(0));
        assert_eq!(diff.rows[4].hunk, Some(1));
    }

    #[test]
    fn line_ending_change_is_a_real_change_and_summarized() {
        let diff = diff_lines(b"a\nb\n", b"a\r\nb\r\n").unwrap();
        assert_eq!((diff.added, diff.removed), (2, 2));
        assert!(diff.eol.only_line_endings_differ);
        assert_eq!(diff.eol.left_lf, 2);
        assert_eq!(diff.eol.right_crlf, 2);
    }

    #[test]
    fn missing_final_newline_is_a_change() {
        let diff = diff_lines(b"a\n", b"a").unwrap();
        assert_eq!((diff.added, diff.removed), (1, 1));
        assert!(diff.eol.right_missing_final_newline);
    }

    #[test]
    fn classifies_text_binary_and_encoding() {
        assert_eq!(classify(b"plain"), TextKind::Utf8);
        assert_eq!(classify(b"\xEF\xBB\xBFbom"), TextKind::Utf8);
        assert_eq!(classify(b"a\0b"), TextKind::Binary);
        assert_eq!(classify(b"caf\xe9"), TextKind::UnsupportedEncoding);
    }

    #[test]
    fn bom_is_hidden_from_display_text() {
        let bytes = b"\xEF\xBB\xBFfn main() {}\n";
        let lines = split_lines(bytes);
        assert_eq!(line_text(bytes, &lines[0], true), "fn main() {}");
        assert!(has_bom(bytes));
    }
}
