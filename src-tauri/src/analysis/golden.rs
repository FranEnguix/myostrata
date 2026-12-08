//! Golden tests: each fixture under `fixtures/analysis` is extracted and
//! rendered to a stable text form, then compared with its `.golden` file.
//!
//! To accept an intended change, run the tests with
//! `MYOSTRATA_UPDATE_GOLDENS=1` and review the golden diff before committing.

use std::fmt::Write as _;
use std::path::PathBuf;

use super::extract_file;
use super::model::{
    Completeness, FileModel, ImportName, ImportSource, Member, SourceSpan, Symbol, Visibility,
};
use super::parse::Grammar;

fn lines(span: &SourceSpan) -> String {
    if span.start_line == span.end_line {
        format!("L{}", span.start_line)
    } else {
        format!("L{}-{}", span.start_line, span.end_line)
    }
}

fn spans(spans: &[SourceSpan]) -> String {
    spans.iter().map(lines).collect::<Vec<_>>().join(",")
}

fn visibility(visibility: Visibility, modifier: Option<&String>) -> String {
    let name = format!("{visibility:?}").to_lowercase();
    match modifier {
        Some(modifier) => format!("{name}({modifier})"),
        None => name,
    }
}

fn short(id: &str, path_id: &str) -> String {
    id.strip_prefix(path_id).unwrap_or(id).to_owned()
}

fn quoted(items: &[String]) -> String {
    items
        .iter()
        .map(|item| format!("{item:?}"))
        .collect::<Vec<_>>()
        .join(" ")
}

fn flags(
    out: &mut String,
    indent: &str,
    modifiers: &[String],
    attributes: &[String],
    doc: Option<&String>,
) {
    if !modifiers.is_empty() {
        let _ = writeln!(out, "{indent}modifiers: {}", modifiers.join(" "));
    }
    if !attributes.is_empty() {
        let _ = writeln!(out, "{indent}attributes: {}", quoted(attributes));
    }
    if let Some(doc) = doc {
        let _ = writeln!(out, "{indent}doc: {doc:?}");
    }
}

fn completeness(value: Completeness) -> &'static str {
    match value {
        Completeness::Complete => "",
        Completeness::Partial => " partial",
    }
}

fn member(out: &mut String, member: &Member) {
    let _ = writeln!(
        out,
        "  {} {} {}{}{}{} {}",
        member.id,
        visibility(member.visibility, member.visibility_modifier.as_ref()),
        spans(&member.spans),
        if member.is_static { " static" } else { "" },
        if member.is_abstract { " abstract" } else { "" },
        completeness(member.completeness),
        format_args!("{:?}", member.signature),
    );
    flags(
        out,
        "    ",
        &member.modifiers,
        &member.attributes,
        member.documentation.as_ref(),
    );
}

fn symbol(out: &mut String, symbol: &Symbol, path_id: &str) {
    let _ = writeln!(
        out,
        "symbol {} {} {}{}{} {:?}",
        short(&symbol.id, path_id),
        visibility(symbol.visibility, symbol.visibility_modifier.as_ref()),
        spans(&symbol.spans),
        if symbol.is_abstract { " abstract" } else { "" },
        completeness(symbol.completeness),
        symbol.signature,
    );
    if let Some(parent) = &symbol.parent {
        let _ = writeln!(out, "  parent: {}", short(parent, path_id));
    }
    if !symbol.stereotypes.is_empty() {
        let _ = writeln!(out, "  stereotypes: {}", symbol.stereotypes.join(" "));
    }
    if !symbol.type_parameters.is_empty() {
        let _ = writeln!(
            out,
            "  type-parameters: {}",
            quoted(&symbol.type_parameters)
        );
    }
    flags(
        out,
        "  ",
        &symbol.modifiers,
        &symbol.attributes,
        symbol.documentation.as_ref(),
    );
    for item in &symbol.members {
        member(out, item);
    }
}

