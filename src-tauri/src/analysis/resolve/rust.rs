//! Rust: crates from Cargo manifests (read as data), the module tree from
//! `mod` declarations (including `#[path]`), and path resolution through
//! `crate`, `self`, `super`, `use` bindings, glob imports, other crates in the
//! repository and declared dependencies. Macros are not expanded, so names
//! they generate are unknown.

use std::collections::{BTreeSet, HashMap, HashSet};

use super::{
    directory, file_module_id, join, normalize, parent_id, ExternalKey, LanguageResolution,
    ModuleInfo, Target, MAX_DEPTH,
};
use crate::analysis::architecture::{Group, GroupKind, ProjectInput};
use crate::analysis::model::{
    Diagnostic, DiagnosticCode, FileModel, ImportName, ImportSource, ReferenceKind, SymbolKind,
};
use crate::analysis::parse::SourceLanguage;
use crate::analysis::syntax::path_component;

/// Crates of the standard distribution.
/// Files reached through chains of `mod name;` declarations are followed
/// this many modules deep; the walk recurses once per level.
const MAX_MODULE_DEPTH: usize = 256;

const STANDARD_CRATES: &[&str] = &["std", "core", "alloc", "proc_macro", "test"];

/// Names in scope everywhere through the standard prelude.
const PRELUDE: &[&str] = &[
    "Option",
    "Some",
    "None",
    "Result",
    "Ok",
    "Err",
    "Vec",
    "String",
    "Box",
    "ToString",
    "ToOwned",
    "Clone",
    "Copy",
    "Send",
    "Sync",
    "Sized",
    "Unpin",
    "Drop",
    "Fn",
    "FnMut",
    "FnOnce",
    "Default",
    "Eq",
    "PartialEq",
    "Ord",
    "PartialOrd",
    "Iterator",
    "IntoIterator",
    "Extend",
    "DoubleEndedIterator",
    "ExactSizeIterator",
    "AsRef",
    "AsMut",
    "Into",
    "From",
    "TryFrom",
    "TryInto",
    "FromIterator",
    "drop",
    "AsyncFn",
    "AsyncFnMut",
    "AsyncFnOnce",
];

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum CrateKind {
    Lib,
    Bin,
    Test,
    Example,
    Bench,
    Build,
}

struct Manifest {
    dir: String,
    package: Option<String>,
    lib_name: Option<String>,
    lib_path: Option<String>,
    bins: Vec<(Option<String>, Option<String>)>,
    dependencies: BTreeSet<String>,
}

struct Crate {
    name: String,
    manifest: usize,
    root_module: usize,
}

struct Module {
    id: String,
    file: u32,
    crate_index: Option<usize>,
    path: Vec<String>,
    parent: Option<usize>,
    /// The directory where this module's `mod x;` files live.
    child_dir: String,
    children: HashMap<String, usize>,
    items: HashMap<String, Vec<(String, SymbolKind)>>,
    bindings: HashMap<String, Vec<Vec<String>>>,
    globs: Vec<Vec<String>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Want {
    /// A type: struct, enum, union, trait or alias.
    Type,
    /// A value: function, constant, static, or a tuple struct constructor.
    Value,
    /// A module or type that a longer path continues through.
    Container,
    Any,
}

impl Want {
    fn fits(self, kind: SymbolKind) -> bool {
        match self {
            Self::Type | Self::Container => matches!(
                kind,
                SymbolKind::Struct
                    | SymbolKind::Enum
                    | SymbolKind::Union
                    | SymbolKind::Trait
                    | SymbolKind::TypeAlias
            ),
            Self::Value => matches!(
                kind,
                SymbolKind::Function
                    | SymbolKind::Constant
                    | SymbolKind::Static
                    | SymbolKind::Struct
            ),
            Self::Any => true,
        }
    }

