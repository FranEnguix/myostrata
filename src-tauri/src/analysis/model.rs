//! The language-independent declaration model extracted from one file.
//!
//! Extraction records what the source declares, exactly as written. Names in
//! references and imports are not resolved here: resolution runs later over a
//! whole snapshot, so that a changed file can change how others resolve.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::parse::SourceLanguage;

/// A byte range of one analyzed file (end exclusive) and the 1-based lines it
/// covers. `file` indexes the snapshot's analyzed files.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct SourceSpan {
    pub file: u32,
    pub start: u32,
    pub end: u32,
    pub start_line: u32,
    pub end_line: u32,
}

/// What a declaration is. Language-specific flavors (a Python enum, a
/// dataclass, a protocol) are stereotypes on top of the kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum SymbolKind {
    Module,
    Namespace,
    Struct,
    Enum,
    Union,
    Trait,
    Class,
    Interface,
    TypeAlias,
    Function,
    Constant,
    Static,
    Variable,
}

impl SymbolKind {
    /// Short tag used inside identifiers.
    pub fn tag(self) -> &'static str {
        match self {
            Self::Module => "mod",
            Self::Namespace => "namespace",
            Self::Struct => "struct",
            Self::Enum => "enum",
            Self::Union => "union",
            Self::Trait => "trait",
            Self::Class => "class",
            Self::Interface => "interface",
            Self::TypeAlias => "type",
            Self::Function => "fn",
            Self::Constant => "const",
            Self::Static => "static",
            Self::Variable => "var",
        }
    }

    /// Kinds shown as their own component rather than as a row of a module.
    pub fn is_type_like(self) -> bool {
        matches!(
            self,
            Self::Struct
                | Self::Enum
                | Self::Union
                | Self::Trait
                | Self::Class
                | Self::Interface
                | Self::TypeAlias
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum MemberKind {
    Field,
    Variant,
    Method,
    Constructor,
    Getter,
    Setter,
    /// A Python `@property` or a TypeScript property signature.
    Property,
    AssociatedType,
    Constant,
    IndexSignature,
    CallSignature,
}

impl MemberKind {
    pub fn tag(self) -> &'static str {
        match self {
            Self::Field => "field",
            Self::Variant => "variant",
            Self::Method => "fn",
            Self::Constructor => "constructor",
            Self::Getter => "get",
            Self::Setter => "set",
            Self::Property => "property",
            Self::AssociatedType => "type",
            Self::Constant => "const",
            Self::IndexSignature => "index",
            Self::CallSignature => "call",
        }
    }
}

/// Visibility in UML terms. The modifier as written in the source is kept
/// beside it, because languages do not map one to one onto UML: Rust
/// `pub(crate)` is `Restricted`, and Python underscores are a convention,
/// not access control.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum Visibility {
    Public,
    Private,
    Protected,
    Restricted,
    Conventional,
}

/// Whether a declaration was read from syntactically valid source.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum Completeness {
    Complete,
    /// The declaration contains a parse error; valid parts are kept.
    Partial,
}

/// A declaration with its own identity: a type, module, function or value.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, rename = "CodeSymbol")]
pub struct Symbol {
    /// Deterministic within the snapshot: path, enclosing scopes, kind, name
    /// and, for repeated declarations, an occurrence number.
    pub id: String,
    pub language: SourceLanguage,
    pub kind: SymbolKind,
    pub name: String,
    /// Names of the enclosing named scopes inside the file (inline modules,
    /// namespaces, classes), outermost first.
    pub scope: Vec<String>,
    /// Identifier of the enclosing symbol, if any (an inline module, an
    /// outer class). Top-level declarations belong to the file's module.
    #[ts(optional = nullable)]
    pub parent: Option<String>,
    /// The declaration header as written, whitespace collapsed.
    pub signature: String,
    pub visibility: Visibility,
    #[ts(optional = nullable)]
    pub visibility_modifier: Option<String>,
    pub modifiers: Vec<String>,
    pub stereotypes: Vec<String>,
    pub is_abstract: bool,
    pub type_parameters: Vec<String>,
    /// Attributes and decorators as written (`#[derive(Debug)]`, `@dataclass`).
    pub attributes: Vec<String>,
    pub spans: Vec<SourceSpan>,
    #[ts(optional = nullable)]
    pub documentation: Option<String>,
    pub members: Vec<Member>,
    pub completeness: Completeness,
}

