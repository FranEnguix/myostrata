//! The architecture of one snapshot: every analyzed file's declarations,
//! grouped by crate, package and module, with references resolved into UML
//! relationships. Resolution happens within the snapshot only; nothing is
//! looked up outside the repository.

use std::collections::{BTreeMap, HashMap};

use serde::Serialize;
use ts_rs::TS;

use super::model::{
    AnalysisStatus, Diagnostic, FileModel, ImplBlock, Member, ReferenceKind, SourceSpan, Symbol,
    SymbolKind, Visibility,
};
use super::parse::SourceLanguage;
use super::resolve::{self, LanguageResolution, Target};
use super::syntax::{tagged, Occurrences};

/// One analyzed source file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct AnalyzedFile {
    pub path: String,
    pub language: SourceLanguage,
    pub status: AnalysisStatus,
    /// The identifier of the file's module symbol.
    pub module: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum GroupKind {
    /// A Rust crate (one per library, binary, test, example or build root).
    Crate,
    /// A JavaScript or TypeScript package (a `package.json` directory) or a
    /// Python import root.
    Package,
    Directory,
    /// A module or namespace; its own declarations sit inside it.
    Module,
}

/// A container in the diagram hierarchy.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Group {
    pub id: String,
    pub kind: GroupKind,
    pub label: String,
    #[ts(optional = nullable)]
    pub parent: Option<String>,
    /// The module or namespace symbol a `Module` group stands for.
    #[ts(optional = nullable)]
    pub module: Option<String>,
    #[ts(optional = nullable)]
    pub language: Option<SourceLanguage>,
}

/// A declaration in the architecture, with its place in the hierarchy.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ModelSymbol {
    #[serde(flatten)]
    #[ts(flatten)]
    pub symbol: Symbol,
    /// The name qualified by crate, package or module, in the language's
    /// own notation (`app::model::User`, `pkg.models.User`,
    /// `src/models:User`).
    pub qualified_name: String,
    /// The innermost module group containing the declaration.
    pub group: String,
}

/// A name from outside the repository (a dependency or a standard library),
/// known only by the path the source uses for it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct External {
    pub id: String,
    pub language: SourceLanguage,
    /// The crate, package or top-level module (`serde`, `react`, `numpy`).
    pub library: String,
    pub path: Vec<String>,
    /// Part of the language's standard library or runtime.
    pub standard: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum RelationshipKind {
    Generalization,
    Realization,
    Association,
    Dependency,
    Composition,
    Aggregation,
}

impl RelationshipKind {
    fn tag(self) -> &'static str {
        match self {
            Self::Generalization => "generalization",
            Self::Realization => "realization",
            Self::Association => "association",
            Self::Dependency => "dependency",
            Self::Composition => "composition",
            Self::Aggregation => "aggregation",
        }
    }
}

/// Whether an edge comes from a declaration (a supertype, a field or
/// signature type, an import) or was inferred from code in a body.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum Provenance {
    Declared,
    Inferred,
}

/// Where in the source a relationship is established.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Evidence {
    /// `None` for an import.
    #[ts(optional = nullable)]
    pub kind: Option<ReferenceKind>,
    #[ts(optional = nullable)]
    pub member: Option<String>,
    pub span: SourceSpan,
}

/// A directed edge between two declarations, or from a declaration to an
/// external placeholder. Identical semantic edges are merged and keep every
/// evidence site.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Relationship {
    pub id: String,
    pub kind: RelationshipKind,
    pub source: String,
    /// A symbol identifier, or an external identifier when `external`.
    pub target: String,
    pub external: bool,
    /// The role: a field or variant name for an association.
    #[ts(optional = nullable)]
    pub label: Option<String>,
    pub provenance: Provenance,
    pub evidence: Vec<Evidence>,
}

/// The analyzed architecture of one snapshot.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Architecture {
    pub files: Vec<AnalyzedFile>,
    pub groups: Vec<Group>,
    pub symbols: Vec<ModelSymbol>,
    /// Rust `impl` blocks whose type is not a declaration of this snapshot
    /// (or could not be resolved); they are evidence without an owner.
    pub impls: Vec<ImplBlock>,
    pub externals: Vec<External>,
    pub relationships: Vec<Relationship>,
    pub diagnostics: Vec<Diagnostic>,
}

