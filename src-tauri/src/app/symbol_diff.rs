//! The source comparison of one declaration or member (spec §10.2).
//!
//! The exact extracted spans of both versions are paired the way the
//! architecture comparison pairs them, each widened to the whole original
//! lines it covers and diffed on its own. The excerpts are then laid out one
//! after another with their paths and original line numbers, so separate
//! blocks are never presented as contiguous source, and nothing is
//! reserialized from a syntax tree.

use std::cmp::Ordering;
use std::collections::{BTreeSet, HashMap};
use std::ops::Range;

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::dto::{FileDiffContent, TextSideDto};
use super::session::RepoSession;
use crate::analysis::architecture::{Architecture, ModelSymbol};
use crate::analysis::model::{Completeness, Member, MemberKind, SourceSpan, SymbolKind};
use crate::analysis::parse::SourceLanguage;
use crate::comparison::architecture::{pair_members, pair_spans, ChangeStatus, SymbolChange};
use crate::comparison::files::{FileStatus, LineCounts};
use crate::comparison::{ComparedArchitecture, Comparison};
use crate::diff::{
    classify, diff_lines, line_text, split_lines, DiffLimit, DiffRow, EolSummary, Hunk, TextKind,
};
use crate::error::{AppError, AppResult};
use crate::git::RepoPath;
use crate::snapshot::content::Loaded;
use crate::snapshot::{Content, FileEntry, Snapshot, UnavailableReason};

/// A declaration, and optionally one of its members, identified by their
/// exact identifiers in A and in B when the window was opened. Later
/// generations find it again by those identifiers only.
#[derive(Debug, Clone)]
pub struct SymbolSubject {
    pub base: Option<String>,
    pub target: Option<String>,
    pub member: Option<MemberSubject>,
    /// The full name when opened, shown while the subject is in neither
    /// revision.
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemberSubject {
    pub base: Option<String>,
    pub target: Option<String>,
}

/// A member chosen in the main window, by its identifier on one side.
#[derive(Debug, Clone, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct MemberRef {
    pub id: String,
    /// Whether `id` is B's identifier (otherwise it is A's).
    pub in_target: bool,
}

/// Whether one side of the subject exists.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum SidePresence {
    Present,
    /// Not in this revision.
    Absent,
    /// This revision could not be fully analyzed, so whether the subject
    /// exists there is not known.
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct MemberLabel {
    pub name: String,
    pub kind: MemberKind,
    pub signature: String,
}

/// Where one side of an excerpt comes from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ExcerptSide {
    pub path: String,
    /// The original number of the excerpt's first line (1-based).
    pub first_line: u32,
    pub line_count: u32,
}

/// A run of rows taken from one place in each version.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Excerpt {
    pub first_row: u32,
    #[ts(optional = nullable)]
    pub left: Option<ExcerptSide>,
    #[ts(optional = nullable)]
    pub right: Option<ExcerptSide>,
}

/// A changed-file entry the subject's source lies in, for `Open full file`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct SymbolFile {
    /// Index of the file in the view's comparison.
    pub index: u32,
    #[ts(optional = nullable)]
    pub old_path: Option<String>,
    #[ts(optional = nullable)]
    pub new_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct SymbolDiffDto {
    /// The declaration's name (B's when present).
    pub name: String,
    pub qualified_name: String,
    /// A's qualified name when it differs.
    #[ts(optional = nullable)]
    pub former_qualified_name: Option<String>,
    pub kind: SymbolKind,
    pub language: SourceLanguage,
    /// The member compared, for a member window.
    #[ts(optional = nullable)]
    pub member: Option<MemberLabel>,
    /// The status of the subject (the member's, in a member window).
    pub status: ChangeStatus,
    pub renamed: bool,
    pub moved: bool,
    /// Modified only through members or relationships.
    pub structural: bool,
    /// Either side was parsed with errors.
    pub partial: bool,
    /// The comparison's counts, as the diagram shows them.
    #[ts(optional = nullable)]
    pub lines: Option<LineCounts>,
    pub left: SidePresence,
    pub right: SidePresence,
    /// The excerpts' rows, one after another.
    pub content: FileDiffContent,
    /// The original line number of every line of each side.
    pub left_numbers: Vec<u32>,
    pub right_numbers: Vec<u32>,
    pub excerpts: Vec<Excerpt>,
    pub files: Vec<SymbolFile>,
}