/// A field, variant, method or other member of a symbol.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Member {
    /// Unique within the owner: kind, name and occurrence number.
    pub id: String,
    pub kind: MemberKind,
    pub name: String,
    pub signature: String,
    pub visibility: Visibility,
    #[ts(optional = nullable)]
    pub visibility_modifier: Option<String>,
    pub modifiers: Vec<String>,
    /// Class-scoped (UML underlined): `static`, a Rust function without
    /// `self`, a Python class or static method.
    pub is_static: bool,
    pub is_abstract: bool,
    pub attributes: Vec<String>,
    pub spans: Vec<SourceSpan>,
    #[ts(optional = nullable)]
    pub documentation: Option<String>,
    pub completeness: Completeness,
}

/// A Rust `impl` block. It is attached to its type during resolution, and
/// only when the type resolves; otherwise it stays separate evidence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ImplBlock {
    pub id: String,
    pub scope: Vec<String>,
    /// The implementing type's path as written, without generic arguments.
    pub self_type: Vec<String>,
    /// The implemented trait's path, for `impl Trait for Type`.
    #[ts(optional = nullable)]
    pub trait_path: Option<Vec<String>>,
    pub negative: bool,
    pub signature: String,
    pub type_parameters: Vec<String>,
    pub attributes: Vec<String>,
    #[ts(optional = nullable)]
    pub documentation: Option<String>,
    pub span: SourceSpan,
    pub members: Vec<Member>,
    pub completeness: Completeness,
}

/// A Rust `mod name;` declaration: the module's items are in another file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Submodule {
    /// The enclosing inline module, or `None` for the file.
    #[ts(optional = nullable)]
    pub scope: Option<String>,
    pub name: String,
    pub visibility: Visibility,
    #[ts(optional = nullable)]
    pub visibility_modifier: Option<String>,
    /// The file named by a `#[path = "…"]` attribute.
    #[ts(optional = nullable)]
    pub path_attribute: Option<String>,
    pub attributes: Vec<String>,
    #[ts(optional = nullable)]
    pub documentation: Option<String>,
    pub span: SourceSpan,
}

/// Why a declaration mentions another name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum ReferenceKind {
    /// Class or interface extension, Rust supertrait.
    Extends,
    /// TypeScript `implements`, Rust `impl Trait for Type`.
    Implements,
    /// The declared type of a field or property.
    Field,
    /// A parameter or return type.
    Signature,
    /// A generic bound or `where` clause.
    Bound,
    /// The target of a type alias.
    Alias,
    /// A type named inside a body.
    Use,
    /// A struct literal or `new` expression.
    Construction,
    /// A call through an explicit name or path.
    Call,
    Decorator,
}

/// A name a declaration mentions, unresolved.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Reference {
    /// The symbol or impl block that mentions the name.
    pub from: String,
    #[ts(optional = nullable)]
    pub member: Option<String>,
    pub kind: ReferenceKind,
    /// The path as written, split into segments (`crate::model::User` is
    /// `["crate", "model", "User"]`).
    pub path: Vec<String>,
    pub span: SourceSpan,
}

/// Where an import reads from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", tag = "type")]
#[ts(export)]
pub enum ImportSource {
    /// A Rust path prefix, such as `["crate", "model"]`; empty for a crate
    /// name imported on its own.
    Path { segments: Vec<String> },
    /// A Python module: `level` leading dots, then the dotted name.
    Python { level: u32, module: Vec<String> },
    /// A JavaScript or TypeScript module specifier string.
    Specifier { specifier: String },
}