    fn modules(self) -> bool {
        matches!(self, Self::Container | Self::Any)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Entity {
    Module(usize),
    Symbol(String),
    External(ExternalKey),
    /// A prelude or otherwise known name that is not modeled.
    Ignored,
}

struct Resolver<'a> {
    input: &'a ProjectInput,
    manifests: Vec<Manifest>,
    crates: Vec<Crate>,
    modules: Vec<Module>,
    module_of_id: HashMap<String, usize>,
    file_of_path: HashMap<String, u32>,
    assigned: HashSet<u32>,
    out: LanguageResolution,
}

pub fn resolve(input: &ProjectInput, files: &[u32]) -> LanguageResolution {
    let mut resolver = Resolver {
        input,
        manifests: Vec::new(),
        crates: Vec::new(),
        modules: Vec::new(),
        module_of_id: HashMap::new(),
        file_of_path: files
            .iter()
            .map(|&file| (input.files[file as usize].path.clone(), file))
            .collect(),
        assigned: HashSet::new(),
        out: LanguageResolution::default(),
    };
    resolver.read_manifests();
    resolver.build_crates();
    let mut orphans: Vec<u32> = files
        .iter()
        .copied()
        .filter(|file| !resolver.assigned.contains(file))
        .collect();
    orphans.sort_by(|a, b| {
        input.files[*a as usize]
            .path
            .cmp(&input.files[*b as usize].path)
    });
    for file in orphans {
        if !resolver.assigned.contains(&file) {
            resolver.add_orphan(file);
        }
    }
    resolver.qualify();
    resolver.resolve_all();
    resolver.out
}

impl Resolver<'_> {
    fn model(&self, file: u32) -> &FileModel {
        &self.input.files[file as usize].model
    }

    fn path(&self, file: u32) -> &str {
        &self.input.files[file as usize].path
    }

    // --- Project structure ---------------------------------------------------

    fn read_manifests(&mut self) {
        for (path, bytes) in &self.input.manifests {
            if path.rsplit('/').next() != Some("Cargo.toml") {
                continue;
            }
            let Some(table) = std::str::from_utf8(bytes)
                .ok()
                .and_then(|text| text.parse::<toml::Table>().ok())
            else {
                continue;
            };
            let text =
                |value: Option<&toml::Value>| value.and_then(|v| v.as_str()).map(str::to_owned);
            let package = table.get("package").and_then(|p| p.as_table());
            let lib = table.get("lib").and_then(|l| l.as_table());
            let mut dependencies = BTreeSet::new();
            let mut collect = |section: Option<&toml::Value>| {
                if let Some(section) = section.and_then(|s| s.as_table()) {
                    dependencies.extend(section.keys().map(|key| key.replace('-', "_")));
                }
            };
            for key in ["dependencies", "dev-dependencies", "build-dependencies"] {
                collect(table.get(key));
            }
            if let Some(targets) = table.get("target").and_then(|t| t.as_table()) {
                for target in targets.values() {
                    for key in ["dependencies", "dev-dependencies", "build-dependencies"] {
                        collect(target.get(key));
                    }
                }
            }
            let bins = table
                .get("bin")
                .and_then(|b| b.as_array())
                .map(|bins| {
                    bins.iter()
                        .filter_map(|bin| bin.as_table())
                        .map(|bin| (text(bin.get("name")), text(bin.get("path"))))
                        .collect()
                })
                .unwrap_or_default();
            self.manifests.push(Manifest {
                dir: directory(path).to_owned(),
                package: package.and_then(|p| text(p.get("name"))),
                lib_name: lib.and_then(|l| text(l.get("name"))),
                lib_path: lib.and_then(|l| text(l.get("path"))),
                bins,
                dependencies,
            });
        }
        self.manifests.sort_by(|a, b| a.dir.cmp(&b.dir));
    }