impl SymbolSubject {
    /// The subject for the declaration of `compared` with exactly these
    /// identifiers, and optionally one of its members.
    pub fn new(
        compared: &ComparedArchitecture,
        base: Option<String>,
        target: Option<String>,
        member: Option<MemberRef>,
    ) -> AppResult<Self> {
        let missing = || AppError::invalid_argument("This component is not in the comparison.");
        if !compared
            .changes
            .symbols
            .iter()
            .any(|c| c.base == base && c.target == target)
        {
            return Err(missing());
        }
        let x = base
            .as_deref()
            .and_then(|id| find_symbol(&compared.base.architecture, id));
        let y = target
            .as_deref()
            .and_then(|id| find_symbol(&compared.target.architecture, id));
        let shown = y.or(x).ok_or_else(missing)?;
        let mut title = shown.qualified_name.clone();
        let member = match member {
            None => None,
            Some(chosen) => {
                let (a, b) = (members(x), members(y));
                let pairs = pair_members(a, b);
                let unknown =
                    || AppError::invalid_argument("This member is not in the comparison.");
                let (i, j) = if chosen.in_target {
                    let j = b
                        .iter()
                        .position(|m| m.id == chosen.id)
                        .ok_or_else(unknown)?;
                    (pairs.iter().position(|p| *p == Some(j)), Some(j))
                } else {
                    let i = a
                        .iter()
                        .position(|m| m.id == chosen.id)
                        .ok_or_else(unknown)?;
                    (Some(i), pairs[i])
                };
                let name = j
                    .map(|j| &b[j])
                    .or_else(|| i.map(|i| &a[i]))
                    .map(|m| m.name.as_str())
                    .unwrap_or_default();
                title = format!("{title}{}{name}", separator(shown.symbol.language));
                Some(MemberSubject {
                    base: i.map(|i| a[i].id.clone()),
                    target: j.map(|j| b[j].id.clone()),
                })
            }
        };
        Ok(Self {
            base,
            target,
            member,
            title,
        })
    }
}

/// How a member is written after its owner's name.
fn separator(language: SourceLanguage) -> &'static str {
    match language {
        SourceLanguage::Rust => "::",
        _ => ".",
    }
}

fn find_symbol<'a>(architecture: &'a Architecture, id: &str) -> Option<&'a ModelSymbol> {
    architecture.symbols.iter().find(|s| s.symbol.id == id)
}

fn members(symbol: Option<&ModelSymbol>) -> &[Member] {
    symbol.map_or(&[], |s| s.symbol.members.as_slice())
}

/// The change designating a subject, by exact identity: the same pair, then
/// the same B declaration, the same A declaration, then either identifier on
/// the other side (A and B swapped). Identifiers are unique per side, so the
/// result is never a guess among several candidates.
fn locate_change<'c>(
    symbols: &'c [SymbolChange],
    base: Option<&str>,
    target: Option<&str>,
) -> Option<&'c SymbolChange> {
    let same = |id: Option<&str>, other: &Option<String>| id.is_some() && id == other.as_deref();
    symbols
        .iter()
        .find(|c| c.base.as_deref() == base && c.target.as_deref() == target)
        .or_else(|| symbols.iter().find(|c| same(target, &c.target)))
        .or_else(|| symbols.iter().find(|c| same(base, &c.base)))
        .or_else(|| symbols.iter().find(|c| same(target, &c.base)))
        .or_else(|| symbols.iter().find(|c| same(base, &c.target)))
}

/// The member's versions among A's members `a` and B's members `b`, found by
/// exact identifier (B's first) and paired as the comparison pairs them.
fn locate_member(
    subject: &MemberSubject,
    a: &[Member],
    b: &[Member],
) -> (Option<usize>, Option<usize>) {
    let pairs = pair_members(a, b);
    let find = |members: &[Member], id: Option<&str>| {
        id.and_then(|id| members.iter().position(|m| m.id == id))
    };
    let partner = |j: usize| pairs.iter().position(|p| *p == Some(j));
    if let Some(j) = find(b, subject.target.as_deref()) {
        return (partner(j), Some(j));
    }
    if let Some(i) = find(a, subject.base.as_deref()) {
        return (Some(i), pairs[i]);
    }
    if let Some(j) = find(b, subject.base.as_deref()) {
        return (partner(j), Some(j));
    }
    if let Some(i) = find(a, subject.target.as_deref()) {
        return (Some(i), pairs[i]);
    }
    (None, None)
}

/// What the window shows above the code.
struct Header {
    name: String,
    qualified_name: String,
    former_qualified_name: Option<String>,
    kind: SymbolKind,
    language: SourceLanguage,
    member: Option<MemberLabel>,
    status: ChangeStatus,
    renamed: bool,
    moved: bool,
    structural: bool,
    partial: bool,
    lines: Option<LineCounts>,
}

