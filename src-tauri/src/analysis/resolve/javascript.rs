//! JavaScript and TypeScript: ES module and CommonJS specifiers resolved the
//! way bundlers and the TypeScript compiler do for files present in the
//! snapshot (relative paths with extension and `index` probing, the `.js` to
//! `.ts` mapping, `tsconfig`/`jsconfig` `paths` and `baseUrl` with relative
//! `extends`, workspace `package.json` names with `exports`, `imports` and
//! entry fields), named, default, namespace and star re-exports, TypeScript
//! namespaces, ambient module declarations and global declarations.
//! Unbound names are runtime globals and are not reported.

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap, HashSet};

use serde_json::Value;

use super::{
    directory, file_module_id, join, normalize, parent_id, ExternalKey, LanguageResolution,
    ModuleInfo, Target, MAX_DEPTH,
};
use crate::analysis::architecture::{Group, GroupKind, ProjectInput};
use crate::analysis::model::{
    ImportName, ImportSource, ReferenceKind, SourceSpan, Symbol, SymbolKind,
};
use crate::analysis::parse::SourceLanguage;
use crate::analysis::syntax::path_component;

/// Probing order for a specifier without a recognized file: TypeScript
/// sources, declarations, then JavaScript.
const EXTENSIONS: &[&str] = &[
    ".ts", ".tsx", ".d.ts", ".mts", ".d.mts", ".cts", ".d.cts", ".js", ".jsx", ".mjs", ".cjs",
];

/// TypeScript sources a JavaScript specifier may stand for (`./a.js` is
/// written for `a.ts` under ES module resolution).
const SOURCE_FOR: &[(&str, &[&str])] = &[
    (".js", &[".ts", ".tsx", ".d.ts"]),
    (".jsx", &[".tsx"]),
    (".mjs", &[".mts", ".d.mts"]),
    (".cjs", &[".cts", ".d.cts"]),
];

/// Build output directories whose sources conventionally live in `src`.
const OUTPUT_DIRECTORIES: &[&str] = &["dist", "lib", "build", "out", "esm", "cjs"];

/// Condition keys tried in package `exports` and `imports`, in order.
const CONDITIONS: &[&str] = &[
    "types", "import", "module", "default", "require", "node", "browser",
];

const NODE_BUILTINS: &[&str] = &[
    "assert",
    "async_hooks",
    "buffer",
    "child_process",
    "cluster",
    "console",
    "constants",
    "crypto",
    "dgram",
    "diagnostics_channel",
    "dns",
    "domain",
    "events",
    "fs",
    "http",
    "http2",
    "https",
    "inspector",
    "module",
    "net",
    "os",
    "path",
    "perf_hooks",
    "process",
    "punycode",
    "querystring",
    "readline",
    "repl",
    "stream",
    "string_decoder",
    "sys",
    "test",
    "timers",
    "tls",
    "trace_events",
    "tty",
    "url",
    "util",
    "v8",
    "vm",
    "wasi",
    "worker_threads",
    "zlib",
];

#[derive(Clone, Debug, PartialEq, Eq)]
enum Imported {
    Named(String),
    Default,
    Namespace,
}

#[derive(Clone, Debug)]
struct Binding {
    specifier: String,
    imported: Imported,
}

#[derive(Clone, Debug)]
enum ExportSource {
    Symbol(String),
    /// A module-scope binding re-exported by name (`export { a as b }`).
    Local(String),
    Reexport(Binding),
}