/// A source file to analyze. `path` is the repository path; files are
/// numbered by their position, which must match the `file` of their model.
pub struct InputFile {
    pub path: String,
    pub model: FileModel,
}

/// Everything resolution reads: extracted files and the manifests that
/// describe project boundaries (`Cargo.toml`, `package.json`,
/// `tsconfig.json`), as data.
#[derive(Default)]
pub struct ProjectInput {
    pub files: Vec<InputFile>,
    pub manifests: BTreeMap<String, Vec<u8>>,
}

/// Whether a repository path is a manifest resolution reads.
pub fn is_manifest(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    name == "Cargo.toml"
        || name == "package.json"
        || (name.starts_with("tsconfig") && name.ends_with(".json"))
        || (name.starts_with("jsconfig") && name.ends_with(".json"))
}

/// Builds the architecture of a snapshot from its extracted files.
pub fn build(input: &ProjectInput) -> Architecture {
    let mut resolutions = Vec::new();
    for language in [
        SourceLanguage::Rust,
        SourceLanguage::Python,
        SourceLanguage::JavaScript,
        SourceLanguage::TypeScript,
    ] {
        let files: Vec<u32> = input
            .files
            .iter()
            .enumerate()
            .filter(|(_, file)| same_family(file.model.language, language))
            .filter_map(|(index, _)| u32::try_from(index).ok())
            .collect();
        if files.is_empty() || language == SourceLanguage::TypeScript {
            // JavaScript and TypeScript resolve together.
            continue;
        }
        resolutions.push(match language {
            SourceLanguage::Rust => resolve::rust::resolve(input, &files),
            SourceLanguage::Python => resolve::python::resolve(input, &files),
            SourceLanguage::JavaScript | SourceLanguage::TypeScript => {
                resolve::javascript::resolve(input, &files)
            }
        });
    }
    assemble(input, resolutions)
}

fn same_family(language: SourceLanguage, family: SourceLanguage) -> bool {
    match family {
        SourceLanguage::JavaScript | SourceLanguage::TypeScript => matches!(
            language,
            SourceLanguage::JavaScript | SourceLanguage::TypeScript
        ),
        other => language == other,
    }
}

/// How references from an attached impl block map onto its type.
struct Attachment {
    symbol: String,
    member_prefix: Option<String>,
}

