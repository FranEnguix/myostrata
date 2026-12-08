//! File-level comparison of two snapshots: pairing by path, rename detection,
//! status and line counts.

use std::collections::{BTreeMap, HashMap};

use serde::Serialize;
use ts_rs::TS;

use crate::diff::{classify, count_changes, split_lines, TextKind};
use crate::git::RepoPath;
use crate::snapshot::content::{ContentStore, Loaded};
use crate::snapshot::{Content, EntryKind, FileEntry, Snapshot, UnavailableReason};

/// Minimum similarity (percent) for a heuristic rename.
pub const RENAME_MIN_SIMILARITY: u32 = 60;
/// Required lead (percentage points) of the best candidate over the runner-up.
pub const RENAME_MIN_MARGIN: u32 = 10;
/// Upper bound on deleted × added candidate pairs scored for renames.
pub const RENAME_MAX_PAIRS: usize = 250_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum FileStatus {
    Added,
    Deleted,
    Modified,
    Unchanged,
    /// Same content at a new path (possibly also modified, see `modified`).
    Moved,
    /// Only the file mode (kind) changed.
    ModeChanged,
    /// Insufficient data to determine the change.
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum MatchStrategy {
    SamePath,
    ExactContent,
    Similarity,
}

/// Line counts for a changed text file; `None` when not measurable.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct LineCounts {
    pub added: u32,
    pub removed: u32,
}

/// Why line counts are not available for a changed file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum CountLimitation {
    Binary,
    UnsupportedEncoding,
    TooLarge,
    TooManyLines,
    Unavailable,
    NotText,
}

#[derive(Debug, Clone)]
pub struct FileChange {
    pub old_path: Option<RepoPath>,
    pub new_path: Option<RepoPath>,
    pub old: Option<FileEntry>,
    pub new: Option<FileEntry>,
    pub status: FileStatus,
    /// Content changed (also set for moved files whose content changed).
    pub modified: bool,
    pub strategy: MatchStrategy,
    /// Similarity percentage for heuristic moves.
    pub similarity: Option<u32>,
    pub counts: Option<LineCounts>,
    pub count_limitation: Option<CountLimitation>,
}

impl FileChange {
    pub fn is_change(&self) -> bool {
        self.status != FileStatus::Unchanged
    }

    pub fn display_path(&self) -> String {
        self.new_path
            .as_ref()
            .or(self.old_path.as_ref())
            .map(RepoPath::display)
            .unwrap_or_default()
    }
}

/// Compares two manifests. Every path of either snapshot appears in exactly one
/// result entry; the order is deterministic (by new path, then old path).
pub async fn compare_files(
    base: &Snapshot,
    target: &Snapshot,
    store: &ContentStore,
) -> Vec<FileChange> {
    let mut changes = Vec::new();
    let mut only_base: BTreeMap<RepoPath, FileEntry> = BTreeMap::new();
    let mut only_target: BTreeMap<RepoPath, FileEntry> = BTreeMap::new();

    for (path, old) in &base.entries {
        match target.entries.get(path) {
            Some(new) => changes.push(same_path_change(path, old, new)),
            None => {
                only_base.insert(path.clone(), old.clone());
            }
        }
    }
    for (path, new) in &target.entries {
        if !base.entries.contains_key(path) {
            only_target.insert(path.clone(), new.clone());
        }
    }

    changes.extend(match_moves(&mut only_base, &mut only_target, store).await);

    for (path, old) in only_base {
        // Absence from an incomplete manifest is not evidence of deletion.
        let status = if target.manifest_complete {
            FileStatus::Deleted
        } else {
            FileStatus::Unknown
        };
        changes.push(FileChange {
            old_path: Some(path),
            new_path: None,
            old: Some(old),
            new: None,
            status,
            modified: false,
            strategy: MatchStrategy::SamePath,
            similarity: None,
            counts: None,
            count_limitation: None,
        });
    }
    for (path, new) in only_target {
        let status = if base.manifest_complete {
            FileStatus::Added
        } else {
            FileStatus::Unknown
        };
        changes.push(FileChange {
            old_path: None,
            new_path: Some(path),
            old: None,
            new: Some(new),
            status,
            modified: false,
            strategy: MatchStrategy::SamePath,
            similarity: None,
            counts: None,
            count_limitation: None,
        });
    }

    for change in &mut changes {
        if change.is_change() {
            fill_counts(change, store).await;
        }
    }
    changes.sort_by(|a, b| {
        let key = |c: &FileChange| {
            (
                c.new_path.clone().or(c.old_path.clone()),
                c.old_path.clone(),
            )
        };
        key(a).cmp(&key(b))
    });
    changes
}

fn same_path_change(path: &RepoPath, old: &FileEntry, new: &FileEntry) -> FileChange {
    let (status, modified) = match (old.content.id(), new.content.id()) {
        (Some(a), Some(b)) if a == b && old.kind == new.kind => (FileStatus::Unchanged, false),
        (Some(a), Some(b)) if a == b => (FileStatus::ModeChanged, false),
        (Some(_), Some(_)) => (FileStatus::Modified, true),
        _ => (FileStatus::Unknown, false),
    };
    FileChange {
        old_path: Some(path.clone()),
        new_path: Some(path.clone()),
        old: Some(old.clone()),
        new: Some(new.clone()),
        status,
        modified,
        strategy: MatchStrategy::SamePath,
        similarity: None,
        counts: None,
        count_limitation: None,
    }
}

