//! Test helpers: in-memory projects compared as two snapshots.

use std::sync::Arc;

use super::architecture::{compare, ArchitectureComparison, Side};
use crate::analysis::architecture::Architecture;
use crate::analysis::architecture::{build, is_manifest, InputFile, ProjectInput};
use crate::analysis::extract_file;
use crate::analysis::parse::Grammar;
use crate::git::ObjectFormat;
use crate::snapshot::blob_id::blob_id;

/// A snapshot's architecture with the bytes of its analyzed files.
pub struct Project {
    pub architecture: Architecture,
    pub bytes: Vec<(String, Vec<u8>)>,
}

pub fn project(files: &[(&str, &str)]) -> Project {
    let mut input = ProjectInput::default();
    let mut bytes = Vec::new();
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
        bytes.push(((*path).to_owned(), text.as_bytes().to_vec()));
    }
    let architecture = build(&input);
    for (file, (path, _)) in architecture.files.iter().zip(&bytes) {
        assert_eq!(&file.path, path, "file numbers follow the input order");
    }
    Project {
        architecture,
        bytes,
    }
}

/// One side, with bytes loaded only for files whose path and content are
/// not on the other side, as for a real comparison.
pub fn side<'a>(this: &'a Project, other: &Project) -> Side<'a> {
    let content = this
        .bytes
        .iter()
        .map(|(_, bytes)| Some(blob_id(ObjectFormat::Sha1, bytes)))
        .collect();
    let bytes = this
        .bytes
        .iter()
        .enumerate()
        .filter(|(_, file)| !other.bytes.contains(file))
        .map(|(index, (_, bytes))| (u32::try_from(index).unwrap(), Arc::from(bytes.as_slice())))
        .collect();
    Side {
        architecture: &this.architecture,
        content,
        bytes,
        manifest_complete: true,
    }
}

pub fn run(a: &Project, b: &Project, renames: &[(&str, &str)]) -> ArchitectureComparison {
    let renames: Vec<(String, String)> = renames
        .iter()
        .map(|(x, y)| ((*x).to_owned(), (*y).to_owned()))
        .collect();
    let first = compare(&side(a, b), &side(b, a), &renames);
    let second = compare(&side(a, b), &side(b, a), &renames);
    assert_eq!(first, second, "comparison is deterministic");
    first
}