    /// Crate roots by Cargo's conventions and explicit targets, libraries
    /// first so a shared file belongs to the library.
    fn build_crates(&mut self) {
        let mut roots: Vec<(usize, CrateKind, String, u32)> = Vec::new();
        for (index, manifest) in self.manifests.iter().enumerate() {
            let Some(package) = &manifest.package else {
                continue;
            };
            let normalized = package.replace('-', "_");
            let at = |relative: &str| normalize(&join(&manifest.dir, relative));
            let mut push = |kind: CrateKind, name: String, path: Option<String>| {
                if let Some(file) = path.and_then(|p| self.file_of_path.get(&p).copied()) {
                    if !roots.iter().any(|(_, _, _, f)| *f == file) {
                        roots.push((index, kind, name, file));
                    }
                }
            };
            let lib_name = manifest
                .lib_name
                .clone()
                .unwrap_or_else(|| normalized.clone())
                .replace('-', "_");
            push(
                CrateKind::Lib,
                lib_name,
                manifest
                    .lib_path
                    .as_deref()
                    .map_or_else(|| at("src/lib.rs"), at),
            );
            for (name, path) in &manifest.bins {
                let name = name.clone().unwrap_or_else(|| normalized.clone());
                let path = path
                    .as_deref()
                    .map_or_else(|| at(&format!("src/bin/{name}.rs")), at);
                push(CrateKind::Bin, name.replace('-', "_"), path);
            }
            push(CrateKind::Bin, normalized.clone(), at("src/main.rs"));
            let mut conventional: Vec<(CrateKind, String, String)> = Vec::new();
            for path in self.file_of_path.keys() {
                for (folder, kind) in [
                    ("src/bin", CrateKind::Bin),
                    ("tests", CrateKind::Test),
                    ("examples", CrateKind::Example),
                    ("benches", CrateKind::Bench),
                ] {
                    let base = join(&manifest.dir, folder);
                    let Some(rest) = path.strip_prefix(&format!("{base}/")) else {
                        continue;
                    };
                    let name = match rest.split('/').collect::<Vec<_>>().as_slice() {
                        [file] => file.strip_suffix(".rs").map(str::to_owned),
                        [dir, "main.rs"] => Some((*dir).to_owned()),
                        _ => None,
                    };
                    if let Some(name) = name {
                        conventional.push((kind, name.replace('-', "_"), path.clone()));
                    }
                }
            }
            conventional.sort();
            for (kind, name, path) in conventional {
                push(kind, name, Some(path));
            }
            push(CrateKind::Build, "build_script".to_owned(), at("build.rs"));
        }
        roots.sort_by(|a, b| (a.0, a.1, &a.2, a.3).cmp(&(b.0, b.1, &b.2, b.3)));
        for (manifest, kind, name, file) in roots {
            if self.assigned.contains(&file) {
                continue;
            }
            let path = self.path(file).to_owned();
            let group = format!("crate:{path}");
            let label = match kind {
                CrateKind::Lib => name.clone(),
                other => format!("{name} ({})", format!("{other:?}").to_lowercase()),
            };
            self.out.groups.push(Group {
                id: group.clone(),
                kind: GroupKind::Crate,
                label,
                parent: None,
                module: None,
                language: Some(SourceLanguage::Rust),
            });
            let crate_index = self.crates.len();
            self.crates.push(Crate {
                name: name.clone(),
                manifest,
                root_module: usize::MAX,
            });
            let root =
                self.add_file_module(file, Some(crate_index), Vec::new(), None, true, Some(group));
            self.crates[crate_index].root_module = root;
        }
    }

    fn add_orphan(&mut self, file: u32) {
        let path = self.path(file).to_owned();
        let dir = directory(&path).to_owned();
        let group = format!("dir:rust:{dir}");
        if !self.out.groups.iter().any(|g| g.id == group) {
            self.out.groups.push(Group {
                id: group.clone(),
                kind: GroupKind::Directory,
                label: if dir.is_empty() {
                    "/".to_owned()
                } else {
                    dir.clone()
                },
                parent: None,
                module: None,
                language: Some(SourceLanguage::Rust),
            });
        }
        let name = file_name(&path);
        let mod_rs = matches!(name, "mod.rs" | "lib.rs" | "main.rs");
        let module_name = if name == "mod.rs" {
            dir.rsplit('/').next().unwrap_or(&dir).to_owned()
        } else {
            name.trim_end_matches(".rs").to_owned()
        };
        self.add_file_module(file, None, vec![module_name], None, mod_rs, Some(group));
    }