fn movable(entry: &FileEntry) -> bool {
    matches!(entry.kind, EntryKind::File | EntryKind::Executable) && entry.content.is_available()
}

/// Detects moves among unpaired paths: unique exact-content matches first,
/// then mutual-best similarity matches with a clear margin.
async fn match_moves(
    only_base: &mut BTreeMap<RepoPath, FileEntry>,
    only_target: &mut BTreeMap<RepoPath, FileEntry>,
    store: &ContentStore,
) -> Vec<FileChange> {
    let mut moves = Vec::new();

    // 1. Exact content, unique on both sides.
    let mut base_by_id: HashMap<String, Vec<RepoPath>> = HashMap::new();
    for (path, entry) in only_base.iter().filter(|(_, e)| movable(e)) {
        if let Some(id) = entry.content.id() {
            base_by_id
                .entry(id.to_string())
                .or_default()
                .push(path.clone());
        }
    }
    let mut target_by_id: HashMap<String, Vec<RepoPath>> = HashMap::new();
    for (path, entry) in only_target.iter().filter(|(_, e)| movable(e)) {
        if let Some(id) = entry.content.id() {
            target_by_id
                .entry(id.to_string())
                .or_default()
                .push(path.clone());
        }
    }
    let mut exact: Vec<(RepoPath, RepoPath)> = base_by_id
        .iter()
        .filter_map(
            |(id, olds)| match (olds.as_slice(), target_by_id.get(id).map(Vec::as_slice)) {
                ([old], Some([new])) => Some((old.clone(), new.clone())),
                _ => None,
            },
        )
        .collect();
    exact.sort();
    for (old_path, new_path) in exact {
        if let (Some(old), Some(new)) = (only_base.remove(&old_path), only_target.remove(&new_path))
        {
            moves.push(moved(
                old_path,
                new_path,
                old,
                new,
                MatchStrategy::ExactContent,
                Some(100),
            ));
        }
    }

    // 2. Similarity among the remaining text files.
    let bases: Vec<(RepoPath, FileEntry)> = only_base
        .iter()
        .filter(|(_, e)| movable(e))
        .map(|(p, e)| (p.clone(), e.clone()))
        .collect();
    let targets: Vec<(RepoPath, FileEntry)> = only_target
        .iter()
        .filter(|(_, e)| movable(e))
        .map(|(p, e)| (p.clone(), e.clone()))
        .collect();
    if bases.is_empty()
        || targets.is_empty()
        || bases.len().saturating_mul(targets.len()) > RENAME_MAX_PAIRS
    {
        return moves;
    }
    let base_profiles = load_profiles(&bases, store).await;
    let target_profiles = load_profiles(&targets, store).await;

    // scores[i][j] = similarity percent
    let mut scores = vec![vec![0_u32; targets.len()]; bases.len()];
    for (i, bp) in base_profiles.iter().enumerate() {
        let Some(bp) = bp else { continue };
        for (j, tp) in target_profiles.iter().enumerate() {
            let Some(tp) = tp else { continue };
            scores[i][j] = similarity(bp, tp);
        }
    }
    let best_with_margin = |values: Vec<u32>| -> Option<usize> {
        let mut order: Vec<usize> = (0..values.len()).collect();
        order.sort_by(|&a, &b| values[b].cmp(&values[a]).then(a.cmp(&b)));
        let best = *order.first()?;
        let runner_up = order.get(1).map_or(0, |&i| values[i]);
        (values[best] >= RENAME_MIN_SIMILARITY && values[best] >= runner_up + RENAME_MIN_MARGIN)
            .then_some(best)
    };
    let mut accepted = Vec::new();
    for i in 0..bases.len() {
        let Some(j) = best_with_margin(scores[i].clone()) else {
            continue;
        };
        let column: Vec<u32> = scores.iter().map(|row| row[j]).collect();
        if best_with_margin(column) == Some(i) {
            accepted.push((i, j, scores[i][j]));
        }
    }
    for (i, j, score) in accepted {
        let (old_path, _) = &bases[i];
        let (new_path, _) = &targets[j];
        if let (Some(old), Some(new)) = (only_base.remove(old_path), only_target.remove(new_path)) {
            moves.push(moved(
                old_path.clone(),
                new_path.clone(),
                old,
                new,
                MatchStrategy::Similarity,
                Some(score),
            ));
        }
    }
    moves
}

fn moved(
    old_path: RepoPath,
    new_path: RepoPath,
    old: FileEntry,
    new: FileEntry,
    strategy: MatchStrategy,
    similarity: Option<u32>,
) -> FileChange {
    let modified = old.content.id() != new.content.id();
    FileChange {
        old_path: Some(old_path),
        new_path: Some(new_path),
        old: Some(old),
        new: Some(new),
        status: FileStatus::Moved,
        modified,
        strategy,
        similarity,
        counts: None,
        count_limitation: None,
    }
}

