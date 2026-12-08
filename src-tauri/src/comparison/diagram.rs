//! The combined architecture diagram of a comparison: the union of both
//! snapshots' declarations, groups, relationships and externals, one node per
//! paired declaration, each with its change state.
//!
//! Matched nodes show B's definition (name, signature, members, group) and
//! keep A's former name and path; declarations, members and relationships
//! present in A only keep A's definition and are marked deleted. Summaries of
//! groups count each node once and total line changes without counting nested
//! source twice. Documentation and relationship evidence are not included:
//! they are read per declaration on demand, which keeps this payload bounded
//! by the size of the model rather than the size of the source.

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::architecture::{ArchitectureComparison, ChangeStatus, EdgeStatus, SymbolChange};
use super::architecture::{ComparisonTotals, SymbolMatchStrategy};
use super::files::LineCounts;
use crate::analysis::architecture::{
    Architecture, Group, GroupKind, ModelSymbol, Provenance, RelationshipKind,
};
use crate::analysis::model::{AnalysisStatus, Member, MemberKind, SymbolKind, Visibility};
use crate::analysis::parse::SourceLanguage;

/// Member rows sent with the diagram; beyond this, unchanged declarations
/// are sent without their rows (`membersOmitted`), which are then read on
/// demand. Changed declarations always keep theirs.
pub const MAX_DIAGRAM_MEMBERS: usize = 200_000;