    /// Adds a file module and everything declared in it, then the files of its
    /// `mod name;` declarations.
    fn add_file_module(
        &mut self,
        file: u32,
        crate_index: Option<usize>,
        path: Vec<String>,
        parent: Option<usize>,
        mod_rs: bool,
        container: Option<String>,
    ) -> usize {
        self.assigned.insert(file);
        let file_path = self.path(file).to_owned();
        let id = format!("{}#", path_component(file_path.as_bytes()));
        let dir = directory(&file_path).to_owned();
        let child_dir = if mod_rs {
            dir.clone()
        } else {
            join(&dir, file_name(&file_path).trim_end_matches(".rs"))
        };
        let index = self.push_module(
            id.clone(),
            file,
            crate_index,
            path.clone(),
            parent,
            child_dir,
        );
        let name = match (crate_index, path.last()) {
            (_, Some(last)) => last.clone(),
            (Some(c), None) => self.crates[c].name.clone(),
            (None, None) => file_name(&file_path).to_owned(),
        };
        let qualified = self.qualified_path(index);
        let signature = if path.is_empty() {
            format!("crate {name}")
        } else {
            format!("mod {name}")
        };
        let container =
            container.or_else(|| parent.map(|p| format!("module:{}", self.modules[p].id)));
        self.out.modules.push(ModuleInfo {
            file,
            id: id.clone(),
            name,
            qualified,
            signature,
            container,
        });

        let model = self.model(file).clone();
        // Inline modules first (parents precede children in source order).
        for symbol in model
            .symbols
            .iter()
            .filter(|s| s.kind == SymbolKind::Module)
        {
            let owner = self.module_of_id[symbol.parent.as_deref().unwrap_or(&id)];
            let mut inner_path = self.modules[owner].path.clone();
            inner_path.push(symbol.name.clone());
            let child_dir = join(&self.modules[owner].child_dir, &symbol.name);
            let inner = self.push_module(
                symbol.id.clone(),
                file,
                crate_index,
                inner_path,
                Some(owner),
                child_dir,
            );
            self.modules[owner]
                .children
                .insert(symbol.name.clone(), inner);
        }
        for symbol in model
            .symbols
            .iter()
            .filter(|s| s.kind != SymbolKind::Module)
        {
            let owner = self.module_of_id[symbol.parent.as_deref().unwrap_or(&id)];
            self.modules[owner]
                .items
                .entry(symbol.name.clone())
                .or_default()
                .push((symbol.id.clone(), symbol.kind));
        }
        for import in &model.imports {
            let owner = self.module_of_id[import.scope.as_deref().unwrap_or(&id)];
            let ImportSource::Path { segments } = &import.source else {
                continue;
            };
            match &import.name {
                ImportName::Item { name } => {
                    let local = import.alias.clone().unwrap_or_else(|| name.clone());
                    if local == "_" {
                        continue;
                    }
                    let mut full = segments.clone();
                    full.push(name.clone());
                    self.modules[owner]
                        .bindings
                        .entry(local)
                        .or_default()
                        .push(full);
                }
                ImportName::Glob => self.modules[owner].globs.push(segments.clone()),
                _ => {}
            }
        }
        for submodule in &model.submodules {
            let owner = self.module_of_id[submodule.scope.as_deref().unwrap_or(&id)];
            let base = self.modules[owner].child_dir.clone();
            let candidates = match &submodule.path_attribute {
                Some(attribute) if submodule.scope.is_none() => normalize(&join(&dir, attribute))
                    .into_iter()
                    .collect::<Vec<_>>(),
                Some(attribute) => normalize(&join(&base, attribute)).into_iter().collect(),
                None => vec![
                    join(&base, &format!("{}.rs", submodule.name)),
                    join(&base, &format!("{}/mod.rs", submodule.name)),
                ],
            };
            let found = candidates
                .iter()
                .filter_map(|candidate| self.file_of_path.get(candidate).copied())
                .find(|candidate| !self.assigned.contains(candidate));
            match found {
                Some(_) if self.modules[owner].path.len() >= MAX_MODULE_DEPTH => {
                    self.out.diagnostics.push(Diagnostic {
                        code: DiagnosticCode::Unsupported,
                        message: format!(
                            "`mod {}` is nested more than {MAX_MODULE_DEPTH} modules deep and is not followed",
                            submodule.name
                        ),
                        span: Some(submodule.span),
                    });
                }
                Some(child) => {
                    let mut child_path = self.modules[owner].path.clone();
                    child_path.push(submodule.name.clone());
                    let child_mod_rs = file_name(self.path(child)) == "mod.rs";
                    let child_module = self.add_file_module(
                        child,
                        crate_index,
                        child_path,
                        Some(owner),
                        child_mod_rs,
                        None,
                    );
                    self.modules[owner]
                        .children
                        .insert(submodule.name.clone(), child_module);
                }
                None => self
                    .out
                    .unresolved(&format!("mod {}", submodule.name), submodule.span),
            }
        }
        index
    }