/// Line multiset of a text file, weighted by byte length (Git-style
/// "copied bytes" similarity).
struct Profile {
    lines: HashMap<Vec<u8>, u32>,
    total_bytes: u64,
}

async fn load_profiles(
    entries: &[(RepoPath, FileEntry)],
    store: &ContentStore,
) -> Vec<Option<Profile>> {
    let mut profiles = Vec::with_capacity(entries.len());
    for (_, entry) in entries {
        let profile = match store.load(&entry.content).await {
            Ok(Loaded::Bytes(bytes)) if classify(&bytes) == TextKind::Utf8 => {
                let mut lines: HashMap<Vec<u8>, u32> = HashMap::new();
                for line in split_lines(&bytes) {
                    *lines
                        .entry(bytes[line.start..line.end].to_vec())
                        .or_default() += 1;
                }
                Some(Profile {
                    lines,
                    total_bytes: bytes.len() as u64,
                })
            }
            _ => None,
        };
        profiles.push(profile);
    }
    profiles
}

/// Percentage of bytes in common lines relative to the larger file.
fn similarity(a: &Profile, b: &Profile) -> u32 {
    let larger = a.total_bytes.max(b.total_bytes);
    if larger == 0 {
        return 0;
    }
    // Cheap bound: sizes too different cannot reach the threshold.
    if a.total_bytes.min(b.total_bytes) * 100 < larger * u64::from(RENAME_MIN_SIMILARITY) {
        return 0;
    }
    let (small, big) = if a.lines.len() <= b.lines.len() {
        (a, b)
    } else {
        (b, a)
    };
    let mut common: u64 = 0;
    for (line, count) in &small.lines {
        if let Some(other) = big.lines.get(line) {
            common += (line.len() as u64 + 1) * u64::from((*count).min(*other));
        }
    }
    u32::try_from((common * 100 / larger).min(100)).unwrap_or(100)
}

async fn fill_counts(change: &mut FileChange, store: &ContentStore) {
    let text_kind = |entry: &Option<FileEntry>| {
        entry.as_ref().is_none_or(|e| {
            matches!(
                e.kind,
                EntryKind::File | EntryKind::Executable | EntryKind::Symlink
            )
        })
    };
    if !text_kind(&change.old) || !text_kind(&change.new) {
        change.count_limitation = Some(CountLimitation::NotText);
        return;
    }
    let old = load_side(change.old.as_ref(), store).await;
    let new = load_side(change.new.as_ref(), store).await;
    let (old, new) = match (old, new) {
        (Ok(old), Ok(new)) => (old, new),
        (Err(limitation), _) | (_, Err(limitation)) => {
            change.count_limitation = Some(limitation);
            return;
        }
    };
    for bytes in [&old, &new] {
        match classify(bytes) {
            TextKind::Utf8 => {}
            TextKind::Binary => {
                change.count_limitation = Some(CountLimitation::Binary);
                return;
            }
            TextKind::UnsupportedEncoding => {
                change.count_limitation = Some(CountLimitation::UnsupportedEncoding);
                return;
            }
        }
    }
    match count_changes(&old, &new) {
        Ok((added, removed)) => change.counts = Some(LineCounts { added, removed }),
        Err(_) => change.count_limitation = Some(CountLimitation::TooManyLines),
    }
}

/// Bytes of one side; an absent side is empty.
async fn load_side(
    entry: Option<&FileEntry>,
    store: &ContentStore,
) -> Result<std::sync::Arc<[u8]>, CountLimitation> {
    let Some(entry) = entry else {
        return Ok(std::sync::Arc::from(&b""[..]));
    };
    if let Content::Gitlink { .. } = entry.content {
        return Err(CountLimitation::NotText);
    }
    match store.load(&entry.content).await {
        Ok(Loaded::Bytes(bytes)) => Ok(bytes),
        Ok(Loaded::Unavailable(UnavailableReason::TooLarge)) => Err(CountLimitation::TooLarge),
        _ => Err(CountLimitation::Unavailable),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile(text: &str) -> Profile {
        let mut lines: HashMap<Vec<u8>, u32> = HashMap::new();
        for line in text.lines() {
            *lines.entry(line.as_bytes().to_vec()).or_default() += 1;
        }
        Profile {
            lines,
            total_bytes: text.len() as u64,
        }
    }

    #[test]
    fn similarity_of_identical_and_disjoint_files() {
        let a = profile("one\ntwo\nthree\n");
        assert_eq!(similarity(&a, &profile("one\ntwo\nthree\n")), 100);
        assert_eq!(similarity(&a, &profile("uno\ndos\ntres\n")), 0);
    }

    #[test]
    fn similarity_drops_with_edits() {
        let a = profile("alpha line\nbeta line\ngamma line\ndelta line\n");
        let b = profile("alpha line\nbeta line\ngamma line\nDELTA LINE\n");
        let score = similarity(&a, &b);
        assert!((70..=80).contains(&score), "{score}");
    }
}
