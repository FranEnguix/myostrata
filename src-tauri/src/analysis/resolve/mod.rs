//! Name resolution within one snapshot, per language. Each resolver builds the
//! module structure from the files and manifests present, then resolves every
//! reference and import from the scope where it is written. A name that
//! cannot be resolved deterministically stays unresolved: there is no global
//! lookup by unqualified name, and two equally plausible targets are not
//! guessed between.

pub mod javascript;
pub mod python;
pub mod rust;

use std::collections::HashMap;

use super::architecture::Group;
use super::model::{Diagnostic, DiagnosticCode, SourceSpan};
use super::parse::SourceLanguage;

/// How deep alias, import and re-export chains are followed.
pub(super) const MAX_DEPTH: usize = 32;

/// What a reference or import resolves to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    Symbol(String),
    External(ExternalKey),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExternalKey {
    pub language: SourceLanguage,
    pub library: String,
    pub path: Vec<String>,
    pub standard: bool,
}

/// A file's module, as the resolver identified it.
pub struct ModuleInfo {
    pub file: u32,
    /// The module symbol's identifier (`<path>#`).
    pub id: String,
    pub name: String,
    pub qualified: String,
    pub signature: String,
    /// The crate, package or directory group containing the module.
    pub container: Option<String>,
}

/// Everything one language's resolver contributes to the architecture.
#[derive(Default)]
pub struct LanguageResolution {
    pub modules: Vec<ModuleInfo>,
    pub groups: Vec<Group>,
    /// Qualified names of extracted symbols.
    pub qualified: HashMap<String, String>,
    /// `(file, reference index, targets)`; an empty list is unresolved.
    pub references: Vec<(u32, usize, Vec<Target>)>,
    /// `(module symbol, targets, import span)`.
    pub imports: Vec<(String, Vec<Target>, SourceSpan)>,
    /// `(impl block, type symbol)` for Rust impls whose type resolved.
    pub attachments: Vec<(String, String)>,
    pub diagnostics: Vec<Diagnostic>,
}

impl LanguageResolution {
    pub(super) fn unresolved(&mut self, name: &str, span: SourceSpan) {
        self.diagnostics.push(Diagnostic {
            code: DiagnosticCode::Unresolved,
            message: format!("`{name}` could not be resolved in this snapshot"),
            span: Some(span),
        });
    }

    pub(super) fn ambiguous(&mut self, name: &str, span: SourceSpan) {
        self.diagnostics.push(Diagnostic {
            code: DiagnosticCode::Ambiguous,
            message: format!("`{name}` matches several declarations; no relationship is drawn"),
            span: Some(span),
        });
    }
}

/// The identifier of the scope enclosing an identifier: everything before the
/// last `/` after the path separator, or `None` at file level.
pub(super) fn parent_id(id: &str) -> Option<&str> {
    let (_, chain) = id.split_once('#')?;
    let cut = chain.rfind('/')?;
    Some(&id[..id.len() - chain.len() + cut])
}

/// The file-module identifier for an identifier (`src/a.rs#…` gives
/// `src/a.rs#`).
pub(super) fn file_module_id(id: &str) -> &str {
    match id.find('#') {
        Some(index) => &id[..=index],
        None => id,
    }
}

/// Normalizes a `/`-separated path, resolving `.` and `..`. Returns `None` if
/// it climbs above the repository root.
pub(super) fn normalize(path: &str) -> Option<String> {
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            part => parts.push(part),
        }
    }
    Some(parts.join("/"))
}

/// The directory of a repository path (`""` at the root).
pub(super) fn directory(path: &str) -> &str {
    path.rfind('/').map_or("", |index| &path[..index])
}

pub(super) fn join(directory: &str, relative: &str) -> String {
    if directory.is_empty() {
        relative.to_owned()
    } else {
        format!("{directory}/{relative}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_enclosing_scopes() {
        assert_eq!(parent_id("src/a.rs#mod:m/struct:S"), Some("src/a.rs#mod:m"));
        assert_eq!(parent_id("src/a.rs#struct:S"), None);
        assert_eq!(
            parent_id("src/a/b.rs#class:A/class:B~2"),
            Some("src/a/b.rs#class:A")
        );
        assert_eq!(file_module_id("src/a.rs#mod:m/fn:f"), "src/a.rs#");
    }

    #[test]
    fn normalizes_relative_paths() {
        assert_eq!(normalize("src/./a/../b.ts").as_deref(), Some("src/b.ts"));
        assert_eq!(normalize("../x"), None);
        assert_eq!(directory("src/a.rs"), "src");
        assert_eq!(directory("a.rs"), "");
        assert_eq!(join("", "b"), "b");
    }
}