    fn push_module(
        &mut self,
        id: String,
        file: u32,
        crate_index: Option<usize>,
        path: Vec<String>,
        parent: Option<usize>,
        child_dir: String,
    ) -> usize {
        let index = self.modules.len();
        self.module_of_id.insert(id.clone(), index);
        self.modules.push(Module {
            id,
            file,
            crate_index,
            path,
            parent,
            child_dir,
            children: HashMap::new(),
            items: HashMap::new(),
            bindings: HashMap::new(),
            globs: Vec::new(),
        });
        index
    }

    fn qualified_path(&self, module: usize) -> String {
        let module = &self.modules[module];
        let mut parts = Vec::new();
        if let Some(c) = module.crate_index {
            parts.push(self.crates[c].name.clone());
        }
        parts.extend(module.path.iter().cloned());
        parts.join("::")
    }

    /// Qualified names of every declaration: its module's path and name.
    fn qualify(&mut self) {
        let mut qualified = HashMap::new();
        for module in &self.modules {
            let file = module.file;
            for symbol in &self.model(file).symbols {
                let owner = symbol
                    .parent
                    .as_deref()
                    .and_then(|p| self.module_of_id.get(p))
                    .copied()
                    .unwrap_or_else(|| {
                        self.module_of_id
                            [&format!("{}#", path_component(self.path(file).as_bytes()))]
                    });
                if owner != self.module_of_id[&module.id] {
                    continue;
                }
                let prefix = self.qualified_path(owner);
                let name = if prefix.is_empty() {
                    symbol.name.clone()
                } else {
                    format!("{prefix}::{}", symbol.name)
                };
                qualified.insert(symbol.id.clone(), name);
            }
        }
        self.out.qualified = qualified;
    }

    // --- Lookup ----------------------------------------------------------------

    fn lookup(
        &self,
        module: usize,
        name: &str,
        want: Want,
        at_root: bool,
        depth: usize,
        visited: &mut HashSet<(usize, String)>,
    ) -> Vec<Entity> {
        if depth > MAX_DEPTH || !visited.insert((module, name.to_owned())) {
            return Vec::new();
        }
        let scope = &self.modules[module];
        let mut found = Vec::new();
        if want.modules() {
            if let Some(&child) = scope.children.get(name) {
                found.push(Entity::Module(child));
            }
        }
        for (id, kind) in scope.items.get(name).into_iter().flatten() {
            if want.fits(*kind) {
                found.push(Entity::Symbol(id.clone()));
            }
        }
        for path in scope.bindings.get(name).into_iter().flatten() {
            found.extend(self.resolve_path(module, path, want, depth + 1, visited));
        }
        if found.is_empty() {
            for glob in &scope.globs {
                for source in self.resolve_path(module, glob, Want::Container, depth + 1, visited) {
                    if let Entity::Module(inner) = source {
                        found.extend(self.lookup(inner, name, want, false, depth + 1, visited));
                    }
                }
            }
        }
        if found.is_empty() && at_root {
            found.extend(self.extern_name(module, name));
        }
        dedup(found)
    }

    /// A name at the start of a path that is not declared or imported in the
    /// module: another crate of the repository, a dependency, the standard
    /// library or the prelude.
    fn extern_name(&self, module: usize, name: &str) -> Option<Entity> {
        let crate_index = self.modules[module].crate_index;
        if let Some(other) = self.crates.iter().find(|c| {
            c.name == name && Some(c.root_module) != crate_index.map(|i| self.crates[i].root_module)
        }) {
            return Some(Entity::Module(other.root_module));
        }
        if STANDARD_CRATES.contains(&name) {
            return Some(Entity::External(external(name, true)));
        }
        if let Some(c) = crate_index {
            if self.manifests[self.crates[c].manifest]
                .dependencies
                .contains(name)
            {
                return Some(Entity::External(external(name, false)));
            }
        }
        PRELUDE.contains(&name).then_some(Entity::Ignored)
    }