/// The comparison of `subject` in one generation, or `None` when it is in
/// neither revision.
pub async fn symbol_diff(
    session: &RepoSession,
    comparison: &Comparison,
    compared: &ComparedArchitecture,
    subject: &SymbolSubject,
) -> AppResult<Option<SymbolDiffDto>> {
    let Some(plan) = plan(comparison, compared, subject) else {
        return Ok(None);
    };
    let (base_arch, target_arch) = (&compared.base.architecture, &compared.target.architecture);
    let left_files: Vec<u32> = plan
        .order
        .iter()
        .filter_map(|(l, _)| l.map(|s| s.file))
        .collect();
    let right_files: Vec<u32> = plan
        .order
        .iter()
        .filter_map(|(_, r)| r.map(|s| s.file))
        .collect();
    let left_bytes = load_files(session, &comparison.base, base_arch, left_files).await?;
    let right_bytes = load_files(session, &comparison.target, target_arch, right_files).await?;
    Ok(Some(build(
        plan,
        base_arch,
        target_arch,
        &left_bytes,
        &right_bytes,
    )))
}

/// What to load and show for a subject in one generation.
struct Plan {
    header: Header,
    left: SidePresence,
    right: SidePresence,
    /// The excerpts' spans, in display order.
    order: Vec<(Option<SourceSpan>, Option<SourceSpan>)>,
    files: Vec<SymbolFile>,
}

