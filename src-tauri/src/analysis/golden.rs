//! Golden tests: each fixture under `fixtures/analysis` is extracted and
//! rendered to a stable text form, then compared with its `.golden` file.
//!
//! To accept an intended change, run the tests with
//! `MYOSTRATA_UPDATE_GOLDENS=1` and review the golden diff before committing.

use std::fmt::Write as _;
use std::path::PathBuf;

use super::architecture::{build, is_manifest, Architecture, InputFile, ProjectInput};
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

/// Renders a snapshot architecture: groups as a tree, declarations with
/// their qualified names and members, relationships with evidence lines, and
/// resolution diagnostics.
pub fn render_architecture(architecture: &Architecture) -> String {
    let mut out = String::new();
    let path_of = |file: u32| {
        architecture
            .files
            .get(file as usize)
            .map_or("?", |f| f.path.as_str())
    };
    for file in &architecture.files {
        let _ = writeln!(
            out,
            "file {} {:?} {:?} module {}",
            file.path, file.language, file.status, file.module
        );
    }
    fn group_tree(
        out: &mut String,
        architecture: &Architecture,
        parent: Option<&String>,
        depth: usize,
    ) {
        for group in architecture
            .groups
            .iter()
            .filter(|g| g.parent.as_ref() == parent)
        {
            let _ = writeln!(
                out,
                "{}group {} {:?} {:?}{}",
                "  ".repeat(depth),
                group.id,
                group.kind,
                group.label,
                group
                    .module
                    .as_ref()
                    .map(|m| format!(" for {m}"))
                    .unwrap_or_default()
            );
            group_tree(out, architecture, Some(&group.id), depth + 1);
        }
    }
    group_tree(&mut out, architecture, None, 0);
    for orphan in architecture.groups.iter().filter(|g| {
        g.parent
            .as_ref()
            .is_some_and(|p| !architecture.groups.iter().any(|o| &o.id == p))
    }) {
        let _ = writeln!(out, "orphan-group {} parent {:?}", orphan.id, orphan.parent);
    }
    for item in &architecture.symbols {
        let symbol = &item.symbol;
        let _ = writeln!(
            out,
            "symbol {} {:?} {:?} in {}{}",
            symbol.id,
            symbol.kind,
            item.qualified_name,
            item.group,
            completeness(symbol.completeness),
        );
        if !symbol.signature.is_empty() {
            let _ = writeln!(out, "  signature: {:?}", symbol.signature);
        }
        if let Some(parent) = &symbol.parent {
            let _ = writeln!(out, "  parent: {parent}");
        }
        let _ = writeln!(
            out,
            "  spans: {}",
            symbol
                .spans
                .iter()
                .map(|s| format!("{}:{}", path_of(s.file), lines(s)))
                .collect::<Vec<_>>()
                .join(" ")
        );
        for member in &symbol.members {
            let _ = writeln!(out, "  member {} {:?}", member.id, member.signature);
        }
    }
    for block in &architecture.impls {
        let _ = writeln!(out, "unattached-impl {} {:?}", block.id, block.signature);
    }
    for external in &architecture.externals {
        let _ = writeln!(
            out,
            "external {} library {}{}",
            external.id,
            external.library,
            if external.standard { " standard" } else { "" }
        );
    }
    for edge in &architecture.relationships {
        let _ = writeln!(
            out,
            "edge {:?} {} -> {}{} {:?}",
            edge.kind,
            edge.source,
            edge.target,
            edge.label
                .as_ref()
                .map(|l| format!(" [{l}]"))
                .unwrap_or_default(),
            edge.provenance,
        );
        for evidence in &edge.evidence {
            let _ = writeln!(
                out,
                "  at {}:{}{}{}",
                path_of(evidence.span.file),
                lines(&evidence.span),
                evidence
                    .kind
                    .map(|k| format!(" {k:?}"))
                    .unwrap_or_else(|| " import".to_owned()),
                evidence
                    .member
                    .as_ref()
                    .map(|m| format!(" {m}"))
                    .unwrap_or_default(),
            );
        }
    }
    for diagnostic in &architecture.diagnostics {
        let _ = writeln!(
            out,
            "diagnostic {:?} {} {:?}",
            diagnostic.code,
            diagnostic
                .span
                .as_ref()
                .map(|s| format!("{}:{}", path_of(s.file), lines(s)))
                .unwrap_or_default(),
            diagnostic.message,
        );
    }
    out
}

fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("fixtures/analysis")
}

pub(crate) fn compare(name: &str, golden_path: &std::path::Path, rendered: &str) {
    if std::env::var_os("MYOSTRATA_UPDATE_GOLDENS").is_some() {
        std::fs::write(golden_path, rendered).expect("golden written");
        return;
    }
    let expected = std::fs::read_to_string(golden_path).unwrap_or_default();
    if rendered != expected {
        let first = rendered
            .lines()
            .zip(expected.lines())
            .position(|(a, b)| a != b)
            .unwrap_or_else(|| rendered.lines().count().min(expected.lines().count()));
        panic!(
            "{name}: output differs from {} at line {}\n--- actual ---\n{rendered}",
            golden_path.display(),
            first + 1
        );
    }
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
    compare(relative, &golden_path, &rendered);
}

/// Every file under `dir`, as `/`-separated paths relative to `base`, sorted.
pub(crate) fn walk(base: &std::path::Path, dir: &std::path::Path, out: &mut Vec<String>) {
    let mut entries: Vec<_> = std::fs::read_dir(dir)
        .expect("fixture directory")
        .map(|e| e.expect("entry").path())
        .collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            walk(base, &path, out);
        } else {
            let relative = path.strip_prefix(base).expect("inside fixture");
            let parts: Vec<_> = relative
                .components()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect();
            out.push(parts.join("/"));
        }
    }
}

/// Analyzes the project `fixtures/analysis/projects/<name>` as one snapshot
/// and compares its architecture with `projects/<name>.architecture.golden`.
fn check_project(name: &str) {
    let base = fixtures().join("projects").join(name);
    let mut paths = Vec::new();
    walk(&base, &base, &mut paths);
    paths.sort();
    let mut input = ProjectInput::default();
    for path in paths {
        let bytes = std::fs::read(base.join(&path)).expect("fixture file");
        if is_manifest(&path) {
            input.manifests.insert(path, bytes);
        } else if let Some(grammar) = Grammar::for_path(&path) {
            let file = u32::try_from(input.files.len()).expect("few files");
            let model = extract_file(file, path.as_bytes(), &bytes, grammar, || false);
            input.files.push(InputFile { path, model });
        }
    }
    let first = render_architecture(&build(&input));
    // Resolution is deterministic: a second build renders identically.
    assert_eq!(first, render_architecture(&build(&input)));
    let golden_path = fixtures()
        .join("projects")
        .join(format!("{name}.architecture.golden"));
    compare(name, &golden_path, &first);
}

#[test]
fn rust_workspace_architecture() {
    check_project("rust-workspace");
}

#[test]
fn python_application_architecture() {
    check_project("python-app");
}

#[test]
fn typescript_workspace_architecture() {
    check_project("typescript-workspace");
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