struct Module {
    id: String,
    file: u32,
    path: String,
    exports: HashMap<String, Vec<ExportSource>>,
    /// `export * from "…"`.
    stars: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Resolved {
    Module(usize),
    /// `declare module "name" { … }` declarations.
    Ambient(Vec<String>),
    External(ExternalKey),
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Entity {
    Module(usize),
    Symbol(String),
    External(ExternalKey),
}

/// The outcome of resolving a reference path.
enum Outcome {
    Found(Vec<Entity>),
    /// The first name is not bound in the snapshot: a runtime global.
    Unbound,
    /// The first name is imported, but its import did not resolve (and was
    /// reported).
    BrokenImport,
    Missing,
    Ambiguous,
}

struct Package {
    dir: String,
    name: Option<String>,
    exports: Option<Value>,
    imports: Option<Value>,
    entries: Vec<String>,
}

/// `paths` patterns with their targets.
type Patterns = Vec<(String, Vec<String>)>;

#[derive(Default, Clone)]
struct Config {
    base_url: Option<String>,
    /// Patterns and targets, with the directory targets are relative to.
    paths: Option<(Patterns, String)>,
}

struct Resolver<'a> {
    input: &'a ProjectInput,
    modules: Vec<Module>,
    by_path: HashMap<String, usize>,
    kinds: HashMap<String, SymbolKind>,
    /// Declarations by enclosing scope (a namespace, or the module id).
    children: HashMap<String, HashMap<String, Vec<String>>>,
    /// Import bindings by scope.
    bindings: HashMap<String, HashMap<String, Vec<Binding>>>,
    /// Export lists inside namespaces and ambient modules: exported name to
    /// local names, by scope.
    scoped_exports: HashMap<String, HashMap<String, Vec<String>>>,
    globals: HashMap<String, Vec<String>>,
    ambient: Vec<(String, String)>,
    packages: Vec<Package>,
    package_at: HashMap<String, usize>,
    package_named: HashMap<String, Vec<usize>>,
    configs: HashMap<String, Config>,
    config_cache: RefCell<HashMap<String, Option<Config>>>,
    resolved: RefCell<HashMap<(usize, String), Option<Resolved>>>,
    out: LanguageResolution,
}

pub fn resolve(input: &ProjectInput, files: &[u32]) -> LanguageResolution {
    let mut resolver = Resolver {
        input,
        modules: Vec::new(),
        by_path: HashMap::new(),
        kinds: HashMap::new(),
        children: HashMap::new(),
        bindings: HashMap::new(),
        scoped_exports: HashMap::new(),
        globals: HashMap::new(),
        ambient: Vec::new(),
        packages: Vec::new(),
        package_at: HashMap::new(),
        package_named: HashMap::new(),
        configs: HashMap::new(),
        config_cache: RefCell::new(HashMap::new()),
        resolved: RefCell::new(HashMap::new()),
        out: LanguageResolution::default(),
    };
    resolver.read_manifests();
    let mut sorted: Vec<u32> = files.to_vec();
    sorted.sort_by(|a, b| {
        input.files[*a as usize]
            .path
            .cmp(&input.files[*b as usize].path)
    });
    for file in sorted {
        resolver.add_module(file);
    }
    resolver.groups();
    resolver.resolve_all();
    resolver.out
}

impl Resolver<'_> {
    fn read_manifests(&mut self) {
        for (path, bytes) in &self.input.manifests {
            let name = path.rsplit('/').next().unwrap_or(path);
            if name == "package.json" {
                let Ok(Value::Object(json)) = serde_json::from_slice::<Value>(bytes) else {
                    continue;
                };
                let dir = directory(path).to_owned();
                let entries = ["types", "typings", "module", "main"]
                    .iter()
                    .filter_map(|field| json.get(*field).and_then(Value::as_str))
                    .map(str::to_owned)
                    .collect();
                let name = json.get("name").and_then(Value::as_str).map(str::to_owned);
                let index = self.packages.len();
                if let Some(name) = &name {
                    self.package_named
                        .entry(name.clone())
                        .or_default()
                        .push(index);
                }
                self.package_at.insert(dir.clone(), index);
                self.packages.push(Package {
                    dir,
                    name,
                    exports: json.get("exports").cloned(),
                    imports: json.get("imports").cloned(),
                    entries,
                });
            } else if name == "tsconfig.json" || name == "jsconfig.json" {
                if let Some(config) = self.load_config(path, 0) {
                    self.configs.insert(path.clone(), config);
                }
            }
        }
    }

    /// A `tsconfig`/`jsconfig` with its relative `extends` chain applied.
    fn load_config(&self, path: &str, depth: usize) -> Option<Config> {
        if depth > 8 {
            return None;
        }
        let json = parse_jsonc(self.input.manifests.get(path)?)?;
        let dir = directory(path);
        let mut config = Config::default();
        let parents: Vec<&str> = match json.get("extends") {
            Some(Value::String(one)) => vec![one.as_str()],
            Some(Value::Array(many)) => many.iter().filter_map(Value::as_str).collect(),
            _ => Vec::new(),
        };
        for parent in parents {
            if !parent.starts_with('.') {
                continue; // A configuration package outside the repository.
            }
            let mut target = join(dir, parent);
            if !target.ends_with(".json") {
                target.push_str(".json");
            }
            if let Some(inherited) =
                normalize(&target).and_then(|t| self.load_config(&t, depth + 1))
            {
                if inherited.base_url.is_some() {
                    config.base_url = inherited.base_url;
                }
                if inherited.paths.is_some() {
                    config.paths = inherited.paths;
                }
            }
        }
        let options = json.get("compilerOptions");
        if let Some(base) = options
            .and_then(|o| o.get("baseUrl"))
            .and_then(Value::as_str)
        {
            config.base_url = normalize(&join(dir, base));
        }
        if let Some(Value::Object(paths)) = options.and_then(|o| o.get("paths")) {
            let patterns = paths
                .iter()
                .map(|(pattern, targets)| {
                    let targets = match targets {
                        Value::Array(list) => list
                            .iter()
                            .filter_map(Value::as_str)
                            .map(str::to_owned)
                            .collect(),
                        Value::String(one) => vec![one.clone()],
                        _ => Vec::new(),
                    };
                    (pattern.clone(), targets)
                })
                .collect();
            config.paths = Some((patterns, dir.to_owned()));
        }
        Some(config)
    }

    /// The configuration governing a directory: the nearest `tsconfig.json`
    /// or `jsconfig.json` at or above it.
    fn config_for(&self, dir: &str) -> Option<Config> {
        if let Some(cached) = self.config_cache.borrow().get(dir) {
            return cached.clone();
        }
        let found = ["tsconfig.json", "jsconfig.json"]
            .iter()
            .find_map(|name| self.configs.get(&join(dir, name)).cloned())
            .or_else(|| {
                (!dir.is_empty())
                    .then(|| self.config_for(directory(dir)))
                    .flatten()
            });
        self.config_cache
            .borrow_mut()
            .insert(dir.to_owned(), found.clone());
        found
    }