/// Locates the subject and orders its excerpts; `None` when it is in
/// neither revision.
fn plan(
    comparison: &Comparison,
    compared: &ComparedArchitecture,
    subject: &SymbolSubject,
) -> Option<Plan> {
    let (base_arch, target_arch) = (&compared.base.architecture, &compared.target.architecture);
    let change = locate_change(
        &compared.changes.symbols,
        subject.base.as_deref(),
        subject.target.as_deref(),
    )?;
    let x = change
        .base
        .as_deref()
        .and_then(|id| find_symbol(base_arch, id));
    let y = change
        .target
        .as_deref()
        .and_then(|id| find_symbol(target_arch, id));
    let shown = y.or(x)?;
    let former_qualified_name = x
        .filter(|x| x.qualified_name != shown.qualified_name)
        .map(|x| x.qualified_name.clone());
    let unknown = change.status == ChangeStatus::Unknown;
    let (header, spans_a, spans_b): (Header, &[SourceSpan], &[SourceSpan]) = match &subject.member {
        None => (
            Header {
                name: shown.symbol.name.clone(),
                qualified_name: shown.qualified_name.clone(),
                former_qualified_name,
                kind: shown.symbol.kind,
                language: shown.symbol.language,
                member: None,
                status: change.status,
                renamed: change.renamed,
                moved: change.moved,
                structural: change.structural,
                partial: change.partial,
                lines: change.lines,
            },
            x.map_or(&[], |s| s.symbol.spans.as_slice()),
            y.map_or(&[], |s| s.symbol.spans.as_slice()),
        ),
        Some(member) => {
            let (a, b) = (members(x), members(y));
            let (i, j) = locate_member(member, a, b);
            let (mx, my) = (i.map(|i| &a[i]), j.map(|j| &b[j]));
            let m = my.or(mx)?;
            let id = |m: Option<&Member>| m.map(|m| m.id.clone());
            let recorded = change
                .members
                .iter()
                .find(|c| c.base == id(mx) && c.target == id(my));
            let status = match (recorded, mx, my) {
                (Some(c), _, _) => c.status,
                (None, Some(_), Some(_)) => ChangeStatus::Unchanged,
                _ if unknown => ChangeStatus::Unknown,
                (None, Some(_), None) => ChangeStatus::Deleted,
                _ => ChangeStatus::Added,
            };
            (
                Header {
                    name: shown.symbol.name.clone(),
                    qualified_name: shown.qualified_name.clone(),
                    former_qualified_name,
                    kind: shown.symbol.kind,
                    language: shown.symbol.language,
                    member: Some(MemberLabel {
                        name: m.name.clone(),
                        kind: m.kind,
                        signature: m.signature.clone(),
                    }),
                    status,
                    renamed: matches!((mx, my), (Some(p), Some(q)) if p.name != q.name),
                    moved: false,
                    structural: false,
                    partial: change.partial
                        || [mx, my]
                            .into_iter()
                            .flatten()
                            .any(|m| m.completeness != Completeness::Complete),
                    lines: recorded.and_then(|c| c.lines),
                },
                mx.map_or(&[], |m| m.spans.as_slice()),
                my.map_or(&[], |m| m.spans.as_slice()),
            )
        }
    };
    let presence = |spans: &[SourceSpan], owner: Option<&ModelSymbol>| {
        if !spans.is_empty() {
            SidePresence::Present
        } else if unknown && owner.is_none() {
            SidePresence::Unknown
        } else {
            SidePresence::Absent
        }
    };
    let (left, right) = (presence(spans_a, x), presence(spans_b, y));

    // Spans pair as in the comparison: A's paths follow moved files to B's.
    let moved: HashMap<String, String> = comparison
        .files
        .iter()
        .filter(|f| f.status == FileStatus::Moved)
        .filter_map(|f| {
            Some((
                f.old_path.as_ref()?.display(),
                f.new_path.as_ref()?.display(),
            ))
        })
        .collect();
    let path_in = |architecture: &'_ Architecture, span: &SourceSpan| {
        architecture
            .files
            .get(span.file as usize)
            .map(|f| f.path.clone())
    };
    let mapped: Vec<Option<String>> = base_arch
        .files
        .iter()
        .map(|f| {
            Some(
                moved
                    .get(&f.path)
                    .cloned()
                    .unwrap_or_else(|| f.path.clone()),
            )
        })
        .collect();
    let (pairs, left_rest, right_rest) = pair_spans(
        spans_a,
        spans_b,
        |s| mapped.get(s.file as usize).and_then(|p| p.as_deref()),
        |s| {
            target_arch
                .files
                .get(s.file as usize)
                .map(|f| f.path.as_str())
        },
    );
    let mut order: Vec<(Option<&SourceSpan>, Option<&SourceSpan>)> = pairs
        .into_iter()
        .map(|(l, r)| (Some(l), Some(r)))
        .chain(left_rest.into_iter().map(|l| (Some(l), None)))
        .chain(right_rest.into_iter().map(|r| (None, Some(r))))
        .collect();
    // The declaration first, then its other blocks by path and offset.
    let declaration = |pair: &(Option<&SourceSpan>, Option<&SourceSpan>)| {
        let first = |span: Option<&SourceSpan>, spans: &[SourceSpan]| {
            span.zip(spans.first())
                .is_some_and(|(s, f)| std::ptr::eq(s, f))
        };
        first(pair.0, spans_a) || first(pair.1, spans_b)
    };
    let place = |pair: &(Option<&SourceSpan>, Option<&SourceSpan>)| -> (Option<String>, u32) {
        match pair {
            (_, Some(r)) => (path_in(target_arch, r), r.start),
            (Some(l), None) => (mapped.get(l.file as usize).cloned().flatten(), l.start),
            (None, None) => (None, 0),
        }
    };
    order.sort_by(|p, q| match (declaration(p), declaration(q)) {
        (true, false) => Ordering::Less,
        (false, true) => Ordering::Greater,
        _ => place(p).cmp(&place(q)),
    });

    let mut files = BTreeSet::new();
    let position = |path: &str, old: bool| {
        comparison.files.iter().position(|f| {
            let side = if old { &f.old_path } else { &f.new_path };
            side.as_ref().is_some_and(|p| p.display() == path)
        })
    };
    for span in spans_a {
        if let Some(index) = path_in(base_arch, span).and_then(|p| position(&p, true)) {
            files.insert(index);
        }
    }
    for span in spans_b {
        if let Some(index) = path_in(target_arch, span).and_then(|p| position(&p, false)) {
            files.insert(index);
        }
    }
    let files = files
        .into_iter()
        .map(|index| {
            let change = &comparison.files[index];
            SymbolFile {
                index: u32::try_from(index).unwrap_or(u32::MAX),
                old_path: change.old_path.as_ref().map(RepoPath::display),
                new_path: change.new_path.as_ref().map(RepoPath::display),
            }
        })
        .collect();
    Some(Plan {
        header,
        left,
        right,
        order: order
            .into_iter()
            .map(|(l, r)| (l.copied(), r.copied()))
            .collect(),
        files,
    })
}

