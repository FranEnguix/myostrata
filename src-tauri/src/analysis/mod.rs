//! Static architecture analysis: parsing supported source files with bundled
//! Tree-sitter grammars and extracting their declarations. Source is read as
//! data only; nothing is executed, expanded or imported.

pub mod architecture;
pub mod disk_cache;
mod javascript;
pub mod model;
pub mod parse;
mod python;
mod resolve;
mod rust;
pub mod snapshot;
mod syntax;

#[cfg(test)]
pub(crate) mod golden;

use model::{AnalysisStatus, Diagnostic, DiagnosticCode, FileModel};
use parse::Grammar;
use syntax::{path_component, Context, Source};

/// At most this many syntax-error regions are reported per file.
const MAX_SYNTAX_DIAGNOSTICS: usize = 50;

/// Extracts the declarations of one file. `file` numbers the file within its
/// snapshot; `path` is its repository path. Parsing stops early, with a
/// `Stopped` model, when `should_stop` returns true.
pub fn extract_file(
    file: u32,
    path: &[u8],
    bytes: &[u8],
    grammar: Grammar,
    should_stop: impl FnMut() -> bool,
) -> FileModel {
    let language = grammar.language();
    let Ok(text) = std::str::from_utf8(bytes) else {
        return FileModel::empty(file, language, AnalysisStatus::NotUtf8);
    };
    let Some(parsed) = parse::parse(grammar, bytes, should_stop) else {
        return FileModel::empty(file, language, AnalysisStatus::Stopped);
    };
    let status = if parsed.has_errors {
        AnalysisStatus::Partial
    } else {
        AnalysisStatus::Complete
    };
    let mut model = FileModel::empty(file, language, status);
    model.length = u32::try_from(bytes.len()).unwrap_or(u32::MAX);
    let newlines = bytes.iter().filter(|&&b| b == b'\n').count();
    let trailing = bytes.last() == Some(&b'\n');
    let lines = if bytes.is_empty() || trailing {
        newlines
    } else {
        newlines + 1
    };
    model.lines = u32::try_from(lines.max(1)).unwrap_or(u32::MAX);
    if parse::exceeds_depth(&parsed.tree, parse::MAX_TREE_DEPTH) {
        model.status = AnalysisStatus::TooDeep;
        model.diagnostics.push(Diagnostic {
            code: DiagnosticCode::NotAnalyzed,
            message: format!(
                "Nested more than {} levels deep; the file is not analyzed",
                parse::MAX_TREE_DEPTH
            ),
            span: Some(file_start(file)),
        });
        return model;
    }
    let mut cx = Context::new(Source::new(text, file), path_component(path), model);
    let root = parsed.tree.root_node();
    match grammar {
        Grammar::Rust => rust::extract(&mut cx, root),
        Grammar::Python => python::extract(&mut cx, root),
        Grammar::JavaScript | Grammar::TypeScript | Grammar::Tsx => {
            javascript::extract(&mut cx, root);
        }
    }
    let errors = parse::error_ranges(&parsed.tree);
    let total = errors.len();
    for range in errors.into_iter().take(MAX_SYNTAX_DIAGNOSTICS) {
        let span = cx.src.span(range.start, range.end);
        cx.model.diagnostics.push(Diagnostic {
            code: DiagnosticCode::SyntaxError,
            message: "Syntax error; declarations in this region are not analyzed".to_owned(),
            span: Some(span),
        });
    }
    if total > MAX_SYNTAX_DIAGNOSTICS {
        cx.model.diagnostics.push(Diagnostic {
            code: DiagnosticCode::SyntaxError,
            message: format!(
                "{} more syntax errors are not listed",
                total - MAX_SYNTAX_DIAGNOSTICS
            ),
            span: Some(file_start(file)),
        });
    }
    cx.model
}

/// An empty span at the start of a file, for file-level diagnostics.
pub fn file_start(file: u32) -> model::SourceSpan {
    model::SourceSpan {
        file,
        start: 0,
        end: 0,
        start_line: 1,
        end_line: 1,
    }
}

#[cfg(test)]
mod tests {
    use super::model::{AnalysisStatus, SourceSpan, SymbolKind};
    use super::*;

    #[test]
    fn keeps_exact_offsets_with_a_bom_and_crlf() {
        let bytes = b"\xef\xbb\xbfpub struct WithBom;\r\n\r\nfn crlf() {}\r\n";
        let model = extract_file(3, b"src/a.rs", bytes, Grammar::Rust, || false);
        assert_eq!(model.status, AnalysisStatus::Complete);
        let first = &model.symbols[0];
        assert_eq!(
            first.spans,
            vec![SourceSpan {
                file: 3,
                start: 3,
                end: 22,
                start_line: 1,
                end_line: 1
            }]
        );
        let second = &model.symbols[1].spans[0];
        assert_eq!(second.start_line, 3);
        assert_eq!(
            &bytes[second.start as usize..second.end as usize],
            b"fn crlf() {}"
        );
    }

    #[test]
    fn identifiers_carry_the_escaped_path() {
        let model = extract_file(
            0,
            b"src/a#b.rs",
            b"mod m { struct S; }",
            Grammar::Rust,
            || false,
        );
        let ids: Vec<&str> = model.symbols.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, ["src/a%23b.rs#mod:m", "src/a%23b.rs#mod:m/struct:S"]);
        assert_eq!(model.symbols[1].kind, SymbolKind::Struct);
    }

    #[test]
    fn reports_invalid_utf8_and_stopped_parses() {
        let model = extract_file(0, b"a.rs", b"struct \xff;", Grammar::Rust, || false);
        assert_eq!(model.status, AnalysisStatus::NotUtf8);
        assert!(model.symbols.is_empty());
        let model = extract_file(0, b"a.rs", b"struct A;", Grammar::Rust, || true);
        assert_eq!(model.status, AnalysisStatus::Stopped);
    }
}
