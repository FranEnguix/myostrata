//! Language detection and bounded parsing.

use serde::{Deserialize, Serialize};
use tree_sitter::{Node, ParseOptions, ParseState, Parser, Tree};
use ts_rs::TS;

/// A language with a bundled grammar. JSX and TSX use their own grammars.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum SourceLanguage {
    Rust,
    Python,
    JavaScript,
    TypeScript,
}

/// The grammar variant used to parse a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Grammar {
    Rust,
    Python,
    JavaScript,
    TypeScript,
    Tsx,
}

impl Grammar {
    /// Chooses the grammar from a repository path's extension. The JavaScript
    /// grammar also parses JSX.
    pub fn for_path(path: &str) -> Option<Self> {
        let name = path.rsplit('/').next().unwrap_or(path);
        let (_, extension) = name.rsplit_once('.')?;
        match extension.to_ascii_lowercase().as_str() {
            "rs" => Some(Self::Rust),
            "py" | "pyi" => Some(Self::Python),
            "js" | "jsx" | "mjs" | "cjs" => Some(Self::JavaScript),
            "ts" | "mts" | "cts" => Some(Self::TypeScript),
            "tsx" => Some(Self::Tsx),
            _ => None,
        }
    }

    pub fn language(self) -> SourceLanguage {
        match self {
            Self::Rust => SourceLanguage::Rust,
            Self::Python => SourceLanguage::Python,
            Self::JavaScript => SourceLanguage::JavaScript,
            Self::TypeScript | Self::Tsx => SourceLanguage::TypeScript,
        }
    }

    fn ts_language(self) -> tree_sitter::Language {
        match self {
            Self::Rust => tree_sitter_rust::LANGUAGE.into(),
            Self::Python => tree_sitter_python::LANGUAGE.into(),
            Self::JavaScript => tree_sitter_javascript::LANGUAGE.into(),
            Self::TypeScript => tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
            Self::Tsx => tree_sitter_typescript::LANGUAGE_TSX.into(),
        }
    }
}

/// A parsed file. `has_errors` is set when the tree contains `ERROR` or
/// `MISSING` nodes; declarations outside those regions remain usable.
pub struct Parsed {
    pub tree: Tree,
    pub has_errors: bool,
}

/// Parses `source`, giving up when `should_stop` returns true (cancellation or
/// a time budget). Returns `None` if parsing was stopped or failed.
pub fn parse(
    grammar: Grammar,
    source: &[u8],
    mut should_stop: impl FnMut() -> bool,
) -> Option<Parsed> {
    if should_stop() {
        return None;
    }
    let mut parser = Parser::new();
    parser.set_language(&grammar.ts_language()).ok()?;
    let mut progress = |_: &ParseState| {
        if should_stop() {
            std::ops::ControlFlow::Break(())
        } else {
            std::ops::ControlFlow::Continue(())
        }
    };
    let options = ParseOptions::new().progress_callback(&mut progress);
    let len = source.len();
    let tree = parser.parse_with_options(
        &mut |offset, _| if offset < len { &source[offset..] } else { &[] },
        None,
        Some(options),
    )?;
    let has_errors = tree.root_node().has_error();
    Some(Parsed { tree, has_errors })
}

/// Syntax trees nested deeper than this are not analyzed. Extraction walks
/// declarations and name paths recursively; this bound keeps that recursion
/// well inside [`EXTRACTION_STACK_BYTES`] for any input.
pub const MAX_TREE_DEPTH: usize = 1024;

/// Stack size of the threads that extract and resolve files.
pub const EXTRACTION_STACK_BYTES: usize = 64 * 1024 * 1024;

/// Whether any node lies deeper than `limit` below the root. Iterative, so
/// it is safe on arbitrarily nested input.
pub fn exceeds_depth(tree: &Tree, limit: usize) -> bool {
    let mut cursor = tree.walk();
    let mut depth = 0usize;
    loop {
        if cursor.goto_first_child() {
            depth += 1;
            if depth > limit {
                return true;
            }
            continue;
        }
        loop {
            if cursor.goto_next_sibling() {
                break;
            }
            if !cursor.goto_parent() {
                return false;
            }
            depth -= 1;
        }
    }
}

/// Byte ranges of `ERROR` and `MISSING` nodes, for partial-analysis diagnostics.
pub fn error_ranges(tree: &Tree) -> Vec<std::ops::Range<usize>> {
    let mut out = Vec::new();
    let mut stack = vec![tree.root_node()];
    while let Some(node) = stack.pop() {
        if node.is_error() || node.is_missing() {
            out.push(node.byte_range());
            continue;
        }
        if !node.has_error() {
            continue;
        }
        let mut cursor = node.walk();
        let children: Vec<Node<'_>> = node.children(&mut cursor).collect();
        stack.extend(children.into_iter().rev());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chooses_grammars_by_extension() {
        assert_eq!(Grammar::for_path("src/lib.rs"), Some(Grammar::Rust));
        assert_eq!(Grammar::for_path("pkg/mod.PYI"), Some(Grammar::Python));
        assert_eq!(Grammar::for_path("a/b.jsx"), Some(Grammar::JavaScript));
        assert_eq!(Grammar::for_path("a/b.cts"), Some(Grammar::TypeScript));
        assert_eq!(Grammar::for_path("a/b.tsx"), Some(Grammar::Tsx));
        assert_eq!(Grammar::for_path("README"), None);
        assert_eq!(Grammar::for_path("notes.md"), None);
    }

    #[test]
    fn parses_every_bundled_grammar() {
        let samples: [(Grammar, &str); 5] = [
            (
                Grammar::Rust,
                "pub struct A { x: u8 }\nimpl A { fn f(&self) {} }\n",
            ),
            (
                Grammar::Python,
                "class A:\n    def f(self):\n        return 1\n",
            ),
            (
                Grammar::JavaScript,
                "export class A { #x = 1; f() { return <b>{this.#x}</b>; } }\n",
            ),
            (
                Grammar::TypeScript,
                "interface I { f(): void }\nclass A implements I { f() {} }\n",
            ),
            (
                Grammar::Tsx,
                "const C = (p: { n: string }) => <div>{p.n}</div>;\n",
            ),
        ];
        for (grammar, source) in samples {
            let parsed = parse(grammar, source.as_bytes(), || false).unwrap();
            assert!(!parsed.has_errors, "{grammar:?} reported errors");
        }
    }

    #[test]
    fn reports_error_regions_and_keeps_valid_code() {
        let parsed = parse(
            Grammar::Rust,
            b"struct Ok;\nfn broken( {\nstruct Fine;\n",
            || false,
        )
        .unwrap();
        assert!(parsed.has_errors);
        assert!(!error_ranges(&parsed.tree).is_empty());
        let root = parsed.tree.root_node();
        assert_eq!(root.child(0).unwrap().kind(), "struct_item");
    }

    #[test]
    fn stops_when_asked() {
        let source = "fn f() {}\n".repeat(50_000);
        assert!(parse(Grammar::Rust, source.as_bytes(), || true).is_none());
    }
}