/// What an import binds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", tag = "type")]
#[ts(export)]
pub enum ImportName {
    /// One named item.
    Item {
        name: String,
    },
    /// The module itself (Python `import a.b`, a side-effect JS import).
    Module,
    /// Every public name (`use a::*`, `from a import *`, `export * from`).
    Glob,
    Default,
    /// A namespace object (`import * as ns`, CommonJS `require`).
    Namespace,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Import {
    /// The scope that receives the binding: the identifier of an inline
    /// module or namespace, or `None` for the file itself.
    #[ts(optional = nullable)]
    pub scope: Option<String>,
    pub source: ImportSource,
    pub name: ImportName,
    #[ts(optional = nullable)]
    pub alias: Option<String>,
    /// Re-exported (`pub use`, `export ... from`).
    pub reexport: bool,
    pub span: SourceSpan,
}

/// A JavaScript or TypeScript export of a local binding under a name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Export {
    #[ts(optional = nullable)]
    pub scope: Option<String>,
    /// The exported name; `default` for a default export.
    pub name: String,
    /// The local binding, or `None` for an anonymous default expression.
    #[ts(optional = nullable)]
    pub local: Option<String>,
    pub span: SourceSpan,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum DiagnosticCode {
    /// The file contains syntax errors; declarations inside them are skipped.
    SyntaxError,
    /// A macro invocation at item level; its expansion is not analyzed.
    MacroNotExpanded,
    /// A construct the extractor recognizes but does not model.
    Unsupported,
    /// A declared reference or import that names nothing in the snapshot.
    Unresolved,
    /// A reference that matches several declarations equally well.
    Ambiguous,
    /// The file was not analyzed (unavailable content, a size or nesting
    /// limit, or a path that cannot be analyzed).
    NotAnalyzed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Diagnostic {
    pub code: DiagnosticCode,
    pub message: String,
    #[ts(optional = nullable)]
    pub span: Option<SourceSpan>,
}

/// Why a supported file has no (or only a partial) model.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum AnalysisStatus {
    Complete,
    /// Parsed with errors; declarations outside error regions are kept.
    Partial,
    /// Not valid UTF-8.
    NotUtf8,
    /// The parser gave up (cancellation or time budget).
    Stopped,
    /// Nested deeper than the analyzer's limit; not analyzed.
    TooDeep,
    /// Larger than the per-file analysis limit; not parsed.
    TooLarge,
    /// The content or path could not be read for analysis; a diagnostic
    /// gives the reason.
    Unavailable,
}

/// Everything extracted from one file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct FileModel {
    pub file: u32,
    pub language: SourceLanguage,
    pub status: AnalysisStatus,
    /// The file's size in bytes and lines.
    pub length: u32,
    pub lines: u32,
    /// File-level documentation (`//!`, a module docstring, a leading JSDoc
    /// `@file`/`@module` block).
    #[ts(optional = nullable)]
    pub documentation: Option<String>,
    pub symbols: Vec<Symbol>,
    pub impls: Vec<ImplBlock>,
    pub submodules: Vec<Submodule>,
    pub imports: Vec<Import>,
    pub exports: Vec<Export>,
    pub references: Vec<Reference>,
    pub diagnostics: Vec<Diagnostic>,
}

impl FileModel {
    pub fn empty(file: u32, language: SourceLanguage, status: AnalysisStatus) -> Self {
        Self {
            file,
            language,
            status,
            length: 0,
            lines: 0,
            documentation: None,
            symbols: Vec::new(),
            impls: Vec::new(),
            submodules: Vec::new(),
            imports: Vec::new(),
            exports: Vec::new(),
            references: Vec::new(),
            diagnostics: Vec::new(),
        }
    }

    /// Moves the model to another file number, as when a model extracted
    /// for one snapshot is reused in another. Identifiers carry the path, not
    /// the number, so only spans change.
    pub fn renumber(&mut self, file: u32) {
        if self.file == file {
            return;
        }
        self.file = file;
        let members = |members: &mut [Member]| {
            for member in members {
                member.spans.iter_mut().for_each(|s| s.file = file);
            }
        };
        for symbol in &mut self.symbols {
            symbol.spans.iter_mut().for_each(|s| s.file = file);
            members(&mut symbol.members);
        }
        for block in &mut self.impls {
            block.span.file = file;
            members(&mut block.members);
        }
        self.submodules.iter_mut().for_each(|m| m.span.file = file);
        self.imports.iter_mut().for_each(|i| i.span.file = file);
        self.exports.iter_mut().for_each(|e| e.span.file = file);
        self.references.iter_mut().for_each(|r| r.span.file = file);
        for diagnostic in &mut self.diagnostics {
            if let Some(span) = &mut diagnostic.span {
                span.file = file;
            }
        }
    }
}