/// The view of a planned subject from its files' bytes.
fn build(
    plan: Plan,
    base_arch: &Architecture,
    target_arch: &Architecture,
    left_bytes: &HashMap<u32, Loaded>,
    right_bytes: &HashMap<u32, Loaded>,
) -> SymbolDiffDto {
    let Plan {
        header,
        left,
        right,
        order,
        files,
    } = plan;
    let mut no_text = NoText::default();
    let mut pieces = Vec::with_capacity(order.len());
    for (l, r) in &order {
        let left_piece = piece(l.as_ref(), base_arch, left_bytes, true, &mut no_text);
        let right_piece = piece(r.as_ref(), target_arch, right_bytes, false, &mut no_text);
        pieces.push(Pair {
            left: left_piece,
            right: right_piece,
        });
    }
    // A side whose existence is unknown shows the other without +/-.
    let neutral = left == SidePresence::Unknown || right == SidePresence::Unknown;
    let (content, left_numbers, right_numbers, excerpts) = if no_text.any() {
        (no_text.content(None), Vec::new(), Vec::new(), Vec::new())
    } else {
        match excerpt_diff(&pieces, neutral) {
            Ok(diff) => (
                diff.content,
                diff.left_numbers,
                diff.right_numbers,
                diff.excerpts,
            ),
            Err(limit) => (
                no_text.content(Some(limit)),
                Vec::new(),
                Vec::new(),
                Vec::new(),
            ),
        }
    };
    SymbolDiffDto {
        name: header.name,
        qualified_name: header.qualified_name,
        former_qualified_name: header.former_qualified_name,
        kind: header.kind,
        language: header.language,
        member: header.member,
        status: header.status,
        renamed: header.renamed,
        moved: header.moved,
        structural: header.structural,
        partial: header.partial,
        lines: header.lines,
        left,
        right,
        content,
        left_numbers,
        right_numbers,
        excerpts,
        files,
    }
}

/// One side of an excerpt, or why it has no text (recorded in `no_text`).
fn piece<'a>(
    span: Option<&SourceSpan>,
    architecture: &'a Architecture,
    loaded: &'a HashMap<u32, Loaded>,
    left: bool,
    no_text: &mut NoText,
) -> Option<Piece<'a>> {
    let span = span?;
    let path = architecture.files.get(span.file as usize)?.path.as_str();
    match loaded.get(&span.file) {
        Some(Loaded::Bytes(bytes)) => {
            let kind = classify(bytes);
            if kind != TextKind::Utf8 {
                no_text.kind(left, kind);
                return None;
            }
            Some(Piece {
                path,
                bytes: bytes.as_ref(),
                span: span.start as usize..span.end as usize,
            })
        }
        Some(Loaded::Unavailable(reason)) => {
            no_text.unavailable(left, *reason);
            None
        }
        None => {
            no_text.unavailable(left, UnavailableReason::MissingObject);
            None
        }
    }
}

/// Why an excerpt side has no text.
#[derive(Default)]
struct NoText {
    left_kind: Option<TextKind>,
    right_kind: Option<TextKind>,
    left_unavailable: Option<UnavailableReason>,
    right_unavailable: Option<UnavailableReason>,
}

impl NoText {
    fn kind(&mut self, left: bool, kind: TextKind) {
        let slot = if left {
            &mut self.left_kind
        } else {
            &mut self.right_kind
        };
        slot.get_or_insert(kind);
    }

    fn unavailable(&mut self, left: bool, reason: UnavailableReason) {
        let slot = if left {
            &mut self.left_unavailable
        } else {
            &mut self.right_unavailable
        };
        slot.get_or_insert(reason);
    }

    fn any(&self) -> bool {
        self.left_kind.is_some()
            || self.right_kind.is_some()
            || self.left_unavailable.is_some()
            || self.right_unavailable.is_some()
    }

    fn content(self, limit: Option<DiffLimit>) -> FileDiffContent {
        FileDiffContent::NoText {
            left_kind: self.left_kind,
            right_kind: self.right_kind,
            left_unavailable: self.left_unavailable,
            right_unavailable: self.right_unavailable,
            limit,
        }
    }
}

/// The bytes of the given analyzed files of one snapshot.
async fn load_files(
    session: &RepoSession,
    snapshot: &Snapshot,
    architecture: &Architecture,
    files: impl IntoIterator<Item = u32>,
) -> AppResult<HashMap<u32, Loaded>> {
    let mut loaded = HashMap::new();
    for file in files {
        if loaded.contains_key(&file) {
            continue;
        }
        let Some(path) = architecture
            .files
            .get(file as usize)
            .map(|f| f.path.as_str())
        else {
            continue;
        };
        let content = match entry(snapshot, path) {
            Some(FileEntry {
                content: Content::Gitlink { .. },
                ..
            }) => Loaded::Unavailable(UnavailableReason::NotARegularFile),
            Some(entry) => session.store.load(&entry.content).await?,
            None => Loaded::Unavailable(UnavailableReason::MissingObject),
        };
        loaded.insert(file, content);
    }
    Ok(loaded)
}