    fn add_module(&mut self, file: u32) {
        let path = self.input.files[file as usize].path.clone();
        let model = &self.input.files[file as usize].model;
        let id = format!("{}#", path_component(path.as_bytes()));
        let index = self.modules.len();
        let mut module = Module {
            id: id.clone(),
            file,
            path: path.clone(),
            exports: HashMap::new(),
            stars: Vec::new(),
        };
        let is_typescript = model.language == SourceLanguage::TypeScript;
        // Declarations inside `declare module "…"` do not make a file a module.
        let script = model.imports.iter().all(|i| i.scope.is_some())
            && model.exports.iter().all(|e| e.scope.is_some())
            && !model
                .symbols
                .iter()
                .any(|s| s.parent.is_none() && s.visibility_modifier.as_deref() == Some("export"));
        let global_blocks: HashSet<&str> = model
            .symbols
            .iter()
            .filter(|s| {
                s.kind == SymbolKind::Namespace
                    && s.name == "global"
                    && s.signature == "declare global"
            })
            .map(|s| s.id.as_str())
            .collect();
        for symbol in &model.symbols {
            self.kinds.insert(symbol.id.clone(), symbol.kind);
            let scope = symbol.parent.clone().unwrap_or_else(|| id.clone());
            self.children
                .entry(scope)
                .or_default()
                .entry(symbol.name.clone())
                .or_default()
                .push(symbol.id.clone());
            let ambient = ambient_name(symbol);
            if let (Some(name), None, true) = (ambient, &symbol.parent, script) {
                self.ambient.push((name.to_owned(), symbol.id.clone()));
            }
            let global = match &symbol.parent {
                None => is_typescript && script && ambient.is_none(),
                Some(parent) => global_blocks.contains(parent.as_str()),
            };
            if global && !global_blocks.contains(symbol.id.as_str()) {
                self.globals
                    .entry(symbol.name.clone())
                    .or_default()
                    .push(symbol.id.clone());
            }
            if symbol.parent.is_none() && symbol.visibility_modifier.as_deref() == Some("export") {
                let exported = if symbol.modifiers.iter().any(|m| m == "default") {
                    "default".to_owned()
                } else {
                    symbol.name.clone()
                };
                module
                    .exports
                    .entry(exported)
                    .or_default()
                    .push(ExportSource::Symbol(symbol.id.clone()));
            }
        }
        for export in &model.exports {
            if let (Some(scope), Some(local)) = (&export.scope, &export.local) {
                self.scoped_exports
                    .entry(scope.clone())
                    .or_default()
                    .entry(export.name.clone())
                    .or_default()
                    .push(local.clone());
                continue;
            }
            if let Some(local) = &export.local {
                module
                    .exports
                    .entry(export.name.clone())
                    .or_default()
                    .push(ExportSource::Local(local.clone()));
            }
        }
        for import in &model.imports {
            let ImportSource::Specifier { specifier } = &import.source else {
                continue;
            };
            let imported = match &import.name {
                ImportName::Item { name } => Imported::Named(name.clone()),
                ImportName::Default => Imported::Default,
                ImportName::Namespace => Imported::Namespace,
                ImportName::Glob => {
                    if import.reexport {
                        module.stars.push(specifier.clone());
                    }
                    continue;
                }
                ImportName::Module => continue,
            };
            let binding = Binding {
                specifier: specifier.clone(),
                imported: imported.clone(),
            };
            if import.reexport {
                let exported = match (&import.alias, &imported) {
                    (Some(alias), _) => alias.clone(),
                    (None, Imported::Named(name)) => name.clone(),
                    (None, Imported::Default) => "default".to_owned(),
                    (None, Imported::Namespace) => continue,
                };
                module
                    .exports
                    .entry(exported)
                    .or_default()
                    .push(ExportSource::Reexport(binding));
            } else {
                let local = match (&import.alias, &imported) {
                    (Some(alias), _) => alias.clone(),
                    (None, Imported::Named(name)) => name.clone(),
                    _ => continue,
                };
                let scope = import.scope.clone().unwrap_or_else(|| id.clone());
                self.bindings
                    .entry(scope)
                    .or_default()
                    .entry(local)
                    .or_default()
                    .push(binding);
            }
        }
        let qualified = strip_extension(&path).to_owned();
        for symbol in &model.symbols {
            let mut parts = symbol.scope.clone();
            parts.push(symbol.name.clone());
            self.out.qualified.insert(
                symbol.id.clone(),
                format!("{qualified}:{}", parts.join(".")),
            );
        }
        self.out.modules.push(ModuleInfo {
            file,
            id,
            name: path.rsplit('/').next().unwrap_or(&path).to_owned(),
            signature: format!("module {path}"),
            qualified,
            container: Some(self.group_id(directory(&path))),
        });
        self.by_path.insert(path, index);
        self.modules.push(module);
    }

    fn group_id(&self, dir: &str) -> String {
        if self.package_at.contains_key(dir) {
            format!("package:{dir}")
        } else {
            format!("dir:js:{dir}")
        }
    }

