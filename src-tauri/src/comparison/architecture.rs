//! Symbol, member and relationship comparison of two snapshot architectures.
//!
//! Symbols are paired one-to-one, deterministically, in priority order:
//!
//! 1. **Identity**: the same deterministic identifier (same file, owner,
//!    kind, name and occurrence). Repeated declarations whose signatures
//!    differ wait for a later stage rather than pairing by position.
//! 2. **Relocation and name**: identifiers translated through matched owners
//!    and detected file renames; then a unique qualified name; then a unique
//!    kind and name under the same owner; then a unique kind and name in the
//!    whole snapshot. Neither side may have a competing candidate.
//! 3. **Structure**: a unique, informative exact fingerprint (tokens without
//!    comments, own name normalized), else token similarity
//!    `2 * LCS / (len a + len b)` of at least 0.85 between mutual best
//!    candidates with a 0.10 lead on both sides, at least 20 meaningful
//!    tokens each and a shared non-trivial identifier. Candidates are local
//!    (same or renamed file, same directory, same owner) and bounded.
//! 4. Anything left is added or deleted, unless the other side's file could
//!    not be fully analyzed, in which case it is unknown.
//!
//! Declarations inside one matched by structure are then matched through it.
//! Relationships are compared through the symbol pairing by kind, endpoints
//! and label; evidence positions never make an edge change. A paired
//! declaration is modified when its source differs by more than its own and
//! its owners' renames, or when its members or incident relationships
//! changed; a rename or move alone makes it relocated.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use serde::Serialize;
use tokio_util::sync::CancellationToken;
use ts_rs::TS;

use super::files::{FileChange, FileStatus, LineCounts};
use super::tokens::{similarity, Fingerprint, Interner, MAX_SIMILARITY_TOKENS};
use crate::analysis::architecture::{Architecture, ModelSymbol, RelationshipKind};
use crate::analysis::model::{
    AnalysisStatus, Completeness, Member, MemberKind, SourceSpan, SymbolKind,
};
use crate::analysis::parse::SourceLanguage;
use crate::analysis::snapshot::SnapshotAnalysis;
use crate::diff::count_changes;
use crate::error::{AppError, AppResult};
use crate::git::ObjectId;
use crate::snapshot::content::{ContentStore, Loaded};
use crate::snapshot::{FileEntry, Snapshot};

/// Changes whenever pairing or status rules change.
pub const MATCHING_VERSION: u32 = 1;

