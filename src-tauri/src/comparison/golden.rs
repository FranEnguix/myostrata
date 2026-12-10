//! Matching goldens: each fixture under `fixtures/comparison/<name>` holds a
//! `base` and a `target` project, and optionally `renames.txt` with the file
//! renames Git would detect (`old -> new`, one per line). Both sides are
//! analyzed, compared, and the comparison is rendered to a stable text form
//! and compared with `<name>.comparison.golden`.
//!
//! To accept an intended change, run the tests with
//! `MYOSTRATA_UPDATE_GOLDENS=1` and review the golden diff before committing.

use std::fmt::Write as _;
use std::path::PathBuf;

use super::architecture::ArchitectureComparison;
use super::files::LineCounts;
use super::testing::{project, run, Project};
use crate::analysis::golden::{compare, walk};

fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("fixtures/comparison")
}

/// Reads every file of one side as text, in path order.
fn side(base: &std::path::Path) -> Project {
    let mut paths = Vec::new();
    walk(base, base, &mut paths);
    paths.sort();
    let files: Vec<(String, String)> = paths
        .into_iter()
        .map(|path| {
            let text = std::fs::read_to_string(base.join(&path)).expect("UTF-8 fixture");
            (path, text)
        })
        .collect();
    let borrowed: Vec<(&str, &str)> = files
        .iter()
        .map(|(path, text)| (path.as_str(), text.as_str()))
        .collect();
    project(&borrowed)
}

fn either(base: Option<&String>, target: Option<&String>) -> String {
    format!(
        "{} -> {}",
        base.map_or("-", String::as_str),
        target.map_or("-", String::as_str)
    )
}

fn counts(lines: Option<&LineCounts>) -> String {
    lines.map_or_else(
        || " lines unknown".to_owned(),
        |l| format!(" +{} -{}", l.added, l.removed),
    )
}

/// Renders a comparison: each symbol pairing with its status and evidence
/// (strategy, similarity, rename, move, structural change, line counts),
/// changed members, relationships and externals, then the totals.
pub fn render_comparison(comparison: &ArchitectureComparison) -> String {
    let mut out = String::new();
    for change in &comparison.symbols {
        let mut flags = String::new();
        if let Some(strategy) = change.strategy {
            let _ = write!(flags, " by {strategy:?}");
        }
        if let Some(similarity) = change.similarity {
            let _ = write!(flags, " {similarity}%");
        }
        for (set, name) in [
            (change.renamed, "renamed"),
            (change.moved, "moved"),
            (change.structural, "structural"),
            (change.partial, "partial"),
        ] {
            if set {
                let _ = write!(flags, " {name}");
            }
        }
        if change.edges_added + change.edges_removed > 0 {
            let _ = write!(
                flags,
                " edges +{} -{}",
                change.edges_added, change.edges_removed
            );
        }
        let _ = writeln!(
            out,
            "symbol {:?} {}{flags}{}",
            change.status,
            either(change.base.as_ref(), change.target.as_ref()),
            counts(change.lines.as_ref()),
        );
        for member in &change.members {
            let _ = writeln!(
                out,
                "  member {:?} {}{}",
                member.status,
                either(member.base.as_ref(), member.target.as_ref()),
                counts(member.lines.as_ref()),
            );
        }
    }
    for edge in &comparison.edges {
        let _ = writeln!(
            out,
            "edge {:?} {}",
            edge.status,
            either(edge.base.as_ref(), edge.target.as_ref())
        );
    }
    for external in &comparison.externals {
        let _ = writeln!(out, "external {:?} {}", external.status, external.id);
    }
    let _ = writeln!(out, "totals {:?}", comparison.totals);
    if comparison.limited {
        let _ = writeln!(out, "limited");
    }
    out
}

/// Compares `fixtures/comparison/<name>/base` with `.../target` and checks
/// the rendering against `<name>.comparison.golden`.
fn check(name: &str) {
    let dir = fixtures().join(name);
    let base = side(&dir.join("base"));
    let target = side(&dir.join("target"));
    let renames_text = std::fs::read_to_string(dir.join("renames.txt")).unwrap_or_default();
    let renames: Vec<(&str, &str)> = renames_text
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| line.split_once(" -> ").expect("`old -> new`"))
        .collect();
    let rendered = render_comparison(&run(&base, &target, &renames));
    let golden_path = fixtures().join(format!("{name}.comparison.golden"));
    compare(name, &golden_path, &rendered);
}

#[test]
fn rust_crate_matching() {
    check("rust-crate");
}

#[test]
fn python_package_matching() {
    check("python-package");
}

#[test]
fn javascript_modules_matching() {
    check("javascript-modules");
}

#[test]
fn typescript_app_matching() {
    check("typescript-app");
}