    /// A group for every directory holding a module, and for each of its
    /// ancestors; directories with a `package.json` are packages.
    fn groups(&mut self) {
        let mut dirs = BTreeSet::new();
        for module in &self.modules {
            let mut dir = directory(&module.path);
            loop {
                if !dirs.insert(dir.to_owned()) || dir.is_empty() {
                    break;
                }
                dir = directory(dir);
            }
        }
        for dir in dirs {
            let package = self.package_at.get(&dir).map(|&p| &self.packages[p]);
            let last = dir.rsplit('/').next().unwrap_or(&dir);
            let label = match package.and_then(|p| p.name.clone()) {
                Some(name) => name,
                None if dir.is_empty() => "/".to_owned(),
                None => last.to_owned(),
            };
            self.out.groups.push(Group {
                id: self.group_id(&dir),
                kind: if package.is_some() {
                    GroupKind::Package
                } else {
                    GroupKind::Directory
                },
                label,
                parent: (!dir.is_empty()).then(|| self.group_id(directory(&dir))),
                module: None,
                language: Some(SourceLanguage::JavaScript),
            });
        }
    }

    // --- Specifiers ----------------------------------------------------------

    /// The file module at a path, probing extensions and `index` files.
    fn probe(&self, path: &str) -> Option<usize> {
        self.probe_at(path, 0)
    }

    /// `depth` bounds package entries that lead back to a package directory.
    fn probe_at(&self, path: &str, depth: usize) -> Option<usize> {
        if let Some(&module) = self.by_path.get(path) {
            return Some(module);
        }
        for (javascript, sources) in SOURCE_FOR {
            if let Some(stem) = path.strip_suffix(javascript) {
                if let Some(found) = sources
                    .iter()
                    .find_map(|s| self.by_path.get(&format!("{stem}{s}")))
                {
                    return Some(*found);
                }
            }
        }
        let with = |base: &str| {
            EXTENSIONS
                .iter()
                .find_map(|e| self.by_path.get(&format!("{base}{e}")).copied())
        };
        if let Some(found) = with(path) {
            return Some(found);
        }
        if let Some(found) = with(&join(path, "index")) {
            return Some(found);
        }
        let package = self.package_at.get(path)?;
        self.package_entry(*package, ".", depth + 1)
    }

    /// Probes a path inside a package, falling back from a build output
    /// directory to the same path under `src`.
    fn probe_in_package(&self, package: usize, relative: &str, depth: usize) -> Option<usize> {
        let dir = &self.packages[package].dir;
        let target = normalize(&join(dir, relative))?;
        if let Some(found) = self.probe_at(&target, depth) {
            return Some(found);
        }
        let inner = normalize(relative)?;
        let (first, rest) = inner.split_once('/')?;
        if !OUTPUT_DIRECTORIES.contains(&first) {
            return None;
        }
        self.probe_at(&join(dir, &format!("src/{}", strip_extension(rest))), depth)
    }

    /// A package's module for a subpath (`.` or `./sub`).
    fn package_entry(&self, package: usize, subpath: &str, depth: usize) -> Option<usize> {
        if depth > MAX_DEPTH {
            return None;
        }
        let info = &self.packages[package];
        if let Some(exports) = &info.exports {
            let target = map_lookup(exports, subpath)?;
            return self.probe_in_package(package, &target, depth);
        }
        if subpath == "." {
            info.entries
                .iter()
                .find_map(|entry| self.probe_in_package(package, entry, depth))
                .or_else(|| self.probe_at(&join(&info.dir, "index"), depth))
                .or_else(|| self.probe_at(&join(&info.dir, "src/index"), depth))
        } else {
            self.probe_in_package(package, subpath, depth)
        }
    }

    /// Resolves a specifier written in a module.
    fn specifier(&self, module: usize, specifier: &str) -> Option<Resolved> {
        let key = (module, specifier.to_owned());
        if let Some(cached) = self.resolved.borrow().get(&key) {
            return cached.clone();
        }
        let found = self.specifier_uncached(module, specifier, 0);
        self.resolved.borrow_mut().insert(key, found.clone());
        found
    }

    fn specifier_uncached(&self, module: usize, specifier: &str, depth: usize) -> Option<Resolved> {
        if depth > MAX_DEPTH {
            return None;
        }
        let dir = directory(&self.modules[module].path).to_owned();
        if specifier == "."
            || specifier == ".."
            || specifier.starts_with("./")
            || specifier.starts_with("../")
        {
            return normalize(&join(&dir, specifier))
                .and_then(|path| self.probe(&path))
                .map(Resolved::Module)
                .or_else(|| self.ambient(specifier));
        }
        if specifier.starts_with('/') {
            return None;
        }
        if specifier.starts_with('#') {
            let package = self.package_above(&dir)?;
            let imports = self.packages[package].imports.as_ref()?;
            let target = map_lookup(imports, specifier)?;
            return if target.starts_with("./") {
                self.probe_in_package(package, &target, depth)
                    .map(Resolved::Module)
            } else {
                self.specifier_uncached(module, &target, depth + 1)
            };
        }
        if let Some(builtin) = specifier.strip_prefix("node:") {
            return Some(Resolved::External(external(builtin, true)));
        }
        if specifier.contains(':') {
            return Some(Resolved::External(ExternalKey {
                language: SourceLanguage::JavaScript,
                library: specifier.to_owned(),
                path: vec![specifier.to_owned()],
                standard: false,
            }));
        }
        if let Some(config) = self.config_for(&dir) {
            if let Some((patterns, base)) = &config.paths {
                let base = config.base_url.as_deref().unwrap_or(base);
                if let Some(found) = path_mapping(patterns, specifier)
                    .into_iter()
                    .filter_map(|target| normalize(&join(base, &target)))
                    .find_map(|target| self.probe(&target))
                {
                    return Some(Resolved::Module(found));
                }
            }
            if let Some(base) = &config.base_url {
                if let Some(found) = normalize(&join(base, specifier)).and_then(|p| self.probe(&p))
                {
                    return Some(Resolved::Module(found));
                }
            }
        }
        let (library, subpath) = split_package(specifier);
        if let Some([package]) = self.package_named.get(library).map(Vec::as_slice) {
            let subpath = if subpath.is_empty() {
                ".".to_owned()
            } else {
                format!("./{subpath}")
            };
            if let Some(found) = self.package_entry(*package, &subpath, depth + 1) {
                return Some(Resolved::Module(found));
            }
        }
        if NODE_BUILTINS.contains(&library) {
            return Some(Resolved::External(external(specifier, true)));
        }
        self.ambient(specifier)
            .or_else(|| Some(Resolved::External(external(specifier, false))))
    }