const MIN_TOKENS: usize = 20;
const MIN_SIMILARITY: f64 = 0.85;
const MIN_GAP: f64 = 0.10;
const MAX_CANDIDATES: usize = 64;
/// Comparison-table cells spent on token similarity per comparison.
const SIMILARITY_BUDGET: u64 = 200_000_000;
/// Bytes of changed files loaded for symbol comparison.
const BYTES_BUDGET: u64 = 256 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum ChangeStatus {
    Added,
    Deleted,
    Modified,
    Unchanged,
    /// Matched and otherwise unchanged, but renamed or moved: the change is
    /// the declaration's name or place only.
    Relocated,
    /// Not enough information to decide (an unanalyzable counterpart file,
    /// unavailable content).
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum SymbolMatchStrategy {
    Identity,
    /// Translated through a matched owner or a renamed file.
    Relocation,
    QualifiedName,
    Name,
    Fingerprint,
    Similarity,
}

impl SymbolMatchStrategy {
    /// Heuristic matches are labelled as inferred in the interface.
    pub fn inferred(self) -> bool {
        matches!(self, Self::Name | Self::Fingerprint | Self::Similarity)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct MemberChange {
    #[ts(optional = nullable)]
    pub base: Option<String>,
    #[ts(optional = nullable)]
    pub target: Option<String>,
    pub status: ChangeStatus,
    #[ts(optional = nullable)]
    pub lines: Option<LineCounts>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct SymbolChange {
    /// The symbol in A, if any.
    #[ts(optional = nullable)]
    pub base: Option<String>,
    /// The symbol in B, if any.
    #[ts(optional = nullable)]
    pub target: Option<String>,
    pub status: ChangeStatus,
    /// The declaration's own name changed.
    pub renamed: bool,
    /// The source file or the owning module changed.
    pub moved: bool,
    /// Modified only through members or relationships; the declaration's
    /// own source bytes are identical.
    pub structural: bool,
    /// Either side was parsed with errors.
    pub partial: bool,
    #[ts(optional = nullable)]
    pub strategy: Option<SymbolMatchStrategy>,
    /// Token similarity in percent, for structural matches.
    #[ts(optional = nullable)]
    pub similarity: Option<u32>,
    #[ts(optional = nullable)]
    pub lines: Option<LineCounts>,
    /// Members that are not unchanged.
    pub members: Vec<MemberChange>,
    /// Added and removed relationships touching the symbol.
    pub edges_added: u32,
    pub edges_removed: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum EdgeStatus {
    Added,
    Removed,
    Unchanged,
    /// Present on one side only, where the other side's source could not be
    /// fully analyzed.
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct EdgeChange {
    /// The relationship in A, if any.
    #[ts(optional = nullable)]
    pub base: Option<String>,
    /// The relationship in B, if any.
    #[ts(optional = nullable)]
    pub target: Option<String>,
    pub status: EdgeStatus,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ExternalChange {
    pub id: String,
    pub status: ChangeStatus,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ComparisonTotals {
    pub added: u32,
    pub deleted: u32,
    pub modified: u32,
    pub unchanged: u32,
    pub relocated: u32,
    pub unknown: u32,
    pub renamed: u32,
    pub moved: u32,
    pub members_changed: u32,
    pub edges_added: u32,
    pub edges_removed: u32,
    pub edges_unknown: u32,
}

/// The symbol-level comparison of two snapshots.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ArchitectureComparison {
    pub matching_version: u32,
    pub symbols: Vec<SymbolChange>,
    pub edges: Vec<EdgeChange>,
    pub externals: Vec<ExternalChange>,
    pub totals: ComparisonTotals,
    /// A byte or work budget was reached: some line counts or structural
    /// matches are missing, and those values are unknown, not zero.
    pub limited: bool,
}

/// One side of a comparison.
pub struct Side<'a> {
    pub architecture: &'a Architecture,
    /// Content identity of each analyzed file, by file number.
    pub content: Vec<Option<ObjectId>>,
    /// Bytes of the files whose content differs from the other side.
    pub bytes: HashMap<u32, Arc<[u8]>>,
    /// False if paths may be missing from the snapshot's manifest.
    pub manifest_complete: bool,
}

/// Compares the architectures of two snapshots, loading the bytes of the
/// files that changed.
pub async fn compare_snapshots(
    base: (&Snapshot, Arc<SnapshotAnalysis>),
    target: (&Snapshot, Arc<SnapshotAnalysis>),
    files: &[FileChange],
    store: &ContentStore,
    cancel: &CancellationToken,
) -> AppResult<ArchitectureComparison> {
    let mut changed_base = HashSet::new();
    let mut changed_target = HashSet::new();
    let mut renames = Vec::new();
    for change in files.iter().filter(|c| c.status != FileStatus::Unchanged) {
        if let Some(path) = &change.old_path {
            changed_base.insert(path.display());
        }
        if let Some(path) = &change.new_path {
            changed_target.insert(path.display());
        }
        if let (FileStatus::Moved, Some(old), Some(new)) =
            (change.status, &change.old_path, &change.new_path)
        {
            renames.push((old.display(), new.display()));
        }
    }
    let mut budget = BYTES_BUDGET;
    let mut limited = false;
    let (base_content, base_bytes) = side_data(
        base.0,
        &base.1.architecture,
        &changed_base,
        store,
        cancel,
        &mut budget,
        &mut limited,
    )
    .await?;
    let (target_content, target_bytes) = side_data(
        target.0,
        &target.1.architecture,
        &changed_target,
        store,
        cancel,
        &mut budget,
        &mut limited,
    )
    .await?;
    let (base_manifest, target_manifest) = (base.0.manifest_complete, target.0.manifest_complete);
    let (base_analysis, target_analysis) = (base.1, target.1);
    let mut comparison = tokio::task::spawn_blocking(move || {
        let base = Side {
            architecture: &base_analysis.architecture,
            content: base_content,
            bytes: base_bytes,
            manifest_complete: base_manifest,
        };
        let target = Side {
            architecture: &target_analysis.architecture,
            content: target_content,
            bytes: target_bytes,
            manifest_complete: target_manifest,
        };
        compare(&base, &target, &renames)
    })
    .await
    .map_err(|_| AppError::internal("The symbol comparison stopped unexpectedly."))?;
    comparison.limited |= limited;
    if cancel.is_cancelled() {
        return Err(AppError::cancelled());
    }
    Ok(comparison)
}

async fn side_data(
    snapshot: &Snapshot,
    architecture: &Architecture,
    changed: &HashSet<String>,
    store: &ContentStore,
    cancel: &CancellationToken,
    budget: &mut u64,
    limited: &mut bool,
) -> AppResult<(Vec<Option<ObjectId>>, HashMap<u32, Arc<[u8]>>)> {
    // Analyzed paths are the manifest's display paths.
    let wanted: HashSet<&str> = architecture.files.iter().map(|f| f.path.as_str()).collect();
    let entries: HashMap<String, &FileEntry> = snapshot
        .entries
        .iter()
        .map(|(path, entry)| (path.display(), entry))
        .filter(|(path, _)| wanted.contains(path.as_str()))
        .collect();
    let mut content = Vec::with_capacity(architecture.files.len());
    let mut bytes = HashMap::new();
    for (index, file) in architecture.files.iter().enumerate() {
        let entry = entries.get(&file.path).copied();
        content.push(entry.and_then(|e| e.content.id().cloned()));
        let Some(entry) = entry else { continue };
        if !changed.contains(&file.path) {
            continue;
        }
        if cancel.is_cancelled() {
            return Err(AppError::cancelled());
        }
        if let Loaded::Bytes(loaded) = store.load(&entry.content).await? {
            let size = loaded.len() as u64;
            if size > *budget {
                *limited = true;
                continue;
            }
            *budget -= size;
            bytes.insert(u32::try_from(index).unwrap_or(u32::MAX), loaded);
        }
    }
    Ok((content, bytes))
}

/// Compares two architectures. `renames` pairs file paths detected as moved.
pub fn compare(
    base: &Side<'_>,
    target: &Side<'_>,
    renames: &[(String, String)],
) -> ArchitectureComparison {
    let mut matcher = Matcher::new(base, target, renames);
    matcher.identity();
    matcher.relocation();
    matcher.qualified_names();
    matcher.owner_names();
    matcher.global_names();
    matcher.structure();
    // Declarations inside those matched by structure follow their owners.
    matcher.relocation();
    matcher.owner_names();
    matcher.finish()
}

/// Language families compare across `.js` and `.ts`.
fn family(language: SourceLanguage) -> u8 {
    match language {
        SourceLanguage::Rust => 0,
        SourceLanguage::Python => 1,
        SourceLanguage::JavaScript | SourceLanguage::TypeScript => 2,
    }
}

/// Modules and namespaces are compared by their rows (free functions and
/// values directly inside them) and relationships, not by every byte they
/// enclose: their nested declarations are components of their own.
fn is_container(kind: SymbolKind) -> bool {
    matches!(kind, SymbolKind::Module | SymbolKind::Namespace)
}

fn is_row(kind: SymbolKind) -> bool {
    matches!(
        kind,
        SymbolKind::Function | SymbolKind::Constant | SymbolKind::Static | SymbolKind::Variable
    )
}

/// The identifier's own segment, after its owner's (`fn:f~2` in `a#mod:m/fn:f~2`).
fn own_segment(id: &str) -> &str {
    let chain = id.split_once('#').map_or(id, |(_, chain)| chain);
    chain.rsplit_once('/').map_or(chain, |(_, last)| last)
}

/// Ancestor identifiers, innermost first, ending with the file module.
fn ancestors(id: &str) -> Vec<&str> {
    let Some(hash) = id.find('#') else {
        return Vec::new();
    };
    let chain = &id[hash + 1..];
    let mut out: Vec<&str> = chain
        .match_indices('/')
        .map(|(index, _)| &id[..hash + 1 + index])
        .collect();
    out.reverse();
    if !chain.is_empty() {
        out.push(&id[..=hash]);
    }
    out
}

fn directory(path: &str) -> &str {
    path.rfind('/').map_or("", |index| &path[..index])
}

/// Per-side lookups built once.
struct Index<'a> {
    by_id: HashMap<&'a str, usize>,
    file_status: HashMap<&'a str, AnalysisStatus>,
    module_of_path: HashMap<&'a str, &'a str>,
}

impl<'a> Index<'a> {
    fn new(side: &Side<'a>) -> Self {
        let architecture = side.architecture;
        Self {
            by_id: architecture
                .symbols
                .iter()
                .enumerate()
                .map(|(i, s)| (s.symbol.id.as_str(), i))
                .collect(),
            file_status: architecture
                .files
                .iter()
                .map(|f| (f.path.as_str(), f.status))
                .collect(),
            module_of_path: architecture
                .files
                .iter()
                .map(|f| (f.path.as_str(), f.module.as_str()))
                .collect(),
        }
    }

    /// Whether a file's declarations were all analyzed.
    fn reliable(&self, path: &str) -> bool {
        self.file_status.get(path) == Some(&AnalysisStatus::Complete)
    }
}

struct Matcher<'s, 'a> {
    base: &'s Side<'a>,
    target: &'s Side<'a>,
    a: &'a [ModelSymbol],
    b: &'a [ModelSymbol],
    a_index: Index<'a>,
    b_index: Index<'a>,
    /// A path to B path for files present on both sides or renamed.
    file_map: HashMap<&'a str, &'a str>,
    a_match: Vec<Option<(usize, SymbolMatchStrategy, Option<u32>)>>,
    b_matched: Vec<bool>,
    limited: bool,
}

impl<'s, 'a> Matcher<'s, 'a>
where
    'a: 's,
{
    fn new(base: &'s Side<'a>, target: &'s Side<'a>, renames: &'s [(String, String)]) -> Self {
        let a = base.architecture.symbols.as_slice();
        let b = target.architecture.symbols.as_slice();
        let a_index = Index::new(base);
        let b_index = Index::new(target);
        let mut file_map: HashMap<&'a str, &'a str> = base
            .architecture
            .files
            .iter()
            .filter(|f| b_index.file_status.contains_key(f.path.as_str()))
            .map(|f| (f.path.as_str(), f.path.as_str()))
            .collect();
        for (old, new) in renames {
            // Use the paths as the architectures hold them.
            let old = base.architecture.files.iter().find(|f| &f.path == old);
            let new = target.architecture.files.iter().find(|f| &f.path == new);
            if let (Some(old), Some(new)) = (old, new) {
                file_map.insert(old.path.as_str(), new.path.as_str());
            }
        }
        Self {
            base,
            target,
            a,
            b,
            a_index,
            b_index,
            file_map,
            a_match: vec![None; a.len()],
            b_matched: vec![false; b.len()],
            limited: false,
        }
    }

    fn pair(&mut self, a: usize, b: usize, strategy: SymbolMatchStrategy, similarity: Option<u32>) {
        self.a_match[a] = Some((b, strategy, similarity));
        self.b_matched[b] = true;
    }

    fn compatible(&self, a: usize, b: usize) -> bool {
        let (x, y) = (&self.a[a].symbol, &self.b[b].symbol);
        x.kind == y.kind && family(x.language) == family(y.language)
    }

    /// The B identifier an A symbol's parent was paired with.
    fn mapped_parent(&self, a: usize) -> Option<&'a str> {
        let parent = self.a[a].symbol.parent.as_deref()?;
        let index = *self.a_index.by_id.get(parent)?;
        self.a_match[index].map(|(j, _, _)| self.b[j].symbol.id.as_str())
    }

    fn identity(&mut self) {
        for i in 0..self.a.len() {
            let symbol = &self.a[i].symbol;
            let Some(&j) = self.b_index.by_id.get(symbol.id.as_str()) else {
                continue;
            };
            if self.b_matched[j] || !self.compatible(i, j) {
                continue;
            }
            if self.repeated(&symbol.id) && symbol.signature != self.b[j].symbol.signature {
                continue;
            }
            self.pair(i, j, SymbolMatchStrategy::Identity, None);
        }
    }

    /// Whether a declaration shares its kind and name with a sibling on
    /// either side: occurrence numbers are positional, so such identifiers
    /// are trusted only together with an unchanged signature.
    fn repeated(&self, id: &str) -> bool {
        if own_segment(id).contains('~') {
            return true;
        }
        let second = format!("{id}~2");
        self.a_index.by_id.contains_key(second.as_str())
            || self.b_index.by_id.contains_key(second.as_str())
    }

    /// Identifiers translated through renamed files and relocated owners,
    /// outer declarations first so that their children follow them.
    fn relocation(&mut self) {
        let mut prefixes: HashMap<String, String> = HashMap::new();
        for (old, new) in &self.file_map {
            if old == new {
                continue;
            }
            let from = self.a_index.module_of_path.get(old).copied().unwrap_or("");
            let to = self.b_index.module_of_path.get(new).copied().unwrap_or("");
            if !from.is_empty() && !to.is_empty() {
                prefixes.insert(from.to_owned(), to.to_owned());
            }
        }
        let mut order: Vec<usize> = (0..self.a.len()).collect();
        order.sort_by_key(|&i| (ancestors(&self.a[i].symbol.id).len(), i));
        for i in order {
            let id = self.a[i].symbol.id.as_str();
            if let Some((j, _, _)) = self.a_match[i] {
                let other = &self.b[j].symbol.id;
                if other != id {
                    prefixes.insert(id.to_owned(), other.clone());
                }
                continue;
            }
            let translated = std::iter::once(id).chain(ancestors(id)).find_map(|prefix| {
                prefixes
                    .get(prefix)
                    .map(|to| format!("{to}{}", &id[prefix.len()..]))
            });
            let Some(translated) = translated else {
                continue;
            };
            let Some(&j) = self.b_index.by_id.get(translated.as_str()) else {
                continue;
            };
            if !self.b_matched[j] && self.compatible(i, j) {
                self.pair(i, j, SymbolMatchStrategy::Relocation, None);
                prefixes.insert(id.to_owned(), translated);
            }
        }
    }

    /// Pairs symbols whose key is unique among the unmatched on both sides.
    fn unique_by<K: std::hash::Hash + Eq>(
        &mut self,
        strategy: SymbolMatchStrategy,
        key_a: impl Fn(&Self, usize) -> Option<K>,
        key_b: impl Fn(&Self, usize) -> Option<K>,
    ) {
        let mut a_keys: HashMap<K, Vec<usize>> = HashMap::new();
        for i in (0..self.a.len()).filter(|&i| self.a_match[i].is_none()) {
            if let Some(key) = key_a(self, i) {
                a_keys.entry(key).or_default().push(i);
            }
        }
        let mut b_keys: HashMap<K, Vec<usize>> = HashMap::new();
        for j in (0..self.b.len()).filter(|&j| !self.b_matched[j]) {
            if let Some(key) = key_b(self, j) {
                b_keys.entry(key).or_default().push(j);
            }
        }
        let mut pairs: Vec<(usize, usize)> = a_keys
            .iter()
            .filter_map(
                |(key, xs)| match (xs.as_slice(), b_keys.get(key).map(Vec::as_slice)) {
                    ([x], Some([y])) => Some((*x, *y)),
                    _ => None,
                },
            )
            .collect();
        pairs.sort_unstable();
        for (i, j) in pairs {
            if self.compatible(i, j) {
                self.pair(i, j, strategy, None);
            }
        }
    }

    /// A unique qualified name; repeated declarations (overloads) first
    /// pair by qualified name and an unchanged signature.
    fn qualified_names(&mut self) {
        let key = |s: &ModelSymbol| {
            (
                family(s.symbol.language),
                s.symbol.kind,
                s.qualified_name.clone(),
            )
        };
        self.unique_by(
            SymbolMatchStrategy::QualifiedName,
            |m, i| Some((key(&m.a[i]), m.a[i].symbol.signature.clone())),
            |m, j| Some((key(&m.b[j]), m.b[j].symbol.signature.clone())),
        );
        self.unique_by(
            SymbolMatchStrategy::QualifiedName,
            |m, i| Some(key(&m.a[i])),
            |m, j| Some(key(&m.b[j])),
        );
    }

    fn name_key(s: &ModelSymbol) -> (u8, SymbolKind, String) {
        (
            family(s.symbol.language),
            s.symbol.kind,
            s.symbol.name.clone(),
        )
    }

    /// A unique kind and name under the same (paired) owner.
    fn owner_names(&mut self) {
        let key = Self::name_key;
        self.unique_by(
            SymbolMatchStrategy::Name,
            |m, i| {
                m.mapped_parent(i)
                    .map(|owner| (key(&m.a[i]), owner.to_owned()))
            },
            |m, j| {
                m.b[j]
                    .symbol
                    .parent
                    .clone()
                    .map(|owner| (key(&m.b[j]), owner))
            },
        );
    }

    /// A unique kind and name in the whole snapshot.
    fn global_names(&mut self) {
        let key = Self::name_key;
        self.unique_by(
            SymbolMatchStrategy::Name,
            |m, i| Some(key(&m.a[i])),
            |m, j| Some(key(&m.b[j])),
        );
    }

    fn structure(&mut self) {
        let mut interner = Interner::default();
        let fingerprint = |side: &Side<'_>,
                           symbol: &ModelSymbol,
                           interner: &mut Interner|
         -> Option<Fingerprint> {
            if symbol.symbol.completeness != Completeness::Complete
                || is_container(symbol.symbol.kind)
            {
                return None;
            }
            let text = span_text(side, &symbol.symbol.spans)?;
            let print = interner.fingerprint(&text, symbol.symbol.language, &symbol.symbol.name);
            (print.meaningful >= MIN_TOKENS && !print.anchors.is_empty()).then_some(print)
        };
        let a_prints: Vec<(usize, Fingerprint)> = (0..self.a.len())
            .filter(|&i| self.a_match[i].is_none())
            .filter_map(|i| fingerprint(self.base, &self.a[i], &mut interner).map(|p| (i, p)))
            .collect();
        let b_prints: Vec<(usize, Fingerprint)> = (0..self.b.len())
            .filter(|&j| !self.b_matched[j])
            .filter_map(|j| fingerprint(self.target, &self.b[j], &mut interner).map(|p| (j, p)))
            .collect();

        // Exact fingerprints, unique on both sides.
        type ExactKey<'k> = (u8, SymbolKind, &'k [u32]);
        let mut exact_a: HashMap<ExactKey<'_>, Vec<usize>> = HashMap::new();
        for (i, print) in &a_prints {
            let s = &self.a[*i].symbol;
            exact_a
                .entry((family(s.language), s.kind, &print.tokens))
                .or_default()
                .push(*i);
        }
        let mut exact_b: HashMap<ExactKey<'_>, Vec<usize>> = HashMap::new();
        for (j, print) in &b_prints {
            let s = &self.b[*j].symbol;
            exact_b
                .entry((family(s.language), s.kind, &print.tokens))
                .or_default()
                .push(*j);
        }
        let mut exact: Vec<(usize, usize)> = exact_a
            .iter()
            .filter_map(
                |(key, xs)| match (xs.as_slice(), exact_b.get(key).map(Vec::as_slice)) {
                    ([x], Some([y])) => Some((*x, *y)),
                    _ => None,
                },
            )
            .collect();
        exact.sort_unstable();
        for (i, j) in exact {
            self.pair(i, j, SymbolMatchStrategy::Fingerprint, Some(100));
        }

        // Similarity among local candidates.
        // Open B symbols by directory and by owner: the only places a local
        // candidate can be.
        let b_open: HashMap<usize, &Fingerprint> = b_prints
            .iter()
            .filter(|(j, p)| !self.b_matched[*j] && p.tokens.len() <= MAX_SIMILARITY_TOKENS)
            .map(|(j, p)| (*j, p))
            .collect();
        let mut by_directory: HashMap<&str, Vec<usize>> = HashMap::new();
        let mut by_owner: HashMap<&str, Vec<usize>> = HashMap::new();
        for &j in b_open.keys() {
            if let Some(path) = primary_path(self.target, &self.b[j]) {
                by_directory.entry(directory(path)).or_default().push(j);
            }
            if let Some(parent) = self.b[j].symbol.parent.as_deref() {
                by_owner.entry(parent).or_default().push(j);
            }
        }
        // Scores within MIN_GAP below the threshold still matter: they are
        // runners-up that make a match ambiguous.
        let floor = MIN_SIMILARITY - MIN_GAP;
        let mut budget = SIMILARITY_BUDGET;
        let mut scores: BTreeMap<(usize, usize), f64> = BTreeMap::new();
        let mut unscored: HashSet<usize> = HashSet::new();
        let mut unscored_b: HashSet<usize> = HashSet::new();
        for (i, print) in &a_prints {
            if self.a_match[*i].is_some() || print.tokens.len() > MAX_SIMILARITY_TOKENS {
                continue;
            }
            let Some(path) = primary_path(self.base, &self.a[*i]) else {
                continue;
            };
            let near = directory(self.file_map.get(path).copied().unwrap_or(path));
            let owner = self.mapped_parent(*i);
            let mut nearby: Vec<usize> = by_directory.get(near).cloned().unwrap_or_default();
            if let Some(owned) = owner.and_then(|o| by_owner.get(o)) {
                nearby.extend(owned);
            }
            nearby.sort_unstable();
            nearby.dedup();
            let mut candidates: Vec<(u8, usize)> = nearby
                .into_iter()
                .filter(|&j| self.compatible(*i, j))
                .filter_map(|j| self.locality(*i, j).map(|rank| (rank, j)))
                .collect();
            candidates.sort_unstable();
            candidates.truncate(MAX_CANDIDATES);
            for (_, j) in candidates {
                let other = b_open[&j];
                if print.anchors.is_disjoint(&other.anchors) {
                    continue;
                }
                match similarity(&print.tokens, &other.tokens, floor, &mut budget) {
                    Some(score) if score >= floor => {
                        scores.insert((*i, j), score);
                    }
                    None if budget == 0 => {
                        // Never accept a match whose competitors went unscored.
                        self.limited = true;
                        unscored.insert(*i);
                        unscored_b.insert(j);
                    }
                    _ => {}
                }
            }
        }
        let best = |mut entries: Vec<(usize, f64)>| -> Option<usize> {
            entries.sort_by(|x, y| y.1.total_cmp(&x.1).then(x.0.cmp(&y.0)));
            let (top, score) = *entries.first()?;
            let runner_up = entries.get(1).map_or(0.0, |e| e.1);
            (score >= MIN_SIMILARITY && score - runner_up >= MIN_GAP).then_some(top)
        };
        let mut by_a: BTreeMap<usize, Vec<(usize, f64)>> = BTreeMap::new();
        let mut by_b: BTreeMap<usize, Vec<(usize, f64)>> = BTreeMap::new();
        for (&(i, j), &score) in &scores {
            by_a.entry(i).or_default().push((j, score));
            by_b.entry(j).or_default().push((i, score));
        }
        let mut accepted = Vec::new();
        for (i, entries) in by_a {
            let Some(j) = best(entries) else { continue };
            if unscored.contains(&i) || unscored_b.contains(&j) {
                continue;
            }
            if by_b.get(&j).cloned().and_then(best) == Some(i) {
                accepted.push((i, j, scores[&(i, j)]));
            }
        }
        for (i, j, score) in accepted {
            // Scores lie in [0.85, 1], so the percentage fits.
            let percent = (score * 100.0).floor().clamp(0.0, 100.0) as u32;
            self.pair(i, j, SymbolMatchStrategy::Similarity, Some(percent));
        }
    }

    /// How close a B candidate is to an A symbol: same or renamed file, same
    /// directory, or same owner. Others are not candidates.
    fn locality(&self, a: usize, b: usize) -> Option<u8> {
        let a_path = primary_path(self.base, &self.a[a])?;
        let b_path = primary_path(self.target, &self.b[b])?;
        let mapped = self.file_map.get(a_path).copied();
        if mapped == Some(b_path) {
            return Some(0);
        }
        if directory(mapped.unwrap_or(a_path)) == directory(b_path) {
            return Some(1);
        }
        let owner = self.mapped_parent(a);
        (owner.is_some() && owner == self.b[b].symbol.parent.as_deref()).then_some(2)
    }

    fn finish(self) -> ArchitectureComparison {
        let mut limited = self.limited;
        let (base, target, a, b) = (self.base, self.target, self.a, self.b);
        let a_to_b: HashMap<&str, &str> = self
            .a_match
            .iter()
            .enumerate()
            .filter_map(|(i, m)| {
                m.map(|(j, _, _)| (a[i].symbol.id.as_str(), b[j].symbol.id.as_str()))
            })
            .collect();
        let b_to_a: HashMap<&str, &str> = a_to_b.iter().map(|(x, y)| (*y, *x)).collect();
        let b_file_map: HashMap<&str, &str> = self.file_map.iter().map(|(x, y)| (*y, *x)).collect();
        // Whether an A symbol's absence from B is certain, and whether a B
        // symbol's absence from A is.
        let gone_from_b = |symbol: &ModelSymbol| -> bool {
            let Some(path) = primary_path(base, symbol) else {
                return false;
            };
            match self.file_map.get(path) {
                Some(counterpart) => self.b_index.reliable(counterpart),
                None => target.manifest_complete,
            }
        };
        let new_in_b = |symbol: &ModelSymbol| -> bool {
            let Some(path) = primary_path(target, symbol) else {
                return false;
            };
            match b_file_map.get(path) {
                Some(counterpart) => self.a_index.reliable(counterpart),
                None => base.manifest_complete,
            }
        };
        let a_symbol = |id: &str| self.a_index.by_id.get(id).map(|&i| &a[i]);
        let b_symbol = |id: &str| self.b_index.by_id.get(id).map(|&j| &b[j]);

        // Relationships.
        type Key<'k> = (RelationshipKind, &'k str, &'k str, Option<&'k str>);
        let b_edges: HashMap<Key<'_>, &str> = target
            .architecture
            .relationships
            .iter()
            .map(|r| {
                (
                    (
                        r.kind,
                        r.source.as_str(),
                        r.target.as_str(),
                        r.label.as_deref(),
                    ),
                    r.id.as_str(),
                )
            })
            .collect();
        let mut paired_b: HashSet<&str> = HashSet::new();
        let mut edges = Vec::new();
        for relationship in &base.architecture.relationships {
            let source = a_to_b.get(relationship.source.as_str()).copied();
            let other = if relationship.external {
                Some(relationship.target.as_str())
            } else {
                a_to_b.get(relationship.target.as_str()).copied()
            };
            let found = source.zip(other).and_then(|(s, t)| {
                b_edges.get(&(relationship.kind, s, t, relationship.label.as_deref()))
            });
            if let Some(id) = found {
                paired_b.insert(id);
                edges.push(EdgeChange {
                    base: Some(relationship.id.clone()),
                    target: Some((*id).to_owned()),
                    status: EdgeStatus::Unchanged,
                });
                continue;
            }
            // The edge may be missing only because its source in B could not
            // be fully analyzed, or because an endpoint's absence is itself
            // uncertain.
            let certain = match source {
                Some(mapped) => b_symbol(mapped)
                    .and_then(|s| primary_path(target, s))
                    .is_some_and(|p| self.b_index.reliable(p)),
                None => a_symbol(&relationship.source).is_some_and(gone_from_b),
            } && (relationship.external
                || other.is_some()
                || a_symbol(&relationship.target).is_some_and(gone_from_b));
            edges.push(EdgeChange {
                base: Some(relationship.id.clone()),
                target: None,
                status: if certain {
                    EdgeStatus::Removed
                } else {
                    EdgeStatus::Unknown
                },
            });
        }
        for relationship in &target.architecture.relationships {
            if paired_b.contains(relationship.id.as_str()) {
                continue;
            }
            let certain = match b_to_a.get(relationship.source.as_str()) {
                Some(original) => a_symbol(original)
                    .and_then(|s| primary_path(base, s))
                    .is_some_and(|p| self.a_index.reliable(p)),
                None => b_symbol(&relationship.source).is_some_and(new_in_b),
            } && (relationship.external
                || b_to_a.contains_key(relationship.target.as_str())
                || b_symbol(&relationship.target).is_some_and(new_in_b));
            edges.push(EdgeChange {
                base: None,
                target: Some(relationship.id.clone()),
                status: if certain {
                    EdgeStatus::Added
                } else {
                    EdgeStatus::Unknown
                },
            });
        }

        // Per-symbol edge changes, keyed by the B identifier when the symbol
        // exists in B and by the A identifier otherwise (`true` marks B). An
        // edge touching two symbols counts for each of them.
        let a_ends: HashMap<&str, (&str, &str)> = base
            .architecture
            .relationships
            .iter()
            .map(|r| (r.id.as_str(), (r.source.as_str(), r.target.as_str())))
            .collect();
        let b_ends: HashMap<&str, (&str, &str)> = target
            .architecture
            .relationships
            .iter()
            .map(|r| (r.id.as_str(), (r.source.as_str(), r.target.as_str())))
            .collect();
        let mut touched: HashMap<(bool, &str), (u32, u32)> = HashMap::new();
        let from_a = |id: &'a str| match a_to_b.get(id) {
            Some(mapped) => (true, *mapped),
            None => (false, id),
        };
        for edge in &edges {
            let (ends, added) = match edge.status {
                EdgeStatus::Added => {
                    let ends = edge
                        .target
                        .as_deref()
                        .and_then(|id| b_ends.get(id))
                        .map(|(s, t)| ((true, *s), (true, *t)));
                    (ends, true)
                }
                EdgeStatus::Removed => {
                    let ends = edge
                        .base
                        .as_deref()
                        .and_then(|id| a_ends.get(id))
                        .map(|(s, t)| (from_a(s), from_a(t)));
                    (ends, false)
                }
                EdgeStatus::Unchanged | EdgeStatus::Unknown => continue,
            };
            let Some((source, other)) = ends else {
                continue;
            };
            for end in [source, other] {
                let counts = touched.entry(end).or_default();
                if added {
                    counts.0 += 1;
                } else {
                    counts.1 += 1;
                }
            }
        }

        // Symbols.
        let mut symbols: Vec<SymbolChange> = Vec::with_capacity(a.len().max(b.len()));
        for (i, matched) in self.a_match.iter().enumerate() {
            let x = &a[i];
            match matched {
                Some((j, strategy, similarity)) => {
                    let y = &b[*j];
                    symbols.push(self.compare_pair(
                        x,
                        y,
                        *strategy,
                        *similarity,
                        &a_to_b,
                        &mut limited,
                    ));
                }
                None => {
                    let status = if gone_from_b(x) {
                        ChangeStatus::Deleted
                    } else {
                        ChangeStatus::Unknown
                    };
                    symbols.push(one_sided(x, false, status));
                }
            }
        }
        for (j, matched) in self.b_matched.iter().enumerate() {
            if !matched {
                let y = &b[j];
                let status = if new_in_b(y) {
                    ChangeStatus::Added
                } else {
                    ChangeStatus::Unknown
                };
                symbols.push(one_sided(y, true, status));
            }
        }
        for change in &mut symbols {
            let key = match (change.target.as_deref(), change.base.as_deref()) {
                (Some(id), _) => (true, id),
                (None, Some(id)) => (false, id),
                (None, None) => continue,
            };
            if let Some((added, removed)) = touched.get(&key) {
                change.edges_added = *added;
                change.edges_removed = *removed;
                // Changed incident relationships modify the structure.
                if change.status == ChangeStatus::Unchanged {
                    change.status = ChangeStatus::Modified;
                    change.structural = true;
                }
            }
        }
        roll_up_containers(&mut symbols, &self.a_index, a, &self.b_index, b, &a_to_b);
        for change in &mut symbols {
            if change.status == ChangeStatus::Unchanged && (change.renamed || change.moved) {
                change.status = ChangeStatus::Relocated;
            }
        }
        symbols.sort_by(|x, y| {
            (x.target.as_deref().or(x.base.as_deref()), x.base.as_deref())
                .cmp(&(y.target.as_deref().or(y.base.as_deref()), y.base.as_deref()))
        });

        // Externals.
        let a_externals: HashSet<&str> = base
            .architecture
            .externals
            .iter()
            .map(|e| e.id.as_str())
            .collect();
        let b_externals: HashSet<&str> = target
            .architecture
            .externals
            .iter()
            .map(|e| e.id.as_str())
            .collect();
        let mut externals: Vec<ExternalChange> = a_externals
            .union(&b_externals)
            .map(|id| ExternalChange {
                id: (*id).to_owned(),
                status: match (a_externals.contains(id), b_externals.contains(id)) {
                    (true, true) => ChangeStatus::Unchanged,
                    (true, false) => ChangeStatus::Deleted,
                    _ => ChangeStatus::Added,
                },
            })
            .collect();
        externals.sort_by(|x, y| x.id.cmp(&y.id));
        edges.sort_by(|x, y| (&x.target, &x.base).cmp(&(&y.target, &y.base)));

        let mut totals = ComparisonTotals::default();
        for change in &symbols {
            match change.status {
                ChangeStatus::Added => totals.added += 1,
                ChangeStatus::Deleted => totals.deleted += 1,
                ChangeStatus::Modified => totals.modified += 1,
                ChangeStatus::Unchanged => totals.unchanged += 1,
                ChangeStatus::Relocated => totals.relocated += 1,
                ChangeStatus::Unknown => totals.unknown += 1,
            }
            totals.renamed += u32::from(change.renamed);
            totals.moved += u32::from(change.moved);
            totals.members_changed += u32::try_from(change.members.len()).unwrap_or(u32::MAX);
        }
        for edge in &edges {
            match edge.status {
                EdgeStatus::Added => totals.edges_added += 1,
                EdgeStatus::Removed => totals.edges_removed += 1,
                EdgeStatus::Unknown => totals.edges_unknown += 1,
                EdgeStatus::Unchanged => {}
            }
        }
        ArchitectureComparison {
            matching_version: MATCHING_VERSION,
            symbols,
            edges,
            externals,
            totals,
            limited,
        }
    }

    fn compare_pair(
        &self,
        x: &ModelSymbol,
        y: &ModelSymbol,
        strategy: SymbolMatchStrategy,
        similarity: Option<u32>,
        a_to_b: &HashMap<&str, &str>,
        limited: &mut bool,
    ) -> SymbolChange {
        fn owner(group: &str) -> Option<&str> {
            group.strip_prefix("module:")
        }
        let mapped_owner = owner(&x.group).and_then(|m| a_to_b.get(m).copied());
        let moved = primary_path(self.base, x) != primary_path(self.target, y)
            || mapped_owner != owner(&y.group);
        let mut change = SymbolChange {
            base: Some(x.symbol.id.clone()),
            target: Some(y.symbol.id.clone()),
            status: ChangeStatus::Unchanged,
            renamed: x.symbol.name != y.symbol.name,
            moved,
            structural: false,
            partial: x.symbol.completeness != Completeness::Complete
                || y.symbol.completeness != Completeness::Complete,
            strategy: Some(strategy),
            similarity,
            lines: None,
            members: Vec::new(),
            edges_added: 0,
            edges_removed: 0,
        };
        if is_container(x.symbol.kind) {
            // Settled from the container's rows afterwards.
            return change;
        }
        let renames = self.renames(x, y, a_to_b);
        change.members =
            self.compare_members(&x.symbol.members, &y.symbol.members, &renames, limited);
        match self.same_source(&x.symbol.spans, &y.symbol.spans, &renames) {
            Some((true, lines)) => {
                change.lines = lines;
                if !change.members.is_empty() {
                    change.status = ChangeStatus::Modified;
                    change.structural = true;
                }
            }
            Some((false, lines)) => {
                change.status = ChangeStatus::Modified;
                change.lines = lines;
            }
            None => {
                *limited = true;
                change.status = ChangeStatus::Unknown;
            }
        }
        change
    }

    /// The declaration's own rename and its owners' (outer classes,
    /// modules), whose new names its source mentions without changing.
    fn renames(
        &self,
        x: &'a ModelSymbol,
        y: &'a ModelSymbol,
        a_to_b: &HashMap<&str, &str>,
    ) -> Vec<(&'a str, &'a str)> {
        let mut out = Vec::new();
        if x.symbol.name != y.symbol.name {
            out.push((x.symbol.name.as_str(), y.symbol.name.as_str()));
        }
        let mut parent = x.symbol.parent.as_deref();
        while let Some(id) = parent {
            let Some(&i) = self.a_index.by_id.get(id) else {
                break;
            };
            let owner = &self.a[i];
            let counterpart = a_to_b
                .get(id)
                .and_then(|mapped| self.b_index.by_id.get(mapped))
                .map(|&j| &self.b[j]);
            if let Some(other) = counterpart {
                if owner.symbol.name != other.symbol.name {
                    out.push((owner.symbol.name.as_str(), other.symbol.name.as_str()));
                }
            }
            parent = owner.symbol.parent.as_deref();
        }
        out
    }

    /// Whether two span lists hold the same bytes (apart from `renames`,
    /// old and new names of the declaration and its owners), with line
    /// counts. Spans pair by
    /// (renamed) file and then by position; a span whose file has identical
    /// content on both sides at the same offsets needs no bytes. `None` if
    /// bytes needed for the decision are not loaded.
    fn same_source(
        &self,
        a: &[SourceSpan],
        b: &[SourceSpan],
        renames: &[(&str, &str)],
    ) -> Option<(bool, Option<LineCounts>)> {
        let path_a = |span: &SourceSpan| {
            self.base
                .architecture
                .files
                .get(span.file as usize)
                .map(|f| {
                    self.file_map
                        .get(f.path.as_str())
                        .copied()
                        .unwrap_or(f.path.as_str())
                })
        };
        let path_b = |span: &SourceSpan| {
            self.target
                .architecture
                .files
                .get(span.file as usize)
                .map(|f| f.path.as_str())
        };
        let (pairs, left_rest, right_rest) = pair_spans(a, b, path_a, path_b);
        let mut identical = left_rest.is_empty() && right_rest.is_empty();
        let mut removed = span_lines(left_rest);
        let mut added = span_lines(right_rest);
        let mut counted = true;
        for (x, y) in pairs {
            let same_content = {
                let l = self.base.content.get(x.file as usize).cloned().flatten();
                let r = self.target.content.get(y.file as usize).cloned().flatten();
                l.is_some() && l == r
            };
            if same_content && x.start == y.start && x.end == y.end {
                continue;
            }
            let left_text = span_text(self.base, std::slice::from_ref(x))?;
            let right_text = span_text(self.target, std::slice::from_ref(y))?;
            if left_text == right_text {
                continue;
            }
            identical &=
                !renames.is_empty() && rename_identifiers(&left_text, renames) == right_text;
            match count_changes(&left_text, &right_text) {
                Ok((plus, minus)) => {
                    added = added.saturating_add(plus);
                    removed = removed.saturating_add(minus);
                }
                Err(_) => counted = false,
            }
        }
        Some((identical, counted.then_some(LineCounts { added, removed })))
    }

    /// Members paired as [`pair_members`] does; a changed signature is a
    /// modification. The rest are added or removed. Only changed members
    /// are returned.
    fn compare_members(
        &self,
        a: &[Member],
        b: &[Member],
        renames: &[(&str, &str)],
        limited: &mut bool,
    ) -> Vec<MemberChange> {
        let a_pair = pair_members(a, b);
        let mut b_taken = vec![false; b.len()];
        for j in a_pair.iter().flatten() {
            b_taken[*j] = true;
        }
        let pairs: Vec<(usize, Option<usize>)> = a_pair.into_iter().enumerate().collect();
        let mut changes = Vec::new();
        for (i, j) in pairs {
            let x = &a[i];
            let Some(j) = j else {
                changes.push(MemberChange {
                    base: Some(x.id.clone()),
                    target: None,
                    status: ChangeStatus::Deleted,
                    lines: Some(LineCounts {
                        added: 0,
                        removed: span_lines(&x.spans),
                    }),
                });
                continue;
            };
            let y = &b[j];
            let (status, lines) = match self.same_source(&x.spans, &y.spans, renames) {
                Some((true, _)) => continue,
                Some((false, lines)) => (ChangeStatus::Modified, lines),
                None => {
                    *limited = true;
                    (ChangeStatus::Unknown, None)
                }
            };
            changes.push(MemberChange {
                base: Some(x.id.clone()),
                target: Some(y.id.clone()),
                status,
                lines,
            });
        }
        for (j, y) in b.iter().enumerate() {
            if !b_taken[j] {
                changes.push(MemberChange {
                    base: None,
                    target: Some(y.id.clone()),
                    status: ChangeStatus::Added,
                    lines: Some(LineCounts {
                        added: span_lines(&y.spans),
                        removed: 0,
                    }),
                });
            }
        }
        changes
    }
}

/// Corresponding spans of two versions of a declaration or member: within
/// a file first (`path_a` maps A's paths to B's for moved files), then
/// across files (a block moved to another file), each in the order given.
/// Returns the pairs and the unpaired spans of A and of B.
#[allow(clippy::type_complexity)]
pub fn pair_spans<'s, 'p>(
    a: &'s [SourceSpan],
    b: &'s [SourceSpan],
    path_a: impl Fn(&SourceSpan) -> Option<&'p str>,
    path_b: impl Fn(&SourceSpan) -> Option<&'p str>,
) -> (
    Vec<(&'s SourceSpan, &'s SourceSpan)>,
    Vec<&'s SourceSpan>,
    Vec<&'s SourceSpan>,
) {
    let mut groups: BTreeMap<Option<&str>, (Vec<&SourceSpan>, Vec<&SourceSpan>)> = BTreeMap::new();
    for span in a {
        groups.entry(path_a(span)).or_default().0.push(span);
    }
    for span in b {
        groups.entry(path_b(span)).or_default().1.push(span);
    }
    let mut pairs: Vec<(&SourceSpan, &SourceSpan)> = Vec::new();
    let (mut left_rest, mut right_rest) = (Vec::new(), Vec::new());
    for (left, right) in groups.values() {
        let common = left.len().min(right.len());
        pairs.extend(
            left[..common]
                .iter()
                .copied()
                .zip(right[..common].iter().copied()),
        );
        left_rest.extend_from_slice(&left[common..]);
        right_rest.extend_from_slice(&right[common..]);
    }
    let common = left_rest.len().min(right_rest.len());
    pairs.extend(left_rest.drain(..common).zip(right_rest.drain(..common)));
    (pairs, left_rest, right_rest)
}

/// For each member of `a`, its counterpart in `b`, if any. Members pair by
/// identifier, then by a unique kind, name and signature, then by a unique
/// kind and name. Members whose kind and name repeat (overloads) pair by
/// identifier only with an unchanged signature, since occurrence numbers
/// are positional, and never by name alone.
pub fn pair_members(a: &[Member], b: &[Member]) -> Vec<Option<usize>> {
    fn count(members: &[Member]) -> HashMap<(MemberKind, &str), usize> {
        let mut counts: HashMap<(MemberKind, &str), usize> = HashMap::new();
        for member in members {
            *counts
                .entry((member.kind, member.name.as_str()))
                .or_default() += 1;
        }
        counts
    }
    let (a_count, b_count) = (count(a), count(b));
    let repeated = |m: &Member| {
        let key = (m.kind, m.name.as_str());
        a_count.get(&key).copied().unwrap_or(0) > 1 || b_count.get(&key).copied().unwrap_or(0) > 1
    };
    let mut a_pair: Vec<Option<usize>> = vec![None; a.len()];
    let mut b_taken = vec![false; b.len()];
    let b_ids: HashMap<&str, usize> = b
        .iter()
        .enumerate()
        .map(|(j, m)| (m.id.as_str(), j))
        .collect();
    for (i, member) in a.iter().enumerate() {
        if let Some(&j) = b_ids.get(member.id.as_str()) {
            if !b_taken[j] && (!repeated(member) || member.signature == b[j].signature) {
                a_pair[i] = Some(j);
                b_taken[j] = true;
            }
        }
    }
    pair_unique(a, b, &mut a_pair, &mut b_taken, |m| {
        Some((m.kind, m.name.clone(), m.signature.clone()))
    });
    pair_unique(a, b, &mut a_pair, &mut b_taken, |m| {
        (!repeated(m)).then(|| (m.kind, m.name.clone()))
    });
    a_pair
}

/// Pairs members whose key is unique among the unpaired on both sides.
fn pair_unique<K: std::hash::Hash + Eq>(
    a: &[Member],
    b: &[Member],
    a_pair: &mut [Option<usize>],
    b_taken: &mut [bool],
    key: impl Fn(&Member) -> Option<K>,
) {
    let mut a_keys: HashMap<K, Vec<usize>> = HashMap::new();
    for (i, member) in a.iter().enumerate().filter(|(i, _)| a_pair[*i].is_none()) {
        if let Some(k) = key(member) {
            a_keys.entry(k).or_default().push(i);
        }
    }
    let mut b_keys: HashMap<K, Vec<usize>> = HashMap::new();
    for (j, member) in b.iter().enumerate().filter(|(j, _)| !b_taken[*j]) {
        if let Some(k) = key(member) {
            b_keys.entry(k).or_default().push(j);
        }
    }
    for (k, xs) in &a_keys {
        if let ([i], Some([j])) = (xs.as_slice(), b_keys.get(k).map(Vec::as_slice)) {
            a_pair[*i] = Some(*j);
            b_taken[*j] = true;
        }
    }
}

/// `text` with each whole identifier named in `renames` (old, new)
/// replaced by its new name, in one pass.
fn rename_identifiers(text: &[u8], renames: &[(&str, &str)]) -> Vec<u8> {
    fn part_of_identifier(byte: u8) -> bool {
        byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'$' || byte >= 0x80
    }
    let mut out = Vec::with_capacity(text.len());
    let mut i = 0;
    while i < text.len() {
        if !part_of_identifier(text[i]) {
            out.push(text[i]);
            i += 1;
            continue;
        }
        let start = i;
        while i < text.len() && part_of_identifier(text[i]) {
            i += 1;
        }
        let word = &text[start..i];
        match renames.iter().find(|(old, _)| old.as_bytes() == word) {
            Some((_, new)) => out.extend_from_slice(new.as_bytes()),
            None => out.extend_from_slice(word),
        }
    }
    out
}

/// The path of the file holding a symbol's first span.
fn primary_path<'a>(side: &Side<'a>, symbol: &ModelSymbol) -> Option<&'a str> {
    let span = symbol.symbol.spans.first()?;
    side.architecture
        .files
        .get(span.file as usize)
        .map(|f| f.path.as_str())
}