fn assemble(input: &ProjectInput, resolutions: Vec<LanguageResolution>) -> Architecture {
    let mut architecture = Architecture::default();
    let mut module_of_file: HashMap<u32, String> = HashMap::new();
    let mut group_of_module: HashMap<String, String> = HashMap::new();
    let mut qualified: HashMap<String, String> = HashMap::new();
    let mut attachments: HashMap<String, Attachment> = HashMap::new();
    let mut attached_to: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut targets: Vec<(u32, usize, Vec<Target>)> = Vec::new();
    let mut imports = Vec::new();
    let mut groups: BTreeMap<String, Group> = BTreeMap::new();

    for resolution in resolutions {
        for group in resolution.groups {
            groups.entry(group.id.clone()).or_insert(group);
        }
        for module in resolution.modules {
            module_of_file.insert(module.file, module.id.clone());
            qualified.insert(module.id.clone(), module.qualified.clone());
            let group_id = format!("module:{}", module.id);
            group_of_module.insert(module.id.clone(), group_id.clone());
            let file = &input.files[module.file as usize];
            groups.insert(
                group_id.clone(),
                Group {
                    id: group_id,
                    kind: GroupKind::Module,
                    label: module.name.clone(),
                    parent: module.container.clone(),
                    module: Some(module.id.clone()),
                    language: Some(file.model.language),
                },
            );
            let (length, lines) = (file.model.length, file.model.lines);
            architecture.symbols.push(ModelSymbol {
                symbol: Symbol {
                    id: module.id.clone(),
                    language: file.model.language,
                    kind: SymbolKind::Module,
                    name: module.name,
                    scope: Vec::new(),
                    parent: None,
                    signature: module.signature,
                    visibility: Visibility::Public,
                    visibility_modifier: None,
                    modifiers: Vec::new(),
                    stereotypes: Vec::new(),
                    is_abstract: false,
                    type_parameters: Vec::new(),
                    attributes: Vec::new(),
                    spans: vec![SourceSpan {
                        file: module.file,
                        start: 0,
                        end: length,
                        start_line: 1,
                        end_line: lines.max(1),
                    }],
                    documentation: file.model.documentation.clone(),
                    members: Vec::new(),
                    completeness: if file.model.status == AnalysisStatus::Complete {
                        super::model::Completeness::Complete
                    } else {
                        super::model::Completeness::Partial
                    },
                },
                qualified_name: module.qualified,
                group: String::new(),
            });
        }
        qualified.extend(resolution.qualified);
        for (impl_id, symbol) in resolution.attachments {
            attached_to.entry(symbol).or_default().push(impl_id);
        }
        targets.extend(resolution.references);
        imports.extend(resolution.imports);
        architecture.diagnostics.extend(resolution.diagnostics);
    }

    // Files and extracted symbols, with top-level declarations owned by their
    // file's module.
    for (index, file) in input.files.iter().enumerate() {
        let index = u32::try_from(index).unwrap_or(u32::MAX);
        let module = module_of_file.get(&index).cloned().unwrap_or_default();
        architecture.files.push(AnalyzedFile {
            path: file.path.clone(),
            language: file.model.language,
            status: file.model.status,
            module: module.clone(),
        });
        architecture
            .diagnostics
            .extend(file.model.diagnostics.iter().cloned());
        for symbol in &file.model.symbols {
            let mut symbol = symbol.clone();
            if symbol.parent.is_none() && !module.is_empty() {
                symbol.parent = Some(module.clone());
            }
            if matches!(symbol.kind, SymbolKind::Module | SymbolKind::Namespace) {
                let group_id = format!("module:{}", symbol.id);
                group_of_module.insert(symbol.id.clone(), group_id.clone());
                groups.insert(
                    group_id.clone(),
                    Group {
                        id: group_id,
                        kind: GroupKind::Module,
                        label: symbol.name.clone(),
                        parent: symbol
                            .parent
                            .as_ref()
                            .map(|parent| format!("module:{parent}")),
                        module: Some(symbol.id.clone()),
                        language: Some(symbol.language),
                    },
                );
            }
            let qualified_name = qualified
                .get(&symbol.id)
                .cloned()
                .unwrap_or_else(|| symbol.name.clone());
            architecture.symbols.push(ModelSymbol {
                symbol,
                qualified_name,
                group: String::new(),
            });
        }
    }

    // Attach Rust impl blocks to their types.
    let impls: HashMap<&str, &ImplBlock> = input
        .files
        .iter()
        .flat_map(|file| file.model.impls.iter())
        .map(|block| (block.id.as_str(), block))
        .collect();
    let position: HashMap<String, usize> = architecture
        .symbols
        .iter()
        .enumerate()
        .map(|(index, symbol)| (symbol.symbol.id.clone(), index))
        .collect();
    for (symbol_id, impl_ids) in &attached_to {
        let Some(&index) = position.get(symbol_id) else {
            continue;
        };
        let target = &mut architecture.symbols[index].symbol;
        let mut seen = Occurrences::default();
        for member in &target.members {
            seen.unique(member.id.clone());
        }
        for impl_id in impl_ids {
            let Some(block) = impls.get(impl_id.as_str()) else {
                continue;
            };
            target.spans.push(block.span);
            let prefix = block.trait_path.as_ref().map(|_| {
                let label = block
                    .signature
                    .split_once(" for ")
                    .map_or(block.signature.as_str(), |(head, _)| head);
                seen.unique(tagged("impl", label.trim_start_matches("impl").trim()))
            });
            for member in &block.members {
                let id = match &prefix {
                    Some(prefix) => format!("{prefix}/{}", member.id),
                    None => seen.unique(member.id.clone()),
                };
                target.members.push(Member {
                    id,
                    ..member.clone()
                });
            }
            if block.completeness != super::model::Completeness::Complete {
                target.completeness = super::model::Completeness::Partial;
            }
            attachments.insert(
                impl_id.clone(),
                Attachment {
                    symbol: symbol_id.clone(),
                    member_prefix: prefix,
                },
            );
        }
    }
    for block in impls.values() {
        if !attachments.contains_key(&block.id) {
            architecture.impls.push((*block).clone());
        }
    }
    architecture.impls.sort_by(|a, b| a.id.cmp(&b.id));

    // Every symbol belongs to the innermost enclosing module group.
    let parents: HashMap<String, Option<String>> = architecture
        .symbols
        .iter()
        .map(|s| (s.symbol.id.clone(), s.symbol.parent.clone()))
        .collect();
    for symbol in &mut architecture.symbols {
        let mut current = Some(symbol.symbol.id.clone());
        let mut depth = 0;
        while let Some(id) = current {
            if let Some(group) = group_of_module.get(&id) {
                symbol.group = group.clone();
                break;
            }
            current = parents.get(&id).cloned().flatten();
            depth += 1;
            if depth > 256 {
                break;
            }
        }
    }
    architecture.groups = groups.into_values().collect();

    // Relationships.
    let mut builder = RelationshipBuilder::default();
    for (file, index, resolved) in targets {
        let Some(reference) = input
            .files
            .get(file as usize)
            .and_then(|f| f.model.references.get(index))
        else {
            continue;
        };
        let (source, member) = match attachments.get(&reference.from) {
            Some(attachment) => (
                attachment.symbol.clone(),
                reference
                    .member
                    .as_ref()
                    .map(|member| match &attachment.member_prefix {
                        Some(prefix) => format!("{prefix}/{member}"),
                        None => member.clone(),
                    }),
            ),
            None if impls.contains_key(reference.from.as_str()) => continue,
            None => (reference.from.clone(), reference.member.clone()),
        };
        let kind = match reference.kind {
            ReferenceKind::Extends => RelationshipKind::Generalization,
            ReferenceKind::Implements => RelationshipKind::Realization,
            ReferenceKind::Field => RelationshipKind::Association,
            _ => RelationshipKind::Dependency,
        };
        let label = (kind == RelationshipKind::Association)
            .then(|| member.as_ref().map(|m| member_name(m)))
            .flatten();
        let provenance = match reference.kind {
            ReferenceKind::Use | ReferenceKind::Construction | ReferenceKind::Call => {
                Provenance::Inferred
            }
            _ => Provenance::Declared,
        };
        for target in resolved {
            builder.add(
                &mut architecture.externals,
                kind,
                &source,
                target,
                label.clone(),
                provenance,
                Evidence {
                    kind: Some(reference.kind),
                    member: member.clone(),
                    span: reference.span,
                },
            );
        }
    }
    for (module, resolved, span) in imports {
        for target in resolved {
            builder.add(
                &mut architecture.externals,
                RelationshipKind::Dependency,
                &module,
                target,
                None,
                Provenance::Declared,
                Evidence {
                    kind: None,
                    member: None,
                    span,
                },
            );
        }
    }
    architecture.relationships = builder.finish();
    architecture.externals.sort_by(|a, b| a.id.cmp(&b.id));
    architecture
}