    /// Ambient module declarations matching a specifier (`"*.svg"` matches
    /// `"./logo.svg"`).
    fn ambient(&self, specifier: &str) -> Option<Resolved> {
        let ids: Vec<String> = self
            .ambient
            .iter()
            .filter(|(pattern, _)| wildcard_match(pattern, specifier))
            .map(|(_, id)| id.clone())
            .collect();
        (!ids.is_empty()).then_some(Resolved::Ambient(ids))
    }

    fn package_above(&self, dir: &str) -> Option<usize> {
        let mut current = dir;
        loop {
            if let Some(&package) = self.package_at.get(current) {
                return Some(package);
            }
            if current.is_empty() {
                return None;
            }
            current = directory(current);
        }
    }

    // --- Names ---------------------------------------------------------------

    fn binding(
        &self,
        module: usize,
        binding: &Binding,
        depth: usize,
        visited: &mut HashSet<(usize, String)>,
    ) -> Vec<Entity> {
        match self.specifier(module, &binding.specifier) {
            Some(Resolved::Module(source)) => match &binding.imported {
                Imported::Named(name) => self.export(source, name, depth + 1, visited),
                Imported::Default => self.export(source, "default", depth + 1, visited),
                Imported::Namespace => vec![Entity::Module(source)],
            },
            Some(Resolved::Ambient(ids)) => match &binding.imported {
                Imported::Named(name) => self.members(&ids, name),
                Imported::Default => self.members(&ids, "default"),
                Imported::Namespace => ids.into_iter().map(Entity::Symbol).collect(),
            },
            Some(Resolved::External(mut key)) => {
                if let Imported::Named(name) = &binding.imported {
                    key.path.push(name.clone());
                }
                vec![Entity::External(key)]
            }
            None => Vec::new(),
        }
    }

    /// Declarations of namespaces or ambient modules under a name, including
    /// names exported from their export lists.
    fn members(&self, scopes: &[String], name: &str) -> Vec<Entity> {
        let mut found = Vec::new();
        for scope in scopes {
            let children = self.children.get(scope);
            found.extend(
                children
                    .and_then(|c| c.get(name))
                    .into_iter()
                    .flatten()
                    .cloned(),
            );
            for local in self
                .scoped_exports
                .get(scope)
                .and_then(|e| e.get(name))
                .into_iter()
                .flatten()
            {
                found.extend(
                    children
                        .and_then(|c| c.get(local))
                        .into_iter()
                        .flatten()
                        .cloned(),
                );
            }
        }
        dedup(found.into_iter().map(Entity::Symbol).collect())
    }

    /// What a module exports under a name.
    fn export(
        &self,
        module: usize,
        name: &str,
        depth: usize,
        visited: &mut HashSet<(usize, String)>,
    ) -> Vec<Entity> {
        if depth > MAX_DEPTH || !visited.insert((module, name.to_owned())) {
            return Vec::new();
        }
        let mut found = Vec::new();
        for source in self.modules[module].exports.get(name).into_iter().flatten() {
            match source {
                ExportSource::Symbol(id) => found.push(Entity::Symbol(id.clone())),
                ExportSource::Local(local) => {
                    let scopes = [self.modules[module].id.clone()];
                    if let Some(entities) = self.scoped(module, &scopes, local, depth + 1, visited)
                    {
                        found.extend(entities);
                    }
                }
                ExportSource::Reexport(binding) => {
                    found.extend(self.binding(module, binding, depth + 1, visited))
                }
            }
        }
        if found.is_empty() && name != "default" {
            for star in &self.modules[module].stars {
                let binding = Binding {
                    specifier: star.clone(),
                    imported: Imported::Named(name.to_owned()),
                };
                if let Some(Resolved::External(_)) = self.specifier(module, star) {
                    continue; // Only a last resort, below.
                }
                found.extend(self.binding(module, &binding, depth + 1, visited));
            }
            if found.is_empty() {
                let externals: Vec<&String> = self.modules[module]
                    .stars
                    .iter()
                    .filter(|star| {
                        matches!(self.specifier(module, star), Some(Resolved::External(_)))
                    })
                    .collect();
                if let [only] = externals.as_slice() {
                    let binding = Binding {
                        specifier: (*only).clone(),
                        imported: Imported::Named(name.to_owned()),
                    };
                    found.extend(self.binding(module, &binding, depth + 1, visited));
                }
            }
        }
        dedup(found)
    }