/// The manifest entry of an analyzed path (analyzed paths are the
/// manifest's display paths).
fn entry<'s>(snapshot: &'s Snapshot, path: &str) -> Option<&'s FileEntry> {
    RepoPath::from_git_bytes(path.as_bytes())
        .and_then(|p| snapshot.entries.get(&p))
        .or_else(|| {
            snapshot
                .entries
                .iter()
                .find(|(p, _)| p.display() == path)
                .map(|(_, e)| e)
        })
}

/// One side of an excerpt: a span of a file's bytes.
struct Piece<'a> {
    path: &'a str,
    bytes: &'a [u8],
    span: Range<usize>,
}

struct Pair<'a> {
    left: Option<Piece<'a>>,
    right: Option<Piece<'a>>,
}

struct ExcerptDiff {
    content: FileDiffContent,
    left_numbers: Vec<u32>,
    right_numbers: Vec<u32>,
    excerpts: Vec<Excerpt>,
}

/// The whole lines containing `span`: their byte range and the original
/// number of the first (1-based).
fn whole_lines(bytes: &[u8], span: &Range<usize>) -> (Range<usize>, u32) {
    let start = span.start.min(bytes.len());
    let end = span.end.clamp(start, bytes.len());
    let from = bytes[..start]
        .iter()
        .rposition(|&b| b == b'\n')
        .map_or(0, |i| i + 1);
    let last = if end > start { end - 1 } else { start };
    let to = bytes
        .get(last..)
        .and_then(|rest| rest.iter().position(|&b| b == b'\n'))
        .map_or(bytes.len(), |i| last + i + 1);
    let line = 1 + bytes[..from].iter().filter(|&&b| b == b'\n').count();
    (from..to, u32::try_from(line).unwrap_or(u32::MAX))
}