/// The source of a set of spans, concatenated, if every file is loaded.
fn span_text(side: &Side<'_>, spans: &[SourceSpan]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    for span in spans {
        let bytes = side.bytes.get(&span.file)?;
        let slice = bytes.get(span.start as usize..span.end as usize)?;
        out.extend_from_slice(slice);
        if !slice.ends_with(b"\n") {
            out.push(b'\n');
        }
    }
    Some(out)
}

fn span_lines<'s>(spans: impl IntoIterator<Item = &'s SourceSpan>) -> u32 {
    spans
        .into_iter()
        .map(|s| s.end_line.saturating_sub(s.start_line) + 1)
        .fold(0u32, u32::saturating_add)
}

/// A symbol present on one side only.
fn one_sided(symbol: &ModelSymbol, in_target: bool, status: ChangeStatus) -> SymbolChange {
    let id = Some(symbol.symbol.id.clone());
    let lines = (!is_container(symbol.symbol.kind)).then(|| {
        let count = span_lines(&symbol.symbol.spans);
        if in_target {
            LineCounts {
                added: count,
                removed: 0,
            }
        } else {
            LineCounts {
                added: 0,
                removed: count,
            }
        }
    });
    SymbolChange {
        base: if in_target { None } else { id.clone() },
        target: if in_target { id } else { None },
        status,
        renamed: false,
        moved: false,
        structural: false,
        partial: symbol.symbol.completeness != Completeness::Complete,
        strategy: None,
        similarity: None,
        lines,
        members: Vec::new(),
        edges_added: 0,
        edges_removed: 0,
    }
}