    /// Looks a name up through enclosing scopes; `None` if it is bound in none.
    fn scoped(
        &self,
        module: usize,
        scopes: &[String],
        name: &str,
        depth: usize,
        visited: &mut HashSet<(usize, String)>,
    ) -> Option<Vec<Entity>> {
        for scope in scopes {
            let declared = self.children.get(scope).and_then(|c| c.get(name));
            let imported = self.bindings.get(scope).and_then(|b| b.get(name));
            if declared.is_none() && imported.is_none() {
                continue;
            }
            let mut found: Vec<Entity> = declared
                .into_iter()
                .flatten()
                .map(|id| Entity::Symbol(id.clone()))
                .collect();
            for binding in imported.into_iter().flatten() {
                found.extend(self.binding(module, binding, depth, visited));
            }
            return Some(dedup(found));
        }
        None
    }

    fn resolve_path(&self, module: usize, from: &str, path: &[String]) -> Outcome {
        let Some((first, rest)) = path.split_first() else {
            return Outcome::Unbound;
        };
        let mut scopes = Vec::new();
        let mut current = parent_id(from);
        while let Some(scope) = current {
            scopes.push(scope.to_owned());
            current = parent_id(scope);
        }
        scopes.push(self.modules[module].id.clone());
        let mut entities = match self.scoped(module, &scopes, first, 0, &mut HashSet::new()) {
            Some(found) if found.is_empty() => return Outcome::BrokenImport,
            Some(found) => found,
            None => match self.globals.get(first.as_str()) {
                Some(ids) => ids.iter().map(|id| Entity::Symbol(id.clone())).collect(),
                None => return Outcome::Unbound,
            },
        };
        let mut stopped = Vec::new();
        for segment in rest {
            let mut next = Vec::new();
            for entity in entities {
                match entity {
                    Entity::Module(inner) => {
                        next.extend(self.export(inner, segment, 0, &mut HashSet::new()))
                    }
                    Entity::Symbol(id) => {
                        let nested = self.members(std::slice::from_ref(&id), segment);
                        if nested.is_empty() {
                            // A static member or enum variant of a declaration.
                            stopped.push(Entity::Symbol(id));
                        } else {
                            next.extend(nested);
                        }
                    }
                    Entity::External(mut key) => {
                        key.path.push(segment.clone());
                        next.push(Entity::External(key));
                    }
                }
            }
            entities = next;
            if entities.is_empty() {
                break;
            }
        }
        entities.extend(stopped);
        // A module used as a value is its default export (CommonJS
        // `module.exports = …` required as a whole).
        let entities: Vec<Entity> = entities
            .into_iter()
            .flat_map(|entity| match entity {
                Entity::Module(inner) => {
                    let default = self.export(inner, "default", 0, &mut HashSet::new());
                    if default.is_empty() {
                        vec![Entity::Module(inner)]
                    } else {
                        default
                    }
                }
                other => vec![other],
            })
            .collect();
        let entities = dedup(entities);
        if entities.is_empty() {
            return Outcome::Missing;
        }
        if self.ambiguous(&entities) {
            return Outcome::Ambiguous;
        }
        Outcome::Found(entities)
    }

    /// Declarations from different modules are ambiguous unless they merge
    /// (interfaces and namespaces, as global augmentations do).
    fn ambiguous(&self, entities: &[Entity]) -> bool {
        let mut modules = HashSet::new();
        let mut mergeable = true;
        for entity in entities {
            match entity {
                Entity::Symbol(id) => {
                    modules.insert(file_module_id(id).to_owned());
                    mergeable &= matches!(
                        self.kinds.get(id),
                        Some(SymbolKind::Interface | SymbolKind::Namespace)
                    );
                }
                Entity::Module(module) => {
                    modules.insert(self.modules[*module].id.clone());
                    mergeable = false;
                }
                Entity::External(_) => {}
            }
        }
        modules.len() > 1 && !mergeable
    }