fn to_u32(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

/// Diffs every excerpt on its own and lays the results out one after
/// another. With `neutral`, nothing is marked as added or removed: one side
/// is unknown, so its absence proves nothing.
fn excerpt_diff<'a>(pairs: &[Pair<'a>], neutral: bool) -> Result<ExcerptDiff, DiffLimit> {
    let mut left = TextSideDto {
        lines: Vec::new(),
        terminators: Vec::new(),
        bom: false,
    };
    let mut right = left.clone();
    let (mut left_numbers, mut right_numbers) = (Vec::new(), Vec::new());
    let mut rows: Vec<DiffRow> = Vec::new();
    let mut hunks: Vec<Hunk> = Vec::new();
    let (mut added, mut removed) = (0u32, 0u32);
    let mut eol = EolSummary::default();
    let (mut changed, mut endings_only) = (false, true);
    let mut excerpts = Vec::with_capacity(pairs.len());

    for pair in pairs {
        let widen = |piece: &Option<Piece<'a>>| -> Option<(&'a str, &'a [u8], u32)> {
            piece.as_ref().map(|p| {
                let (range, first) = whole_lines(p.bytes, &p.span);
                (p.path, &p.bytes[range], first)
            })
        };
        let (l, r) = (widen(&pair.left), widen(&pair.right));
        let left_text = l.map_or(&b""[..], |(_, text, _)| text);
        let right_text = r.map_or(&b""[..], |(_, text, _)| text);
        let diff = diff_lines(left_text, right_text)?;
        let (left_offset, right_offset) = (to_u32(left.lines.len()), to_u32(right.lines.len()));
        let (hunk_offset, row_offset) = (to_u32(hunks.len()), to_u32(rows.len()));
        let side = |s: Option<(&str, &[u8], u32)>, count: usize| {
            s.map(|(path, _, first)| ExcerptSide {
                path: path.to_owned(),
                first_line: first,
                line_count: to_u32(count),
            })
        };
        excerpts.push(Excerpt {
            first_row: row_offset,
            left: side(l, diff.left_lines.len()),
            right: side(r, diff.right_lines.len()),
        });
        for (index, line) in diff.left_lines.iter().enumerate() {
            left.lines.push(line_text(left_text, line, index == 0));
            left.terminators.push(line.terminator);
            left_numbers.push(l.map_or(0, |(_, _, first)| first.saturating_add(to_u32(index))));
        }
        for (index, line) in diff.right_lines.iter().enumerate() {
            right.lines.push(line_text(right_text, line, index == 0));
            right.terminators.push(line.terminator);
            right_numbers.push(r.map_or(0, |(_, _, first)| first.saturating_add(to_u32(index))));
        }
        eol.left_lf += diff.eol.left_lf;
        eol.left_crlf += diff.eol.left_crlf;
        eol.right_lf += diff.eol.right_lf;
        eol.right_crlf += diff.eol.right_crlf;
        eol.left_missing_final_newline |= diff.eol.left_missing_final_newline;
        eol.right_missing_final_newline |= diff.eol.right_missing_final_newline;
        if neutral {
            // Only one side has source: its lines, unmarked.
            let count = split_lines(left_text)
                .len()
                .max(split_lines(right_text).len());
            for index in 0..count {
                let index = to_u32(index);
                rows.push(DiffRow {
                    left: l.map(|_| left_offset + index),
                    right: r.map(|_| right_offset + index),
                    hunk: None,
                });
            }
            continue;
        }
        for row in &diff.rows {
            rows.push(DiffRow {
                left: row.left.map(|n| n + left_offset),
                right: row.right.map(|n| n + right_offset),
                hunk: row.hunk.map(|h| h + hunk_offset),
            });
        }
        for hunk in &diff.hunks {
            hunks.push(Hunk {
                first_row: hunk.first_row + row_offset,
                end_row: hunk.end_row + row_offset,
                ..*hunk
            });
        }
        if !diff.hunks.is_empty() {
            changed = true;
            endings_only &= diff.eol.only_line_endings_differ;
        }
        added += diff.added;
        removed += diff.removed;
    }
    eol.only_line_endings_differ = changed && endings_only;
    Ok(ExcerptDiff {
        content: FileDiffContent::Text {
            left,
            right,
            rows,
            hunks,
            added,
            removed,
            eol,
        },
        left_numbers,
        right_numbers,
        excerpts,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::model::Visibility;

    fn piece<'a>(path: &'a str, bytes: &'a [u8], needle: &str) -> Piece<'a> {
        let text = std::str::from_utf8(bytes).unwrap();
        let start = text.find(needle).unwrap();
        Piece {
            path,
            bytes,
            span: start..start + needle.len(),
        }
    }

    fn text(content: &FileDiffContent) -> (&TextSideDto, &TextSideDto, &[DiffRow], &[Hunk]) {
        match content {
            FileDiffContent::Text {
                left,
                right,
                rows,
                hunks,
                ..
            } => (left, right, rows, hunks),
            FileDiffContent::NoText { .. } => panic!("expected text"),
        }
    }

    #[test]
    fn whole_lines_widen_a_span_to_its_original_lines() {
        let bytes = b"a\n    fn f() {\n        x\n    }\nb";
        let start = 6; // `fn`
        let end = bytes.len() - 2; // through the closing brace
        let (range, first) = whole_lines(bytes, &(start..end));
        assert_eq!(&bytes[range], b"    fn f() {\n        x\n    }\n");
        assert_eq!(first, 2);
        let (range, first) = whole_lines(bytes, &(bytes.len() - 1..bytes.len()));
        assert_eq!(&bytes[range], b"b");
        assert_eq!(first, 5);
    }

    #[test]
    fn excerpts_keep_original_numbers_and_offset_rows_and_hunks() {
        let old = b"struct S {\n    a: u8,\n}\n\nimpl S {\n    fn f() {}\n}\n";
        let new = b"struct S {\n    a: u16,\n}\n\n// note\nimpl S {\n    fn f() {}\n}\n";
        let pairs = vec![
            Pair {
                left: Some(piece("s.rs", old, "struct S {\n    a: u8,\n}")),
                right: Some(piece("s.rs", new, "struct S {\n    a: u16,\n}")),
            },
            Pair {
                left: Some(piece("s.rs", old, "impl S {\n    fn f() {}\n}")),
                right: Some(piece("s.rs", new, "impl S {\n    fn f() {}\n}")),
            },
        ];
        let diff = excerpt_diff(&pairs, false).unwrap();
        let (left, right, rows, hunks) = text(&diff.content);
        assert_eq!(
            left.lines,
            [
                "struct S {",
                "    a: u8,",
                "}",
                "impl S {",
                "    fn f() {}",
                "}"
            ]
        );
        assert_eq!(right.lines.len(), 6);
        assert_eq!(diff.left_numbers, [1, 2, 3, 5, 6, 7]);
        assert_eq!(diff.right_numbers, [1, 2, 3, 6, 7, 8]);
        assert_eq!(diff.excerpts.len(), 2);
        // The changed field aligns with its new version: three rows.
        assert_eq!(diff.excerpts[1].first_row, 3);
        assert_eq!(
            diff.excerpts[1].right,
            Some(ExcerptSide {
                path: "s.rs".into(),
                first_line: 6,
                line_count: 3
            })
        );
        assert_eq!(hunks.len(), 1);
        assert_eq!(rows.len(), 6);
        assert!(rows[3..].iter().all(|r| r.hunk.is_none()));
        assert_eq!(rows[3].left, Some(3));
        assert_eq!(rows[3].right, Some(3));
    }

    #[test]
    fn a_one_sided_excerpt_is_all_added_unless_the_other_side_is_unknown() {
        let new = b"fn g() {\n    1\n}\n";
        let pairs = vec![Pair {
            left: None,
            right: Some(piece("g.rs", new, "fn g() {\n    1\n}")),
        }];
        let diff = excerpt_diff(&pairs, false).unwrap();
        match &diff.content {
            FileDiffContent::Text {
                added,
                removed,
                hunks,
                ..
            } => {
                assert_eq!((*added, *removed, hunks.len()), (3, 0, 1));
            }
            FileDiffContent::NoText { .. } => panic!("expected text"),
        }
        assert_eq!(diff.excerpts[0].left, None);
        let neutral = excerpt_diff(&pairs, true).unwrap();
        let (left, right, rows, hunks) = text(&neutral.content);
        assert!(left.lines.is_empty());
        assert_eq!(right.lines.len(), 3);
        assert!(hunks.is_empty());
        assert!(rows.iter().all(|r| r.hunk.is_none() && r.left.is_none()));
        match neutral.content {
            FileDiffContent::Text { added, removed, .. } => assert_eq!((added, removed), (0, 0)),
            FileDiffContent::NoText { .. } => unreachable!(),
        }
    }

    fn member(id: &str, name: &str, signature: &str) -> Member {
        Member {
            id: id.into(),
            kind: MemberKind::Method,
            name: name.into(),
            signature: signature.into(),
            visibility: Visibility::Public,
            visibility_modifier: None,
            modifiers: Vec::new(),
            is_static: false,
            is_abstract: false,
            attributes: Vec::new(),
            spans: Vec::new(),
            documentation: None,
            completeness: Completeness::Complete,
        }
    }

    #[test]
    fn members_are_found_by_exact_identity_and_paired_like_the_comparison() {
        let a = vec![member("m:save#0", "save", "fn save(&self)")];
        let b = vec![
            member("m:load#0", "load", "fn load()"),
            member("m:store#0", "store", "fn store(&self)"),
        ];
        // A renamed method pairs only by identity: `save` is not `store`.
        let subject = MemberSubject {
            base: Some("m:save#0".into()),
            target: None,
        };
        assert_eq!(locate_member(&subject, &a, &b), (Some(0), None));
        let b = vec![member("m:save#0", "save", "fn save(&mut self)")];
        assert_eq!(locate_member(&subject, &a, &b), (Some(0), Some(0)));
        let gone = MemberSubject {
            base: Some("m:other#0".into()),
            target: Some("m:other#0".into()),
        };
        assert_eq!(locate_member(&gone, &a, &b), (None, None));
    }

    fn change(base: Option<&str>, target: Option<&str>) -> SymbolChange {
        SymbolChange {
            base: base.map(Into::into),
            target: target.map(Into::into),
            status: ChangeStatus::Modified,
            renamed: false,
            moved: false,
            structural: false,
            partial: false,
            strategy: None,
            similarity: None,
            lines: None,
            members: Vec::new(),
            edges_added: 0,
            edges_removed: 0,
        }
    }

    #[test]
    fn changes_are_located_by_identity_never_by_name() {
        let symbols = vec![
            change(Some("x"), Some("y")),
            change(None, Some("z")),
            change(Some("w"), None),
        ];
        let at = |c: Option<&SymbolChange>| c.map(|c| (c.base.clone(), c.target.clone()));
        assert_eq!(
            at(locate_change(&symbols, Some("x"), Some("y"))),
            Some((Some("x".into()), Some("y".into())))
        );
        // The B declaration is kept when its A counterpart changes.
        assert_eq!(
            at(locate_change(&symbols, Some("q"), Some("y"))),
            Some((Some("x".into()), Some("y".into())))
        );
        // A and B swapped.
        assert_eq!(
            at(locate_change(&symbols, Some("z"), None)),
            Some((None, Some("z".into())))
        );
        assert_eq!(at(locate_change(&symbols, Some("v"), Some("u"))), None);
    }
}