/// Renders a file model in a stable, reviewable text form. Identifiers are
/// shown without the file path; spans as line ranges.
pub fn render(model: &FileModel, path_id: &str) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "status: {:?}", model.status);
    if let Some(doc) = &model.documentation {
        let _ = writeln!(out, "doc: {doc:?}");
    }
    for item in &model.symbols {
        symbol(&mut out, item, path_id);
    }
    for block in &model.impls {
        let _ = writeln!(
            out,
            "impl {} {}{}{} {:?}",
            short(&block.id, path_id),
            lines(&block.span),
            if block.negative { " negative" } else { "" },
            completeness(block.completeness),
            block.signature,
        );
        let _ = writeln!(
            out,
            "  self: {}{}",
            block.self_type.join("::"),
            block
                .trait_path
                .as_ref()
                .map(|t| format!(" trait: {}", t.join("::")))
                .unwrap_or_default()
        );
        if !block.type_parameters.is_empty() {
            let _ = writeln!(out, "  type-parameters: {}", quoted(&block.type_parameters));
        }
        flags(
            &mut out,
            "  ",
            &[],
            &block.attributes,
            block.documentation.as_ref(),
        );
        for item in &block.members {
            member(&mut out, item);
        }
    }
    for module in &model.submodules {
        let _ = writeln!(
            out,
            "submodule {} {} {}{}",
            module.name,
            visibility(module.visibility, module.visibility_modifier.as_ref()),
            lines(&module.span),
            module
                .path_attribute
                .as_ref()
                .map(|p| format!(" path: {p:?}"))
                .unwrap_or_default()
        );
        flags(
            &mut out,
            "  ",
            &[],
            &module.attributes,
            module.documentation.as_ref(),
        );
    }
    for import in &model.imports {
        let source = match &import.source {
            ImportSource::Path { segments } => format!("path {}", segments.join("::")),
            ImportSource::Python { level, module } => {
                format!("python {}{}", ".".repeat(*level as usize), module.join("."))
            }
            ImportSource::Specifier { specifier } => format!("module {specifier:?}"),
        };
        let name = match &import.name {
            ImportName::Item { name } => format!("item {name}"),
            ImportName::Module => "module".to_owned(),
            ImportName::Glob => "glob".to_owned(),
            ImportName::Default => "default".to_owned(),
            ImportName::Namespace => "namespace".to_owned(),
        };
        let _ = writeln!(
            out,
            "import {source} {name}{}{}{} {}",
            import
                .alias
                .as_ref()
                .map(|a| format!(" as {a}"))
                .unwrap_or_default(),
            if import.reexport { " reexport" } else { "" },
            import
                .scope
                .as_ref()
                .map(|s| format!(" in {}", short(s, path_id)))
                .unwrap_or_default(),
            lines(&import.span),
        );
    }
    for export in &model.exports {
        let _ = writeln!(
            out,
            "export {} = {}{} {}",
            export.name,
            export.local.as_deref().unwrap_or("<expression>"),
            export
                .scope
                .as_ref()
                .map(|s| format!(" in {}", short(s, path_id)))
                .unwrap_or_default(),
            lines(&export.span),
        );
    }
    for reference in &model.references {
        let _ = writeln!(
            out,
            "ref {}{} {:?} {} {}",
            short(&reference.from, path_id),
            reference
                .member
                .as_ref()
                .map(|m| format!(" {m}"))
                .unwrap_or_default(),
            reference.kind,
            reference.path.join("::"),
            lines(&reference.span),
        );
    }
    for diagnostic in &model.diagnostics {
        let _ = writeln!(
            out,
            "diagnostic {:?} {} {:?}",
            diagnostic.code,
            diagnostic.span.as_ref().map(lines).unwrap_or_default(),
            diagnostic.message,
        );
    }
    out
}

fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("fixtures/analysis")
}

/// Extracts `fixtures/analysis/<relative>` and compares the rendering with
/// `<relative>.golden`.
fn check(relative: &str) {
    let source_path = fixtures().join(relative);
    let golden_path = fixtures().join(format!("{relative}.golden"));
    let bytes = std::fs::read(&source_path).expect("fixture exists");
    let grammar = Grammar::for_path(relative).expect("supported fixture");
    let model = extract_file(0, relative.as_bytes(), &bytes, grammar, || false);
    let rendered = render(&model, &format!("{relative}#"));
    if std::env::var_os("MYOSTRATA_UPDATE_GOLDENS").is_some() {
        std::fs::write(&golden_path, &rendered).expect("golden written");
        return;
    }
    let expected = std::fs::read_to_string(&golden_path).unwrap_or_default();
    if rendered != expected {
        let first = rendered
            .lines()
            .zip(expected.lines())
            .position(|(a, b)| a != b)
            .unwrap_or_else(|| rendered.lines().count().min(expected.lines().count()));
        panic!(
            "{relative}: extraction differs from {relative}.golden at line {}\n--- actual ---\n{rendered}",
            first + 1
        );
    }
}

#[test]
fn rust_items() {
    check("rust/items.rs");
}

#[test]
fn rust_impls_and_imports() {
    check("rust/impls.rs");
}

#[test]
fn rust_parse_errors() {
    check("rust/errors.rs");
}

#[test]
fn python_module() {
    check("python/shapes.py");
}

#[test]
fn python_parse_errors() {
    check("python/errors.py");
}

#[test]
fn javascript_module() {
    check("javascript/store.js");
}

#[test]
fn typescript_module() {
    check("typescript/shapes.ts");
}

#[test]
fn typescript_jsx() {
    check("typescript/view.tsx");
}

#[test]
fn typescript_parse_errors() {
    check("typescript/errors.ts");
}
