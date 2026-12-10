//! Comparing two snapshots: files now, symbols and relationships on top.

pub mod architecture;
pub mod diagram;
pub mod files;
#[cfg(test)]
mod golden;
#[cfg(test)]
mod testing;
pub mod tokens;

use std::sync::Arc;

use serde::Serialize;
use tokio::sync::OnceCell;
use tokio_util::sync::CancellationToken;
use ts_rs::TS;

use crate::analysis::snapshot::SnapshotAnalysis;
use crate::git::ObjectId;
use crate::revisions::{EffectivePair, Endpoint, Selection};
use crate::snapshot::Snapshot;
use architecture::ArchitectureComparison;
use diagram::ArchitectureDiagram;
use files::FileChange;

/// Human-readable identity of a resolved endpoint, frozen with its comparison.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct EndpointLabel {
    pub endpoint: Endpoint,
    /// `main`, `origin/main`, `v1.0`, `HEAD`, `Staging area`, `Working tree`, or a short hash.
    pub title: String,
    #[ts(optional = nullable)]
    pub commit: Option<ObjectId>,
    /// HEAD of an unborn branch (compared as the empty tree).
    pub unborn: bool,
    /// When the snapshot was captured (milliseconds since the Unix epoch).
    #[ts(type = "number")]
    pub captured_at_ms: i64,
}

/// One coherent, immutable comparison generation.
#[derive(Debug)]
pub struct Comparison {
    pub id: u32,
    pub selection: Selection,
    pub effective: EffectivePair,
    pub base_label: EndpointLabel,
    pub target_label: EndpointLabel,
    pub base: Arc<Snapshot>,
    pub target: Arc<Snapshot>,
    pub files: Vec<FileChange>,
    pub created_at_ms: i64,
    /// Cancelled when the generation is superseded or its owner goes away;
    /// stops work derived from it, such as its architecture.
    pub cancel: CancellationToken,
    /// Both analyses and their symbol comparison, computed once on first
    /// request.
    pub architecture: OnceCell<Arc<ComparedArchitecture>>,
    /// The diagram for each perspective (`Perspective::index`), built once.
    pub diagrams: [OnceCell<Arc<ArchitectureDiagram>>; 3],
}

/// Both snapshots' analyses and their symbol-level comparison.
#[derive(Debug)]
pub struct ComparedArchitecture {
    pub base: Arc<SnapshotAnalysis>,
    pub target: Arc<SnapshotAnalysis>,
    pub changes: ArchitectureComparison,
}