/// Prefix for the node or edge identifier of something present only in A
/// whose identifier is also used by something else in B.
const BASE_PREFIX: &str = "base:";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct DiagramMember {
    /// The member's identifier within its declaration (B's when present).
    pub id: String,
    pub kind: MemberKind,
    pub name: String,
    pub signature: String,
    pub visibility: Visibility,
    pub is_static: bool,
    pub is_abstract: bool,
    pub status: ChangeStatus,
    #[ts(optional = nullable)]
    pub lines: Option<LineCounts>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct DiagramNode {
    /// Unique in the diagram: B's identifier, or A's for a declaration
    /// present only in A.
    pub id: String,
    #[ts(optional = nullable)]
    pub base: Option<String>,
    #[ts(optional = nullable)]
    pub target: Option<String>,
    pub language: SourceLanguage,
    pub kind: SymbolKind,
    pub name: String,
    pub qualified_name: String,
    pub signature: String,
    pub visibility: Visibility,
    pub stereotypes: Vec<String>,
    pub is_abstract: bool,
    pub type_parameters: Vec<String>,
    /// The diagram group the node is drawn in.
    pub group: String,
    /// The enclosing declaration's node, if any.
    #[ts(optional = nullable)]
    pub parent: Option<String>,
    /// The file of the declaration's first span.
    pub path: String,
    #[ts(optional = nullable)]
    pub former_name: Option<String>,
    #[ts(optional = nullable)]
    pub former_qualified_name: Option<String>,
    #[ts(optional = nullable)]
    pub former_path: Option<String>,
    pub has_documentation: bool,
    pub status: ChangeStatus,
    pub renamed: bool,
    pub moved: bool,
    pub structural: bool,
    pub partial: bool,
    #[ts(optional = nullable)]
    pub strategy: Option<SymbolMatchStrategy>,
    #[ts(optional = nullable)]
    pub similarity: Option<u32>,
    #[ts(optional = nullable)]
    pub lines: Option<LineCounts>,
    pub members_changed: u32,
    pub edges_added: u32,
    pub edges_removed: u32,
    pub members: Vec<DiagramMember>,
    /// The member rows were left out to bound the payload.
    pub members_omitted: bool,
}

/// Distinct nodes inside a group (at any depth) by state, and their line
/// changes without nested source counted twice.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct GroupSummary {
    pub added: u32,
    pub deleted: u32,
    pub modified: u32,
    pub relocated: u32,
    pub unchanged: u32,
    pub unknown: u32,
    /// `None` when some counted change has no line count.
    #[ts(optional = nullable)]
    pub lines: Option<LineCounts>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct DiagramGroup {
    pub id: String,
    pub kind: GroupKind,
    pub label: String,
    #[ts(optional = nullable)]
    pub parent: Option<String>,
    /// The node a module group stands for.
    #[ts(optional = nullable)]
    pub module: Option<String>,
    #[ts(optional = nullable)]
    pub language: Option<SourceLanguage>,
    /// Added or deleted when the group exists on one side only; modified
    /// when anything inside changed.
    pub status: ChangeStatus,
    pub summary: GroupSummary,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct DiagramEdge {
    pub id: String,
    pub kind: RelationshipKind,
    /// Node identifiers; `target` is an external's identifier when
    /// `external` is set.
    pub source: String,
    pub target: String,
    pub external: bool,
    #[ts(optional = nullable)]
    pub label: Option<String>,
    pub provenance: Provenance,
    pub status: EdgeStatus,
    pub evidence_count: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct DiagramExternal {
    pub id: String,
    pub language: SourceLanguage,
    pub library: String,
    pub path: Vec<String>,
    pub standard: bool,
    pub status: ChangeStatus,
}

/// How completely one side's supported files were analyzed.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct AnalysisCoverage {
    pub files: u32,
    pub complete: u32,
    /// Parsed with errors, or stopped.
    pub partial: u32,
    /// Too large, too deep, not UTF-8 or unreadable: not analyzed.
    pub not_analyzed: u32,
    pub diagnostics: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ArchitectureDiagram {
    pub perspective: Perspective,
    pub matching_version: u32,
    pub nodes: Vec<DiagramNode>,
    pub groups: Vec<DiagramGroup>,
    pub edges: Vec<DiagramEdge>,
    pub externals: Vec<DiagramExternal>,
    pub totals: ComparisonTotals,
    pub base_coverage: AnalysisCoverage,
    pub target_coverage: AnalysisCoverage,
    /// Some values are unknown because a work or byte budget was reached.
    pub limited: bool,
    /// Some member rows were left out (see `DiagramNode::members_omitted`).
    pub members_omitted: bool,
}

/// Which snapshot's definitions a diagram shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum Perspective {
    /// The union: B's definitions where both exist, A's for A-only items.
    Combined,
    /// A's declarations, members, relationships and groups only.
    Base,
    /// B's declarations, members, relationships and groups only.
    Target,
}

impl Perspective {
    pub const ALL: [Perspective; 3] = [Self::Combined, Self::Base, Self::Target];

    pub fn index(self) -> usize {
        match self {
            Self::Combined => 0,
            Self::Base => 1,
            Self::Target => 2,
        }
    }

    /// Whether an item present in A (`in_a`) and/or B (`in_b`) is shown.
    fn includes(self, in_a: bool, in_b: bool) -> bool {
        match self {
            Self::Combined => in_a || in_b,
            Self::Base => in_a,
            Self::Target => in_b,
        }
    }
}

/// Builds the diagram of two analyses and their comparison from one
/// perspective. Node, edge and group identifiers are the same in every
/// perspective.
pub fn build_diagram(
    base: &Architecture,
    target: &Architecture,
    comparison: &ArchitectureComparison,
    perspective: Perspective,
) -> ArchitectureDiagram {
    let a_symbols: HashMap<&str, &ModelSymbol> = base
        .symbols
        .iter()
        .map(|s| (s.symbol.id.as_str(), s))
        .collect();
    let b_symbols: HashMap<&str, &ModelSymbol> = target
        .symbols
        .iter()
        .map(|s| (s.symbol.id.as_str(), s))
        .collect();

    // Node identifiers of A's declarations.
    let mut a_node: HashMap<&str, String> = HashMap::new();
    for change in &comparison.symbols {
        if let Some(base_id) = change.base.as_deref() {
            let id = match change.target.as_deref() {
                Some(target_id) => target_id.to_owned(),
                None if b_symbols.contains_key(base_id) => format!("{BASE_PREFIX}{base_id}"),
                None => base_id.to_owned(),
            };
            a_node.insert(base_id, id);
        }
    }

    let groups = Groups::new(base, target, &a_node);
    let sides = Sides {
        base,
        target,
        a_symbols: &a_symbols,
        b_symbols: &b_symbols,
        a_node: &a_node,
        groups: &groups,
        perspective,
    };
    let mut nodes: Vec<DiagramNode> = comparison
        .symbols
        .iter()
        .filter_map(|change| sides.node(change))
        .collect();
    let members_omitted = bound_members(&mut nodes, MAX_DIAGRAM_MEMBERS);

    let b_edge_ids: HashSet<&str> = target.relationships.iter().map(|r| r.id.as_str()).collect();
    let a_edges: HashMap<&str, _> = base
        .relationships
        .iter()
        .map(|r| (r.id.as_str(), r))
        .collect();
    let b_edges: HashMap<&str, _> = target
        .relationships
        .iter()
        .map(|r| (r.id.as_str(), r))
        .collect();
    let a_end = |id: &str| a_node.get(id).cloned().unwrap_or_else(|| id.to_owned());
    let edges = comparison
        .edges
        .iter()
        .filter(|change| perspective.includes(change.base.is_some(), change.target.is_some()))
        .filter_map(|change| {
            // An edge on both sides joins the same nodes either way.
            if let Some(r) = change.target.as_deref().and_then(|id| b_edges.get(id)) {
                return Some(DiagramEdge {
                    id: r.id.clone(),
                    kind: r.kind,
                    source: r.source.clone(),
                    target: r.target.clone(),
                    external: r.external,
                    label: r.label.clone(),
                    provenance: r.provenance,
                    status: change.status,
                    evidence_count: count(r.evidence.len()),
                });
            }
            let r = change.base.as_deref().and_then(|id| a_edges.get(id))?;
            Some(DiagramEdge {
                id: if b_edge_ids.contains(r.id.as_str()) {
                    format!("{BASE_PREFIX}{}", r.id)
                } else {
                    r.id.clone()
                },
                kind: r.kind,
                source: a_end(&r.source),
                target: if r.external {
                    r.target.clone()
                } else {
                    a_end(&r.target)
                },
                external: r.external,
                label: r.label.clone(),
                provenance: r.provenance,
                status: change.status,
                evidence_count: count(r.evidence.len()),
            })
        })
        .collect();

    let a_externals: HashMap<&str, _> = base.externals.iter().map(|e| (e.id.as_str(), e)).collect();
    let b_externals: HashMap<&str, _> = target
        .externals
        .iter()
        .map(|e| (e.id.as_str(), e))
        .collect();
    let externals = comparison
        .externals
        .iter()
        .filter_map(|change| {
            let (in_a, in_b) = (
                a_externals.get(change.id.as_str()),
                b_externals.get(change.id.as_str()),
            );
            if !perspective.includes(in_a.is_some(), in_b.is_some()) {
                return None;
            }
            let e = in_b.or(in_a)?;
            Some(DiagramExternal {
                id: e.id.clone(),
                language: e.language,
                library: e.library.clone(),
                path: e.path.clone(),
                standard: e.standard,
                status: change.status,
            })
        })
        .collect();

    let groups = groups.finish(&nodes, perspective);
    ArchitectureDiagram {
        perspective,
        matching_version: comparison.matching_version,
        nodes,
        groups,
        edges,
        externals,
        totals: comparison.totals.clone(),
        base_coverage: coverage(base),
        target_coverage: coverage(target),
        limited: comparison.limited,
        members_omitted,
    }
}

fn count(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

fn coverage(architecture: &Architecture) -> AnalysisCoverage {
    let mut out = AnalysisCoverage {
        files: count(architecture.files.len()),
        diagnostics: count(architecture.diagnostics.len()),
        ..AnalysisCoverage::default()
    };
    for file in &architecture.files {
        match file.status {
            AnalysisStatus::Complete => out.complete += 1,
            AnalysisStatus::Partial | AnalysisStatus::Stopped => out.partial += 1,
            AnalysisStatus::NotUtf8
            | AnalysisStatus::TooDeep
            | AnalysisStatus::TooLarge
            | AnalysisStatus::Unavailable => out.not_analyzed += 1,
        }
    }
    out
}

/// A group of the diagram with its definition on each side.
struct GroupEntry<'a> {
    id: String,
    a: Option<&'a Group>,
    b: Option<&'a Group>,
}

/// The diagram's groups: B's and A's, with A's identifiers translated
/// through paired modules so that a group on both sides is one group.
struct Groups<'a> {
    /// A group identifier to its diagram identifier.
    a_to_diagram: HashMap<&'a str, String>,
    a_node: &'a HashMap<&'a str, String>,
    entries: Vec<GroupEntry<'a>>,
}

impl<'a> Groups<'a> {
    fn new(
        base: &'a Architecture,
        target: &'a Architecture,
        a_node: &'a HashMap<&'a str, String>,
    ) -> Self {
        let b_by_module: HashMap<&str, &str> = target
            .groups
            .iter()
            .filter_map(|g| g.module.as_deref().map(|m| (m, g.id.as_str())))
            .collect();
        let mut a_to_diagram: HashMap<&'a str, String> = HashMap::new();
        for group in &base.groups {
            let paired_module = group
                .module
                .as_deref()
                .and_then(|m| a_node.get(m))
                .and_then(|node| b_by_module.get(node.as_str()));
            let id = match paired_module {
                Some(id) => (*id).to_owned(),
                None => group.id.clone(),
            };
            a_to_diagram.insert(group.id.as_str(), id);
        }
        let mut entries: Vec<GroupEntry<'a>> = target
            .groups
            .iter()
            .map(|g| GroupEntry {
                id: g.id.clone(),
                a: None,
                b: Some(g),
            })
            .collect();
        let mut index: HashMap<String, usize> = entries
            .iter()
            .enumerate()
            .map(|(i, e)| (e.id.clone(), i))
            .collect();
        for group in &base.groups {
            let id = &a_to_diagram[group.id.as_str()];
            match index.get(id) {
                Some(&i) if entries[i].a.is_none() => entries[i].a = Some(group),
                Some(_) => {}
                None => {
                    index.insert(id.clone(), entries.len());
                    entries.push(GroupEntry {
                        id: id.clone(),
                        a: Some(group),
                        b: None,
                    });
                }
            }
        }
        Self {
            a_to_diagram,
            a_node,
            entries,
        }
    }

    fn of_a(&self, group: &str) -> String {
        self.a_to_diagram
            .get(group)
            .cloned()
            .unwrap_or_else(|| group.to_owned())
    }

    /// The groups the perspective shows, with summaries of the nodes shown.
    fn finish(self, nodes: &[DiagramNode], perspective: Perspective) -> Vec<DiagramGroup> {
        let mut groups: Vec<DiagramGroup> = self
            .entries
            .iter()
            .filter(|e| perspective.includes(e.a.is_some(), e.b.is_some()))
            .map(|e| {
                let use_a = perspective == Perspective::Base || e.b.is_none();
                let status = match (e.a.is_some(), e.b.is_some()) {
                    (true, true) => ChangeStatus::Unchanged,
                    (true, false) => ChangeStatus::Deleted,
                    _ => ChangeStatus::Added,
                };
                match (use_a, e.a, e.b) {
                    (true, Some(g), _) => DiagramGroup {
                        id: e.id.clone(),
                        kind: g.kind,
                        label: g.label.clone(),
                        parent: g.parent.as_deref().map(|p| self.of_a(p)),
                        module: g
                            .module
                            .as_deref()
                            .and_then(|m| self.a_node.get(m).cloned()),
                        language: g.language,
                        status,
                        summary: GroupSummary::default(),
                    },
                    (_, _, Some(g)) | (_, Some(g), None) => DiagramGroup {
                        id: e.id.clone(),
                        kind: g.kind,
                        label: g.label.clone(),
                        parent: g.parent.clone(),
                        module: g.module.clone(),
                        language: g.language,
                        status,
                        summary: GroupSummary::default(),
                    },
                    (_, None, None) => unreachable!("a group exists on some side"),
                }
            })
            .collect();
        summarize(&mut groups, nodes);
        groups.sort_by(|x, y| x.id.cmp(&y.id));
        groups
    }
}

/// Fills in group summaries from the nodes shown and marks groups on both
/// sides with changes inside as modified.
fn summarize(groups: &mut [DiagramGroup], nodes: &[DiagramNode]) {
    let index: HashMap<String, usize> = groups
        .iter()
        .enumerate()
        .map(|(i, g)| (g.id.clone(), i))
        .collect();
    let by_id: HashMap<&str, &DiagramNode> = nodes.iter().map(|n| (n.id.as_str(), n)).collect();
    let mut unknown_lines: HashSet<usize> = HashSet::new();
    let mut lines: Vec<LineCounts> = vec![
        LineCounts {
            added: 0,
            removed: 0
        };
        groups.len()
    ];
    for node in nodes {
        // Lines of a declaration nested in another (non-module) one are
        // already part of its owner's; a module's are its rows'.
        let counts_lines = !matches!(node.kind, SymbolKind::Module | SymbolKind::Namespace)
            && node
                .parent
                .as_deref()
                .and_then(|p| by_id.get(p))
                .is_none_or(|p| matches!(p.kind, SymbolKind::Module | SymbolKind::Namespace));
        let mut current = index.get(&node.group).copied();
        let mut visited = HashSet::new();
        while let Some(i) = current {
            if !visited.insert(i) {
                break;
            }
            let summary = &mut groups[i].summary;
            match node.status {
                ChangeStatus::Added => summary.added += 1,
                ChangeStatus::Deleted => summary.deleted += 1,
                ChangeStatus::Modified => summary.modified += 1,
                ChangeStatus::Relocated => summary.relocated += 1,
                ChangeStatus::Unchanged => summary.unchanged += 1,
                ChangeStatus::Unknown => summary.unknown += 1,
            }
            if counts_lines {
                match node.lines {
                    Some(l) => {
                        lines[i].added = lines[i].added.saturating_add(l.added);
                        lines[i].removed = lines[i].removed.saturating_add(l.removed);
                    }
                    None => {
                        unknown_lines.insert(i);
                    }
                }
            }
            current = groups[i]
                .parent
                .as_deref()
                .and_then(|p| index.get(p))
                .copied();
        }
    }
    for (i, group) in groups.iter_mut().enumerate() {
        group.summary.lines = (!unknown_lines.contains(&i)).then_some(lines[i]);
        let changed = group.summary.added
            + group.summary.deleted
            + group.summary.modified
            + group.summary.relocated
            + group.summary.unknown
            > 0;
        if group.status == ChangeStatus::Unchanged && changed {
            group.status = ChangeStatus::Modified;
        }
    }
}

/// Everything a node needs from both sides.
struct Sides<'s> {
    base: &'s Architecture,
    target: &'s Architecture,
    a_symbols: &'s HashMap<&'s str, &'s ModelSymbol>,
    b_symbols: &'s HashMap<&'s str, &'s ModelSymbol>,
    a_node: &'s HashMap<&'s str, String>,
    groups: &'s Groups<'s>,
    perspective: Perspective,
}