/// The member's own name from its identifier (`field:name~2` is `name`).
fn member_name(id: &str) -> String {
    let last = id.rsplit('/').next().unwrap_or(id);
    let name = last.split_once(':').map_or(last, |(_, name)| name);
    let name = name.split('~').next().unwrap_or(name);
    percent_decode(name)
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' && index + 2 < bytes.len() {
            if let Ok(value) = u8::from_str_radix(&text[index + 1..index + 3], 16) {
                out.push(value);
                index += 3;
                continue;
            }
        }
        out.push(bytes[index]);
        index += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[derive(Default)]
struct RelationshipBuilder {
    edges: BTreeMap<String, Relationship>,
    externals: HashMap<String, ()>,
}

impl RelationshipBuilder {
    #[allow(clippy::too_many_arguments)]
    fn add(
        &mut self,
        externals: &mut Vec<External>,
        kind: RelationshipKind,
        source: &str,
        target: Target,
        label: Option<String>,
        provenance: Provenance,
        evidence: Evidence,
    ) {
        let (target_id, external) = match target {
            Target::Symbol(id) => (id, false),
            Target::External(key) => {
                let id = format!(
                    "external:{}:{}",
                    language_tag(key.language),
                    key.path.join("/")
                );
                if self.externals.insert(id.clone(), ()).is_none() {
                    externals.push(External {
                        id: id.clone(),
                        language: key.language,
                        library: key.library,
                        path: key.path,
                        standard: key.standard,
                    });
                }
                (id, true)
            }
        };
        if !external && target_id == source {
            return;
        }
        let id = format!(
            "{}|{source}|{target_id}|{}",
            kind.tag(),
            label.as_deref().unwrap_or("")
        );
        let edge = self
            .edges
            .entry(id.clone())
            .or_insert_with(|| Relationship {
                id,
                kind,
                source: source.to_owned(),
                target: target_id,
                external,
                label,
                provenance,
                evidence: Vec::new(),
            });
        if provenance == Provenance::Declared {
            edge.provenance = Provenance::Declared;
        }
        if !edge.evidence.contains(&evidence) {
            edge.evidence.push(evidence);
        }
    }