    fn resolve_all(&mut self) {
        let mut references = Vec::new();
        let mut imports = Vec::new();
        let mut diagnostics = LanguageResolution::default();
        for index in 0..self.modules.len() {
            let file = self.modules[index].file;
            let model = &self.input.files[file as usize].model;
            for (position, reference) in model.references.iter().enumerate() {
                let declared = !matches!(reference.kind, ReferenceKind::Use | ReferenceKind::Call);
                let shown = reference.path.join(".");
                let targets = match self.resolve_path(index, &reference.from, &reference.path) {
                    Outcome::Found(entities) => self.targets(entities),
                    Outcome::Unbound | Outcome::BrokenImport => Vec::new(),
                    Outcome::Missing => {
                        if declared {
                            diagnostics.unresolved(&shown, reference.span);
                        }
                        Vec::new()
                    }
                    Outcome::Ambiguous => {
                        if declared {
                            diagnostics.ambiguous(&shown, reference.span);
                        }
                        Vec::new()
                    }
                };
                references.push((file, position, targets));
            }
            for import in &model.imports {
                let ImportSource::Specifier { specifier } = &import.source else {
                    continue;
                };
                let own = self.modules[index].id.clone();
                let entities = match (self.specifier(index, specifier), &import.name) {
                    (None, _) => {
                        diagnostics.unresolved(specifier, import.span);
                        Vec::new()
                    }
                    (Some(_), ImportName::Item { name }) => self.import_names(
                        index,
                        specifier,
                        Imported::Named(name.clone()),
                        import.span,
                        &mut diagnostics,
                    ),
                    (Some(_), ImportName::Default) => self.import_names(
                        index,
                        specifier,
                        Imported::Default,
                        import.span,
                        &mut diagnostics,
                    ),
                    (Some(Resolved::Module(source)), _) => vec![Entity::Module(source)],
                    (Some(Resolved::Ambient(ids)), _) => {
                        ids.into_iter().map(Entity::Symbol).collect()
                    }
                    (Some(Resolved::External(key)), _) => vec![Entity::External(key)],
                };
                let targets = self
                    .targets(entities)
                    .into_iter()
                    .filter(|t| !matches!(t, Target::Symbol(id) if file_module_id(id) == own))
                    .collect();
                imports.push((own, targets, import.span));
            }
        }
        self.out.references = references;
        self.out.imports = imports;
        self.out.diagnostics.extend(diagnostics.diagnostics);
    }

    fn import_names(
        &self,
        module: usize,
        specifier: &str,
        imported: Imported,
        span: SourceSpan,
        diagnostics: &mut LanguageResolution,
    ) -> Vec<Entity> {
        let shown = match &imported {
            Imported::Named(name) => name.clone(),
            _ => "default".to_owned(),
        };
        let binding = Binding {
            specifier: specifier.to_owned(),
            imported,
        };
        let found = self.binding(module, &binding, 0, &mut HashSet::new());
        if found.is_empty() {
            diagnostics.unresolved(&format!("{shown} from \"{specifier}\""), span);
        } else if self.ambiguous(&found) {
            diagnostics.ambiguous(&format!("{shown} from \"{specifier}\""), span);
            return Vec::new();
        }
        found
    }

    fn targets(&self, entities: Vec<Entity>) -> Vec<Target> {
        entities
            .into_iter()
            .map(|entity| match entity {
                Entity::Module(module) => Target::Symbol(self.modules[module].id.clone()),
                Entity::Symbol(id) => Target::Symbol(id),
                Entity::External(key) => Target::External(key),
            })
            .collect()
    }
}

/// The module name a `declare module "name"` declaration provides.
fn ambient_name(symbol: &Symbol) -> Option<&str> {
    let quoted = symbol
        .signature
        .split_whitespace()
        .any(|word| word.starts_with('"') || word.starts_with('\''));
    (symbol.kind == SymbolKind::Namespace && quoted).then_some(symbol.name.as_str())
}

fn external(specifier: &str, standard: bool) -> ExternalKey {
    let (library, subpath) = split_package(specifier);
    let mut path = vec![library.to_owned()];
    path.extend(
        subpath
            .split('/')
            .filter(|s| !s.is_empty())
            .map(str::to_owned),
    );
    ExternalKey {
        language: SourceLanguage::JavaScript,
        library: library.to_owned(),
        path,
        standard,
    }
}

/// `@scope/name/sub` is package `@scope/name` and subpath `sub`.
fn split_package(specifier: &str) -> (&str, &str) {
    let mut end = 0;
    let parts = if specifier.starts_with('@') { 2 } else { 1 };
    for (count, (index, _)) in specifier.match_indices('/').enumerate() {
        if count + 1 == parts {
            end = index;
            break;
        }
    }
    if end == 0 {
        (specifier, "")
    } else {
        (&specifier[..end], &specifier[end + 1..])
    }
}

fn strip_extension(path: &str) -> &str {
    for extension in [".d.ts", ".d.mts", ".d.cts"].iter().chain(EXTENSIONS) {
        if let Some(stem) = path.strip_suffix(extension) {
            return stem;
        }
    }
    path
}

fn wildcard_match(pattern: &str, text: &str) -> bool {
    match pattern.split_once('*') {
        None => pattern == text,
        Some((prefix, suffix)) => {
            text.len() >= prefix.len() + suffix.len()
                && text.starts_with(prefix)
                && text.ends_with(suffix)
        }
    }
}

/// The targets of the `paths` pattern matching a specifier: an exact
/// pattern, else the wildcard pattern with the longest prefix.
fn path_mapping(patterns: &Patterns, specifier: &str) -> Vec<String> {
    if let Some((_, targets)) = patterns.iter().find(|(pattern, _)| pattern == specifier) {
        return targets.clone();
    }
    let best = patterns
        .iter()
        .filter_map(|(pattern, targets)| {
            let (prefix, suffix) = pattern.split_once('*')?;
            wildcard_match(pattern, specifier).then(|| {
                let star = &specifier[prefix.len()..specifier.len() - suffix.len()];
                (prefix.len(), pattern.clone(), star.to_owned(), targets)
            })
        })
        .max_by(|a, b| a.0.cmp(&b.0).then_with(|| b.1.cmp(&a.1)));
    match best {
        Some((_, _, star, targets)) => targets.iter().map(|t| t.replacen('*', &star, 1)).collect(),
        None => Vec::new(),
    }
}