impl Sides<'_> {
    fn node(&self, change: &SymbolChange) -> Option<DiagramNode> {
        let x = change
            .base
            .as_deref()
            .and_then(|id| self.a_symbols.get(id))
            .copied();
        let y = change
            .target
            .as_deref()
            .and_then(|id| self.b_symbols.get(id))
            .copied();
        if !self.perspective.includes(x.is_some(), y.is_some()) {
            return None;
        }
        let path = |architecture: &Architecture, symbol: &ModelSymbol| {
            symbol
                .symbol
                .spans
                .first()
                .and_then(|s| architecture.files.get(s.file as usize))
                .map(|f| f.path.clone())
                .unwrap_or_default()
        };
        let a_id = |id: &str| {
            self.a_node
                .get(id)
                .cloned()
                .unwrap_or_else(|| id.to_owned())
        };
        // A's definition in the base perspective and for A-only nodes.
        let (shown, use_a) = match (x, y) {
            (Some(x), _) if self.perspective == Perspective::Base => (x, true),
            (_, Some(y)) => (y, false),
            (Some(x), None) => (x, true),
            (None, None) => return None,
        };
        let (id, group, parent, shown_path) = if use_a {
            (
                a_id(&shown.symbol.id),
                self.groups.of_a(&shown.group),
                shown.symbol.parent.as_deref().map(a_id),
                path(self.base, shown),
            )
        } else {
            (
                shown.symbol.id.clone(),
                shown.group.clone(),
                shown.symbol.parent.clone(),
                path(self.target, shown),
            )
        };
        // What the declaration was called and where it was, next to B's.
        let former = x.filter(|_| !use_a);
        let former_name = former
            .filter(|x| x.symbol.name != shown.symbol.name)
            .map(|x| x.symbol.name.clone());
        let former_qualified_name = former
            .filter(|x| x.qualified_name != shown.qualified_name)
            .map(|x| x.qualified_name.clone());
        let former_path = former
            .map(|x| path(self.base, x))
            .filter(|p| *p != shown_path);
        Some(DiagramNode {
            id,
            base: change.base.clone(),
            target: change.target.clone(),
            language: shown.symbol.language,
            kind: shown.symbol.kind,
            name: shown.symbol.name.clone(),
            qualified_name: shown.qualified_name.clone(),
            signature: shown.symbol.signature.clone(),
            visibility: shown.symbol.visibility,
            stereotypes: shown.symbol.stereotypes.clone(),
            is_abstract: shown.symbol.is_abstract,
            type_parameters: shown.symbol.type_parameters.clone(),
            group,
            parent,
            path: shown_path,
            former_name,
            former_qualified_name,
            former_path,
            has_documentation: shown.symbol.documentation.is_some(),
            status: change.status,
            renamed: change.renamed,
            moved: change.moved,
            structural: change.structural,
            partial: change.partial,
            strategy: change.strategy,
            similarity: change.similarity,
            lines: change.lines,
            members_changed: count(change.members.len()),
            edges_added: change.edges_added,
            edges_removed: change.edges_removed,
            members: members(change, x, y, self.perspective),
            members_omitted: false,
        })
    }
}