    fn finish(self) -> Vec<Relationship> {
        self.edges.into_values().collect()
    }
}

fn language_tag(language: SourceLanguage) -> &'static str {
    match language {
        SourceLanguage::Rust => "rust",
        SourceLanguage::Python => "python",
        SourceLanguage::JavaScript | SourceLanguage::TypeScript => "js",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::extract_file;
    use crate::analysis::model::DiagnosticCode;
    use crate::analysis::parse::Grammar;

    fn project(files: &[(&str, &str)]) -> ProjectInput {
        let mut input = ProjectInput::default();
        for (path, text) in files {
            if is_manifest(path) {
                input
                    .manifests
                    .insert((*path).to_owned(), text.as_bytes().to_vec());
                continue;
            }
            let grammar = Grammar::for_path(path).expect("supported");
            let file = u32::try_from(input.files.len()).unwrap();
            let model = extract_file(file, path.as_bytes(), text.as_bytes(), grammar, || false);
            input.files.push(InputFile {
                path: (*path).to_owned(),
                model,
            });
        }
        input
    }

    #[test]
    fn terminates_on_cyclic_reexports_and_self_referential_packages() {
        let input = project(&[
            ("Cargo.toml", "[package]\nname = \"c\"\n"),
            ("src/lib.rs", "mod a;\nmod b;\npub struct S { z: crate::a::Z }\n"),
            ("src/a.rs", "pub use crate::b::Z;\n"),
            ("src/b.rs", "pub use crate::a::Z;\n"),
            ("p/__init__.py", ""),
            ("p/a.py", "from .b import y\n"),
            ("p/b.py", "from .a import y\n"),
            ("p/c.py", "from .a import y\n\nclass C(y):\n    pass\n"),
            ("loop/package.json", r#"{ "name": "loop", "main": "." }"#),
            ("a.ts", "export { x } from \"./b\";\n"),
            ("b.ts", "export { x } from \"./a\";\n"),
            ("c.ts", "import { x } from \"./a\";\nimport l from \"loop\";\nexport class C extends x {}\n"),
        ]);
        let architecture = build(&input);
        let unresolved = |needle: &str| {
            architecture
                .diagnostics
                .iter()
                .any(|d| d.code == DiagnosticCode::Unresolved && d.message.contains(needle))
        };
        assert!(unresolved("crate::a::Z"));
        assert!(unresolved(".a.y"));
        assert!(unresolved("x from \"./a\""));
        // The package that names itself as its entry is left to the
        // ecosystem rather than resolved.
        assert!(architecture
            .externals
            .iter()
            .any(|e| e.library == "loop" && !e.standard));
        assert!(architecture
            .relationships
            .iter()
            .all(|r| r.kind != RelationshipKind::Generalization));
    }

    #[test]
    fn reports_declarations_from_two_modules_as_ambiguous() {
        let input = project(&[
            ("a.ts", "export class Shape {}\n"),
            ("b.ts", "export class Shape {}\n"),
            (
                "index.ts",
                "export * from \"./a\";\nexport * from \"./b\";\n",
            ),
            (
                "use.ts",
                "import { Shape } from \"./index\";\nexport class Circle extends Shape {}\n",
            ),
        ]);
        let architecture = build(&input);
        assert!(architecture
            .diagnostics
            .iter()
            .any(|d| d.code == DiagnosticCode::Ambiguous && d.message.contains("Shape")));
        assert!(architecture
            .relationships
            .iter()
            .all(|r| r.kind != RelationshipKind::Generalization));
    }
}