    fn resolve_path(
        &self,
        module: usize,
        path: &[String],
        want: Want,
        depth: usize,
        visited: &mut HashSet<(usize, String)>,
    ) -> Vec<Entity> {
        let Some((first, rest)) = path.split_first() else {
            return Vec::new();
        };
        let first_want = if rest.is_empty() {
            want
        } else {
            Want::Container
        };
        let mut current = match first.as_str() {
            "crate" | "$crate" => match self.modules[module].crate_index {
                Some(c) => vec![Entity::Module(self.crates[c].root_module)],
                None => Vec::new(),
            },
            "self" => vec![Entity::Module(module)],
            "super" => self.modules[module]
                .parent
                .map(Entity::Module)
                .into_iter()
                .collect(),
            name => self.lookup(module, name, first_want, true, depth, &mut visited.clone()),
        };
        let mut stopped = Vec::new();
        for (index, segment) in rest.iter().enumerate() {
            let last = index + 1 == rest.len();
            let segment_want = if last { want } else { Want::Container };
            let mut next = Vec::new();
            for entity in current {
                match entity {
                    Entity::Module(inner) => {
                        if segment == "super" {
                            next.extend(self.modules[inner].parent.map(Entity::Module));
                        } else if segment == "self" {
                            next.push(Entity::Module(inner));
                        } else {
                            next.extend(self.lookup(
                                inner,
                                segment,
                                segment_want,
                                false,
                                depth + 1,
                                &mut visited.clone(),
                            ));
                        }
                    }
                    // A type ends the path: the rest names associated items or
                    // variants, which belong to it.
                    Entity::Symbol(id) => stopped.push(Entity::Symbol(id)),
                    Entity::External(mut key) => {
                        key.path.push(segment.clone());
                        next.push(Entity::External(key));
                    }
                    Entity::Ignored => next.push(Entity::Ignored),
                }
            }
            current = next;
            if current.is_empty() {
                break;
            }
        }
        current.extend(stopped);
        dedup(current)
    }

    // --- References ------------------------------------------------------------

    /// The module that encloses a declaration or impl block.
    fn module_of(&self, id: &str) -> Option<usize> {
        let mut current = parent_id(id);
        while let Some(scope) = current {
            if let Some(&module) = self.module_of_id.get(scope) {
                return Some(module);
            }
            current = parent_id(scope);
        }
        self.module_of_id.get(file_module_id(id)).copied()
    }