/// The member rows the perspective shows: B's with their changes and A's
/// removed ones (combined), A's (base) or B's (target). A one-sided
/// declaration's members share its status.
fn members(
    change: &SymbolChange,
    x: Option<&ModelSymbol>,
    y: Option<&ModelSymbol>,
    perspective: Perspective,
) -> Vec<DiagramMember> {
    let row = |m: &Member, status: ChangeStatus, lines: Option<LineCounts>| DiagramMember {
        id: m.id.clone(),
        kind: m.kind,
        name: m.name.clone(),
        signature: m.signature.clone(),
        visibility: m.visibility,
        is_static: m.is_static,
        is_abstract: m.is_abstract,
        status,
        lines,
    };
    match (x, y) {
        (Some(x), Some(_)) if perspective == Perspective::Base => {
            let by_base: HashMap<&str, _> = change
                .members
                .iter()
                .filter_map(|c| c.base.as_deref().map(|id| (id, c)))
                .collect();
            x.symbol
                .members
                .iter()
                .map(|m| match by_base.get(m.id.as_str()) {
                    Some(c) => row(m, c.status, c.lines),
                    None => row(m, ChangeStatus::Unchanged, None),
                })
                .collect()
        }
        (Some(x), Some(y)) => {
            let by_target: HashMap<&str, _> = change
                .members
                .iter()
                .filter_map(|c| c.target.as_deref().map(|id| (id, c)))
                .collect();
            let mut out: Vec<DiagramMember> = y
                .symbol
                .members
                .iter()
                .map(|m| match by_target.get(m.id.as_str()) {
                    Some(c) => row(m, c.status, c.lines),
                    None => row(m, ChangeStatus::Unchanged, None),
                })
                .collect();
            if perspective == Perspective::Combined {
                let a_members: HashMap<&str, &Member> = x
                    .symbol
                    .members
                    .iter()
                    .map(|m| (m.id.as_str(), m))
                    .collect();
                for removed in change.members.iter().filter(|c| c.target.is_none()) {
                    if let Some(m) = removed.base.as_deref().and_then(|id| a_members.get(id)) {
                        out.push(row(m, removed.status, removed.lines));
                    }
                }
            }
            out
        }
        (Some(only), None) | (None, Some(only)) => only
            .symbol
            .members
            .iter()
            .map(|m| row(m, change.status, None))
            .collect(),
        (None, None) => Vec::new(),
    }
}

/// Leaves out the member rows of unchanged declarations, largest first,
/// until the total fits. Returns whether any were left out.
fn bound_members(nodes: &mut [DiagramNode], limit: usize) -> bool {
    let mut total: usize = nodes.iter().map(|n| n.members.len()).sum();
    if total <= limit {
        return false;
    }
    let mut candidates: Vec<usize> = (0..nodes.len())
        .filter(|&i| nodes[i].status == ChangeStatus::Unchanged && !nodes[i].members.is_empty())
        .collect();
    candidates.sort_by(|&x, &y| {
        nodes[y]
            .members
            .len()
            .cmp(&nodes[x].members.len())
            .then_with(|| nodes[x].id.cmp(&nodes[y].id))
    });
    for i in candidates {
        if total <= limit {
            break;
        }
        total -= nodes[i].members.len();
        nodes[i].members = Vec::new();
        nodes[i].members_omitted = true;
    }
    true
}

#[cfg(test)]
mod tests;
