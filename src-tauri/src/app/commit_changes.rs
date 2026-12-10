//! What one commit changed in the architecture, for the history panel: the
//! commit compared with its first parent (a root commit with the empty
//! tree), computed only when the interface asks for it.
//!
//! A merge is compared with its first parent only, so its count is the
//! change the merge brought to that line of history, not every change on
//! every merged branch.

use std::collections::HashMap;

use serde::Serialize;
use ts_rs::TS;

use crate::analysis::architecture::{Architecture, ModelSymbol};
use crate::analysis::model::SymbolKind;
use crate::comparison::architecture::{ArchitectureComparison, ChangeStatus};
use crate::comparison::files::LineCounts;
use crate::git::ObjectId;

/// Most changed declarations listed for one commit; `total` counts them all.
pub const LISTED_COMPONENTS: usize = 200;

/// A declaration the commit added, deleted, changed or could not compare.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct CommitComponentDto {
    /// The identifier in the commit, or in the parent for a deleted
    /// declaration.
    pub id: String,
    #[ts(optional = nullable)]
    pub base: Option<String>,
    #[ts(optional = nullable)]
    pub target: Option<String>,
    pub name: String,
    pub qualified_name: String,
    pub kind: SymbolKind,
    pub path: String,
    pub status: ChangeStatus,
    #[ts(optional = nullable)]
    pub lines: Option<LineCounts>,
}

/// The architectural change of one commit against its first parent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct CommitChangesDto {
    pub commit: ObjectId,
    /// The first parent compared with; absent for a root commit, which is
    /// compared with the empty tree.
    #[ts(optional = nullable)]
    pub parent: Option<ObjectId>,
    /// Why the change is unknown, for example a parent missing from a
    /// shallow clone. The counts are then unknown, not zero.
    #[ts(optional = nullable)]
    pub unavailable: Option<String>,
    /// Changed declarations, added and deleted first, at most
    /// [`LISTED_COMPONENTS`].
    pub components: Vec<CommitComponentDto>,
    /// Every changed declaration, listed or not.
    pub total: u32,
    pub added: u32,
    pub deleted: u32,
    /// Modified, renamed or moved.
    pub modified: u32,
    pub unknown: u32,
    /// The comparison stopped at a limit, so the counts may be low.
    pub limited: bool,
}

impl CommitChangesDto {
    /// A commit whose change cannot be computed.
    pub fn unavailable(commit: ObjectId, parent: Option<ObjectId>, reason: &str) -> Self {
        Self {
            commit,
            parent,
            unavailable: Some(reason.to_owned()),
            components: Vec::new(),
            total: 0,
            added: 0,
            deleted: 0,
            modified: 0,
            unknown: 0,
            limited: false,
        }
    }
}

/// Lists and counts the declarations `changes` reports as not unchanged.
pub fn summarize(
    commit: ObjectId,
    parent: Option<ObjectId>,
    base: &Architecture,
    target: &Architecture,
    changes: &ArchitectureComparison,
) -> CommitChangesDto {
    let base_symbols = by_id(base);
    let target_symbols = by_id(target);
    let mut result = CommitChangesDto {
        limited: changes.limited,
        ..CommitChangesDto::unavailable(commit, parent, "")
    };
    result.unavailable = None;
    let mut components = Vec::new();
    for change in &changes.symbols {
        match change.status {
            ChangeStatus::Unchanged => continue,
            ChangeStatus::Added => result.added += 1,
            ChangeStatus::Deleted => result.deleted += 1,
            ChangeStatus::Modified | ChangeStatus::Relocated => result.modified += 1,
            ChangeStatus::Unknown => result.unknown += 1,
        }
        result.total += 1;
        let shown = change
            .target
            .as_deref()
            .and_then(|id| target_symbols.get(id).map(|s| (target, *s)))
            .or_else(|| {
                change
                    .base
                    .as_deref()
                    .and_then(|id| base_symbols.get(id).map(|s| (base, *s)))
            });
        let Some((architecture, symbol)) = shown else {
            continue;
        };
        components.push(CommitComponentDto {
            id: symbol.symbol.id.clone(),
            base: change.base.clone(),
            target: change.target.clone(),
            name: symbol.symbol.name.clone(),
            qualified_name: symbol.qualified_name.clone(),
            kind: symbol.symbol.kind,
            path: symbol
                .symbol
                .spans
                .first()
                .and_then(|s| architecture.files.get(s.file as usize))
                .map(|f| f.path.clone())
                .unwrap_or_default(),
            status: change.status,
            lines: change.lines,
        });
    }
    components.sort_by(|a, b| {
        rank(a.status)
            .cmp(&rank(b.status))
            .then_with(|| a.qualified_name.cmp(&b.qualified_name))
            .then_with(|| a.id.cmp(&b.id))
    });
    components.truncate(LISTED_COMPONENTS);
    result.components = components;
    result
}

fn by_id(architecture: &Architecture) -> HashMap<&str, &ModelSymbol> {
    architecture
        .symbols
        .iter()
        .map(|s| (s.symbol.id.as_str(), s))
        .collect()
}

fn rank(status: ChangeStatus) -> u8 {
    match status {
        ChangeStatus::Added => 0,
        ChangeStatus::Deleted => 1,
        ChangeStatus::Modified => 2,
        ChangeStatus::Relocated => 3,
        ChangeStatus::Unknown => 4,
        ChangeStatus::Unchanged => 5,
    }
}