    fn resolve_all(&mut self) {
        let modules: Vec<(usize, u32)> = self
            .modules
            .iter()
            .enumerate()
            .filter(|(_, m)| m.id.ends_with('#'))
            .map(|(index, m)| (index, m.file))
            .collect();
        let input = self.input;
        for (file_module, file) in modules {
            let model = &input.files[file as usize].model;
            for (index, reference) in model.references.iter().enumerate() {
                let Some(module) = self.module_of(&reference.from) else {
                    continue;
                };
                let want = match reference.kind {
                    ReferenceKind::Call if reference.path.len() == 1 => Want::Value,
                    ReferenceKind::Call | ReferenceKind::Use if reference.path.len() > 1 => {
                        Want::Any
                    }
                    _ => Want::Type,
                };
                let entities =
                    self.resolve_path(module, &reference.path, want, 0, &mut HashSet::new());
                // A name whose own `use` failed was reported at the `use`.
                let broken = entities.is_empty()
                    && reference.path.first().is_some_and(|first| {
                        self.modules[module].bindings.contains_key(first)
                            && self
                                .lookup(module, first, Want::Any, true, 0, &mut HashSet::new())
                                .is_empty()
                    });
                let declared = !broken
                    && !matches!(
                        reference.kind,
                        ReferenceKind::Use | ReferenceKind::Call | ReferenceKind::Construction
                    );
                let targets = self.targets(entities, &reference.path, reference.span, declared);
                self.out.references.push((file, index, targets));
            }
            for import in &model.imports {
                let ImportSource::Path { segments } = &import.source else {
                    continue;
                };
                let module = import
                    .scope
                    .as_deref()
                    .and_then(|s| self.module_of_id.get(s))
                    .copied()
                    .unwrap_or(file_module);
                let (path, want) = match &import.name {
                    ImportName::Item { name } => {
                        let mut full = segments.clone();
                        full.push(name.clone());
                        (full, Want::Any)
                    }
                    ImportName::Glob => (segments.clone(), Want::Container),
                    _ => continue,
                };
                let entities = self.resolve_path(module, &path, want, 0, &mut HashSet::new());
                let targets: Vec<Target> = self
                    .targets(entities, &path, import.span, true)
                    .into_iter()
                    .filter(|target| match target {
                        Target::Symbol(id) => {
                            self.module_of(id) != Some(module) && *id != self.modules[module].id
                        }
                        Target::External(_) => true,
                    })
                    .collect();
                let source = self.modules[module].id.clone();
                self.out.imports.push((source, targets, import.span));
            }
            for block in &model.impls {
                let Some(module) = self.module_of(&block.id) else {
                    continue;
                };
                let entities =
                    self.resolve_path(module, &block.self_type, Want::Type, 0, &mut HashSet::new());
                let owners: Vec<&String> = entities
                    .iter()
                    .filter_map(|e| match e {
                        Entity::Symbol(id) => Some(id),
                        _ => None,
                    })
                    .collect();
                match owners.as_slice() {
                    [owner]
                        if self.kind_of(owner).is_some_and(|k| {
                            matches!(
                                k,
                                SymbolKind::Struct
                                    | SymbolKind::Enum
                                    | SymbolKind::Union
                                    | SymbolKind::Trait
                            )
                        }) =>
                    {
                        self.out
                            .attachments
                            .push((block.id.clone(), (*owner).clone()));
                    }
                    [] if entities.is_empty() => {
                        self.out.unresolved(&block.self_type.join("::"), block.span);
                    }
                    _ => {}
                }
            }
        }
    }

    fn kind_of(&self, id: &str) -> Option<SymbolKind> {
        let module = self.module_of(id)?;
        let file = self.modules[module].file;
        self.model(file)
            .symbols
            .iter()
            .find(|s| s.id == id)
            .map(|s| s.kind)
    }

    /// Converts resolved entities into targets, reporting unresolved and
    /// ambiguous declared references.
    fn targets(
        &mut self,
        entities: Vec<Entity>,
        path: &[String],
        span: crate::analysis::model::SourceSpan,
        declared: bool,
    ) -> Vec<Target> {
        if entities.is_empty() {
            if declared {
                self.out.unresolved(&path.join("::"), span);
            }
            return Vec::new();
        }
        let mut targets = Vec::new();
        for entity in entities {
            match entity {
                Entity::Module(module) => {
                    targets.push(Target::Symbol(self.modules[module].id.clone()))
                }
                Entity::Symbol(id) => targets.push(Target::Symbol(id)),
                Entity::External(key) => targets.push(Target::External(key)),
                Entity::Ignored => {}
            }
        }
        // Declarations repeated under `cfg` share a module and a name; any
        // other mix is ambiguous.
        let scopes: HashSet<Option<usize>> = targets
            .iter()
            .filter_map(|t| match t {
                Target::Symbol(id) => Some(self.module_of(id)),
                Target::External(_) => None,
            })
            .collect();
        if scopes.len() > 1 {
            if declared {
                self.out.ambiguous(&path.join("::"), span);
            }
            return Vec::new();
        }
        targets
    }
}

fn external(library: &str, standard: bool) -> ExternalKey {
    ExternalKey {
        language: SourceLanguage::Rust,
        library: library.to_owned(),
        path: vec![library.to_owned()],
        standard,
    }
}

fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn dedup(entities: Vec<Entity>) -> Vec<Entity> {
    let mut out: Vec<Entity> = Vec::with_capacity(entities.len());
    for entity in entities {
        if !out.contains(&entity) {
            out.push(entity);
        }
    }
    // A resolved declaration makes a prelude match irrelevant.
    if out.len() > 1 {
        out.retain(|e| *e != Entity::Ignored);
    }
    out
}