/// What a container's rows contribute: whether any changed, line counts,
/// and whether any count is unknown.
#[derive(Default, Clone, Copy)]
struct Rows {
    changed: bool,
    added: u32,
    removed: u32,
    unknown: bool,
}

impl Rows {
    fn merge(&mut self, other: Rows) {
        self.changed |= other.changed;
        self.added = self.added.saturating_add(other.added);
        self.removed = self.removed.saturating_add(other.removed);
        self.unknown |= other.unknown;
    }
}

/// Modules and namespaces change when their rows (free functions and
/// values directly inside them) change; their line counts are the rows'.
/// A row that moved to another container counts as removed from one and
/// added to the other.
fn roll_up_containers(
    symbols: &mut [SymbolChange],
    a_index: &Index<'_>,
    a: &[ModelSymbol],
    b_index: &Index<'_>,
    b: &[ModelSymbol],
    a_to_b: &HashMap<&str, &str>,
) {
    let a_symbol = |id: &str| a_index.by_id.get(id).map(|&i| &a[i]);
    let b_symbol = |id: &str| b_index.by_id.get(id).map(|&j| &b[j]);
    // Containers are keyed like edge ends: by their B identifier when they
    // exist in B (`true`), else by their A identifier.
    let a_key = |id: &str| -> (bool, String) {
        match a_to_b.get(id) {
            Some(mapped) => (true, (*mapped).to_owned()),
            None => (false, id.to_owned()),
        }
    };
    let mut rows: HashMap<(bool, String), Rows> = HashMap::new();
    for change in symbols.iter() {
        let x = change.base.as_deref().and_then(a_symbol);
        let y = change.target.as_deref().and_then(b_symbol);
        let Some(kind) = y.or(x).map(|s| s.symbol.kind) else {
            continue;
        };
        if !is_row(kind) {
            continue;
        }
        let from = x.and_then(|s| s.symbol.parent.as_deref()).map(a_key);
        let to = y
            .and_then(|s| s.symbol.parent.clone())
            .map(|parent| (true, parent));
        if from.is_some() && to.is_some() && from != to {
            let (x, y) = (
                x.map_or(0, |s| span_lines(&s.symbol.spans)),
                y.map_or(0, |s| span_lines(&s.symbol.spans)),
            );
            for (key, added, removed) in [(from, 0, x), (to, y, 0)] {
                if let Some(key) = key {
                    rows.entry(key).or_default().merge(Rows {
                        changed: true,
                        added,
                        removed,
                        unknown: false,
                    });
                }
            }
            continue;
        }
        let Some(key) = to.or(from) else { continue };
        let entry = rows.entry(key).or_default();
        entry.changed |= change.status != ChangeStatus::Unchanged || change.renamed;
        match change.lines {
            Some(lines) => entry.merge(Rows {
                changed: false,
                added: lines.added,
                removed: lines.removed,
                unknown: false,
            }),
            None => entry.unknown = true,
        }
    }
    for change in symbols.iter_mut() {
        let key = match (&change.target, &change.base) {
            (Some(id), _) => (true, id.clone()),
            (None, Some(id)) => (false, id.clone()),
            (None, None) => continue,
        };
        let symbol = if key.0 {
            b_symbol(&key.1)
        } else {
            a_symbol(&key.1)
        };
        if !symbol.is_some_and(|s| is_container(s.symbol.kind)) {
            continue;
        }
        let total = rows.get(&key).copied().unwrap_or_default();
        change.lines = (!total.unknown).then_some(LineCounts {
            added: total.added,
            removed: total.removed,
        });
        if total.changed
            && matches!(
                change.status,
                ChangeStatus::Unchanged | ChangeStatus::Modified
            )
        {
            change.status = ChangeStatus::Modified;
            change.structural = false;
        }
    }
}

#[cfg(test)]
mod tests;