/// The target of a subpath in a package `exports` or `imports` map.
fn map_lookup(map: &Value, subpath: &str) -> Option<String> {
    let Value::Object(entries) = map else {
        return (subpath == ".").then(|| condition_target(map)).flatten();
    };
    let keyed = entries
        .keys()
        .any(|key| key.starts_with('.') || key.starts_with('#'));
    if !keyed {
        return (subpath == ".").then(|| condition_target(map)).flatten();
    }
    if let Some(value) = entries.get(subpath) {
        return condition_target(value);
    }
    let (key, value) = entries
        .iter()
        .filter(|(key, _)| key.contains('*') && wildcard_match(key, subpath))
        .max_by(|a, b| {
            let prefix = |k: &str| k.split_once('*').map_or(0, |(p, _)| p.len());
            prefix(a.0).cmp(&prefix(b.0)).then_with(|| b.0.cmp(a.0))
        })?;
    let (prefix, suffix) = key.split_once('*')?;
    let star = &subpath[prefix.len()..subpath.len() - suffix.len()];
    Some(condition_target(value)?.replacen('*', star, 1))
}

fn condition_target(value: &Value) -> Option<String> {
    match value {
        Value::String(target) => Some(target.clone()),
        Value::Array(items) => items.iter().find_map(condition_target),
        Value::Object(conditions) => CONDITIONS
            .iter()
            .filter_map(|key| conditions.get(*key))
            .find_map(condition_target),
        _ => None,
    }
}

/// Parses JSON with comments and trailing commas, as `tsconfig.json` allows.
fn parse_jsonc(bytes: &[u8]) -> Option<Value> {
    let text = std::str::from_utf8(bytes).ok()?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    let mut in_string = false;
    let mut pending_comma = false;
    while let Some(c) = chars.next() {
        if in_string {
            out.push(c);
            if c == '\\' {
                if let Some(escaped) = chars.next() {
                    out.push(escaped);
                }
            } else if c == '"' {
                in_string = false;
            }
            continue;
        }
        match c {
            '/' if chars.peek() == Some(&'/') => {
                for next in chars.by_ref() {
                    if next == '\n' {
                        out.push('\n');
                        break;
                    }
                }
            }
            '/' if chars.peek() == Some(&'*') => {
                chars.next();
                let mut previous = ' ';
                for next in chars.by_ref() {
                    if previous == '*' && next == '/' {
                        break;
                    }
                    previous = next;
                }
                out.push(' ');
            }
            ',' => {
                if pending_comma {
                    out.push(',');
                }
                pending_comma = true;
            }
            c if c.is_whitespace() => out.push(c),
            c => {
                if pending_comma && c != '}' && c != ']' {
                    out.push(',');
                }
                pending_comma = false;
                if c == '"' {
                    in_string = true;
                }
                out.push(c);
            }
        }
    }
    serde_json::from_str(&out).ok()
}

fn dedup(entities: Vec<Entity>) -> Vec<Entity> {
    let mut out: Vec<Entity> = Vec::with_capacity(entities.len());
    for entity in entities {
        if !out.contains(&entity) {
            out.push(entity);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_configuration_with_comments_and_trailing_commas() {
        let text = br#"{
            // paths
            "compilerOptions": { /* base */ "baseUrl": ".", "paths": { "@/*": ["src/*",], }, },
            "include": ["a//b", "c/*d*/"],
        }"#;
        let json = parse_jsonc(text).expect("parses");
        assert_eq!(json["compilerOptions"]["baseUrl"], ".");
        assert_eq!(json["include"][0], "a//b");
        assert_eq!(json["include"][1], "c/*d*/");
    }

    #[test]
    fn maps_paths_and_package_subpaths() {
        let patterns = vec![
            ("@/*".to_owned(), vec!["src/*".to_owned()]),
            ("@/ui/*".to_owned(), vec!["ui/*".to_owned()]),
            ("config".to_owned(), vec!["cfg/index".to_owned()]),
        ];
        assert_eq!(path_mapping(&patterns, "@/ui/button"), vec!["ui/button"]);
        assert_eq!(path_mapping(&patterns, "@/model"), vec!["src/model"]);
        assert_eq!(path_mapping(&patterns, "config"), vec!["cfg/index"]);
        assert!(path_mapping(&patterns, "other").is_empty());

        let exports: Value = serde_json::from_str(
            r#"{ ".": { "types": "./dist/index.d.ts", "import": "./dist/index.js" },
                 "./features/*": "./dist/features/*.js" }"#,
        )
        .unwrap();
        assert_eq!(
            map_lookup(&exports, ".").as_deref(),
            Some("./dist/index.d.ts")
        );
        assert_eq!(
            map_lookup(&exports, "./features/a").as_deref(),
            Some("./dist/features/a.js")
        );
        assert_eq!(map_lookup(&exports, "./missing"), None);
        assert_eq!(split_package("@scope/pkg/sub/x"), ("@scope/pkg", "sub/x"));
        assert_eq!(split_package("react"), ("react", ""));
        assert_eq!(strip_extension("src/a.d.ts"), "src/a");
    }
}
