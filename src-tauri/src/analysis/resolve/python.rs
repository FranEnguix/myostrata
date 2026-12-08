//! Python: module names from regular packages (`__init__.py` chains), static
//! absolute and relative imports, `from … import *` honoring `__all__`,
//! attribute paths through modules and nested classes, and the builtins.
//! Imports are never executed and `sys.path` is not consulted.

use std::collections::{BTreeMap, HashMap, HashSet};

use super::{
    directory, file_module_id, join, ExternalKey, LanguageResolution, ModuleInfo, Target, MAX_DEPTH,
};
use crate::analysis::architecture::{Group, GroupKind, ProjectInput};
use crate::analysis::model::{ImportName, ImportSource, ReferenceKind, SourceSpan};
use crate::analysis::parse::SourceLanguage;
use crate::analysis::syntax::path_component;

const BUILTINS: &[&str] = &[
    "abs",
    "aiter",
    "all",
    "anext",
    "any",
    "ascii",
    "bin",
    "bool",
    "breakpoint",
    "bytearray",
    "bytes",
    "callable",
    "chr",
    "classmethod",
    "compile",
    "complex",
    "delattr",
    "dict",
    "dir",
    "divmod",
    "enumerate",
    "eval",
    "exec",
    "exit",
    "filter",
    "float",
    "format",
    "frozenset",
    "getattr",
    "globals",
    "hasattr",
    "hash",
    "help",
    "hex",
    "id",
    "input",
    "int",
    "isinstance",
    "issubclass",
    "iter",
    "len",
    "list",
    "locals",
    "map",
    "max",
    "memoryview",
    "min",
    "next",
    "object",
    "oct",
    "open",
    "ord",
    "pow",
    "print",
    "property",
    "quit",
    "range",
    "repr",
    "reversed",
    "round",
    "set",
    "setattr",
    "slice",
    "sorted",
    "staticmethod",
    "str",
    "sum",
    "super",
    "tuple",
    "type",
    "vars",
    "zip",
    "__import__",
    "NotImplemented",
    "Ellipsis",
    "BaseException",
    "Exception",
    "ArithmeticError",
    "AssertionError",
    "AttributeError",
    "BlockingIOError",
    "BrokenPipeError",
    "BufferError",
    "ChildProcessError",
    "ConnectionAbortedError",
    "ConnectionError",
    "ConnectionRefusedError",
    "ConnectionResetError",
    "EOFError",
    "EnvironmentError",
    "FileExistsError",
    "FileNotFoundError",
    "FloatingPointError",
    "GeneratorExit",
    "IOError",
    "ImportError",
    "IndentationError",
    "IndexError",
    "InterruptedError",
    "IsADirectoryError",
    "KeyError",
    "KeyboardInterrupt",
    "LookupError",
    "MemoryError",
    "ModuleNotFoundError",
    "NameError",
    "NotADirectoryError",
    "NotImplementedError",
    "OSError",
    "OverflowError",
    "PermissionError",
    "ProcessLookupError",
    "RecursionError",
    "ReferenceError",
    "RuntimeError",
    "StopAsyncIteration",
    "StopIteration",
    "SyntaxError",
    "SystemError",
    "SystemExit",
    "TabError",
    "TimeoutError",
    "TypeError",
    "UnboundLocalError",
    "UnicodeDecodeError",
    "UnicodeEncodeError",
    "UnicodeError",
    "UnicodeTranslateError",
    "ValueError",
    "ZeroDivisionError",
    "Warning",
    "UserWarning",
    "DeprecationWarning",
    "PendingDeprecationWarning",
    "SyntaxWarning",
    "RuntimeWarning",
    "FutureWarning",
    "ImportWarning",
    "UnicodeWarning",
    "BytesWarning",
    "ResourceWarning",
    "EncodingWarning",
    "ExceptionGroup",
    "BaseExceptionGroup",
];

/// Top-level modules of the standard library (a stable subset of
/// `sys.stdlib_module_names`).
const STANDARD_MODULES: &[&str] = &[
    "__future__",
    "abc",
    "argparse",
    "array",
    "ast",
    "asyncio",
    "atexit",
    "base64",
    "binascii",
    "bisect",
    "builtins",
    "bz2",
    "calendar",
    "cmath",
    "cmd",
    "codecs",
    "collections",
    "colorsys",
    "concurrent",
    "configparser",
    "contextlib",
    "contextvars",
    "copy",
    "copyreg",
    "cProfile",
    "csv",
    "ctypes",
    "curses",
    "dataclasses",
    "datetime",
    "dbm",
    "decimal",
    "difflib",
    "dis",
    "doctest",
    "email",
    "encodings",
    "enum",
    "errno",
    "faulthandler",
    "fcntl",
    "filecmp",
    "fileinput",
    "fnmatch",
    "fractions",
    "ftplib",
    "functools",
    "gc",
    "getopt",
    "getpass",
    "gettext",
    "glob",
    "graphlib",
    "grp",
    "gzip",
    "hashlib",
    "heapq",
    "hmac",
    "html",
    "http",
    "imaplib",
    "importlib",
    "inspect",
    "io",
    "ipaddress",
    "itertools",
    "json",
    "keyword",
    "linecache",
    "locale",
    "logging",
    "lzma",
    "mailbox",
    "marshal",
    "math",
    "mimetypes",
    "mmap",
    "multiprocessing",
    "netrc",
    "numbers",
    "operator",
    "os",
    "pathlib",
    "pdb",
    "pickle",
    "pkgutil",
    "platform",
    "plistlib",
    "poplib",
    "posix",
    "pprint",
    "profile",
    "pstats",
    "pty",
    "pwd",
    "py_compile",
    "pyclbr",
    "pydoc",
    "queue",
    "quopri",
    "random",
    "re",
    "readline",
    "reprlib",
    "resource",
    "rlcompleter",
    "runpy",
    "sched",
    "secrets",
    "select",
    "selectors",
    "shelve",
    "shlex",
    "shutil",
    "signal",
    "site",
    "smtplib",
    "socket",
    "socketserver",
    "sqlite3",
    "ssl",
    "stat",
    "statistics",
    "string",
    "stringprep",
    "struct",
    "subprocess",
    "symtable",
    "sys",
    "sysconfig",
    "syslog",
    "tabnanny",
    "tarfile",
    "tempfile",
    "termios",
    "textwrap",
    "threading",
    "time",
    "timeit",
    "tkinter",
    "token",
    "tokenize",
    "tomllib",
    "trace",
    "traceback",
    "tracemalloc",
    "tty",
    "turtle",
    "types",
    "typing",
    "unicodedata",
    "unittest",
    "urllib",
    "uuid",
    "venv",
    "warnings",
    "wave",
    "weakref",
    "webbrowser",
    "winreg",
    "winsound",
    "wsgiref",
    "xml",
    "xmlrpc",
    "zipapp",
    "zipfile",
    "zipimport",
    "zlib",
    "zoneinfo",
    "typing_extensions",
];

#[derive(Clone, Debug, PartialEq, Eq)]
struct Spec {
    level: u32,
    module: Vec<String>,
}

#[derive(Clone, Debug)]
enum Binding {
    /// `import a.b` binds `a`; `import a.b as x` binds `x` to `a.b`.
    Module(Vec<String>),
    /// `from spec import name`.
    From(Spec, String),
}

struct Module {
    id: String,
    file: u32,
    dotted: Vec<String>,
    is_package: bool,
    root: String,
    items: HashMap<String, Vec<String>>,
    bindings: HashMap<String, Vec<Binding>>,
    globs: Vec<Spec>,
    all: Option<Vec<String>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Entity {
    Module(usize),
    /// A namespace package or a package without its own file.
    Package(Vec<String>, String),
    Symbol(String),
    External(ExternalKey),
    Ignored,
}

struct Resolver<'a> {
    input: &'a ProjectInput,
    modules: Vec<Module>,
    by_name: HashMap<Vec<String>, Vec<usize>>,
    /// Every leading part of a module name (`a`, `a.b` for `a.b.c`).
    prefixes: HashSet<Vec<String>>,
    /// Nested declarations by parent and name.
    children: HashMap<String, HashMap<String, Vec<String>>>,
    out: LanguageResolution,
}

pub fn resolve(input: &ProjectInput, files: &[u32]) -> LanguageResolution {
    let paths: HashSet<&str> = files
        .iter()
        .map(|&f| input.files[f as usize].path.as_str())
        .collect();
    let mut resolver = Resolver {
        input,
        modules: Vec::new(),
        by_name: HashMap::new(),
        prefixes: HashSet::new(),
        children: HashMap::new(),
        out: LanguageResolution::default(),
    };
    let mut sorted: Vec<u32> = files.to_vec();
    sorted.sort_by(|a, b| {
        input.files[*a as usize]
            .path
            .cmp(&input.files[*b as usize].path)
    });
    for file in sorted {
        let path = input.files[file as usize].path.as_str();
        // A stub beside its implementation describes the same module.
        if let Some(stem) = path.strip_suffix(".pyi") {
            if paths.contains(format!("{stem}.py").as_str()) {
                continue;
            }
        }
        resolver.add_module(file, &paths);
    }
    resolver.groups();
    resolver.resolve_all();
    resolver.out
}

impl Resolver<'_> {
    fn add_module(&mut self, file: u32, paths: &HashSet<&str>) {
        let path = self.input.files[file as usize].path.clone();
        let is_package_dir = |dir: &str| {
            !dir.is_empty()
                && (paths.contains(join(dir, "__init__.py").as_str())
                    || paths.contains(join(dir, "__init__.pyi").as_str()))
        };
        let name = path.rsplit('/').next().unwrap_or(&path);
        let stem = name
            .strip_suffix(".pyi")
            .or_else(|| name.strip_suffix(".py"))
            .unwrap_or(name);
        let mut dir = directory(&path).to_owned();
        let mut packages = Vec::new();
        while is_package_dir(&dir) {
            packages.push(dir.rsplit('/').next().unwrap_or(&dir).to_owned());
            dir = directory(&dir).to_owned();
        }
        packages.reverse();
        let is_package = stem == "__init__";
        let mut dotted = packages;
        if !is_package {
            dotted.push(stem.to_owned());
        }
        if dotted.is_empty() {
            dotted.push(stem.to_owned());
        }
        let id = format!("{}#", path_component(path.as_bytes()));
        let model = &self.input.files[file as usize].model;
        let mut module = Module {
            id: id.clone(),
            file,
            dotted: dotted.clone(),
            is_package,
            root: dir,
            items: HashMap::new(),
            bindings: HashMap::new(),
            globs: Vec::new(),
            all: None,
        };
        for symbol in &model.symbols {
            match &symbol.parent {
                None => module
                    .items
                    .entry(symbol.name.clone())
                    .or_default()
                    .push(symbol.id.clone()),
                Some(parent) => self
                    .children
                    .entry(parent.clone())
                    .or_default()
                    .entry(symbol.name.clone())
                    .or_default()
                    .push(symbol.id.clone()),
            }
        }
        for import in &model.imports {
            let ImportSource::Python {
                level,
                module: source,
            } = &import.source
            else {
                continue;
            };
            let spec = Spec {
                level: *level,
                module: source.clone(),
            };
            match &import.name {
                ImportName::Module => {
                    let (local, target) = match &import.alias {
                        Some(alias) => (alias.clone(), source.clone()),
                        None => (source[0].clone(), vec![source[0].clone()]),
                    };
                    module
                        .bindings
                        .entry(local)
                        .or_default()
                        .push(Binding::Module(target));
                }
                ImportName::Item { name } => {
                    let local = import.alias.clone().unwrap_or_else(|| name.clone());
                    module
                        .bindings
                        .entry(local)
                        .or_default()
                        .push(Binding::From(spec, name.clone()));
                }
                ImportName::Glob => module.globs.push(spec),
                _ => {}
            }
        }
        if !model.exports.is_empty() {
            module.all = Some(model.exports.iter().map(|e| e.name.clone()).collect());
        }
        let qualified = dotted.join(".");
        self.out.modules.push(ModuleInfo {
            file,
            id,
            name: dotted.last().cloned().unwrap_or_default(),
            signature: format!(
                "{} {qualified}",
                if is_package { "package" } else { "module" }
            ),
            qualified: qualified.clone(),
            container: None,
        });
        for symbol in &model.symbols {
            let mut parts = vec![qualified.clone()];
            parts.extend(symbol.scope.iter().cloned());
            parts.push(symbol.name.clone());
            self.out
                .qualified
                .insert(symbol.id.clone(), parts.join("."));
        }
        let index = self.modules.len();
        for end in 1..=dotted.len() {
            self.prefixes.insert(dotted[..end].to_vec());
        }
        self.by_name.entry(dotted).or_default().push(index);
        self.modules.push(module);
    }

    /// Import roots contain packages; a module sits in its package's group.
    fn groups(&mut self) {
        let mut roots: BTreeMap<String, ()> = BTreeMap::new();
        let mut containers = Vec::new();
        for module in &self.modules {
            roots.insert(module.root.clone(), ());
            let package = &module.dotted[..module.dotted.len().saturating_sub(1)];
            let container = (!package.is_empty())
                .then(|| self.find(package, &module.root))
                .flatten()
                .map(|p| format!("module:{}", self.modules[p].id))
                .unwrap_or_else(|| format!("pyroot:{}", module.root));
            containers.push(container);
        }
        for root in roots.keys() {
            self.out.groups.push(Group {
                id: format!("pyroot:{root}"),
                kind: GroupKind::Package,
                label: if root.is_empty() {
                    "/".to_owned()
                } else {
                    root.clone()
                },
                parent: None,
                module: None,
                language: Some(SourceLanguage::Python),
            });
        }
        for (info, container) in self.out.modules.iter_mut().zip(containers) {
            info.container = Some(container);
        }
    }

    /// The module with a dotted name, preferring the importer's root.
    fn find(&self, dotted: &[String], root: &str) -> Option<usize> {
        let candidates = self.by_name.get(dotted)?;
        if let Some(&same) = candidates.iter().find(|&&c| self.modules[c].root == root) {
            return Some(same);
        }
        match candidates.as_slice() {
            [only] => Some(*only),
            _ => None,
        }
    }

    fn has_prefix(&self, dotted: &[String]) -> bool {
        self.prefixes.contains(dotted)
    }

    /// Resolves a module specification from a module.
    fn module_spec(&self, from: usize, spec: &Spec) -> Option<Entity> {
        let importer = &self.modules[from];
        let mut base: Vec<String> = if spec.level == 0 {
            Vec::new()
        } else {
            let mut package = importer.dotted.clone();
            if !importer.is_package {
                package.pop();
            }
            for _ in 1..spec.level {
                package.pop()?;
            }
            package
        };
        base.extend(spec.module.iter().cloned());
        self.dotted_entity(&base, &importer.root, spec.level == 0)
    }

    fn dotted_entity(&self, dotted: &[String], root: &str, absolute: bool) -> Option<Entity> {
        if dotted.is_empty() {
            return None;
        }
        if let Some(module) = self.find(dotted, root) {
            return Some(Entity::Module(module));
        }
        if self.by_name.contains_key(dotted) {
            return None; // Several roots define it: ambiguous.
        }
        if self.has_prefix(dotted) {
            return Some(Entity::Package(dotted.to_vec(), root.to_owned()));
        }
        if absolute && !self.has_prefix(&dotted[..1]) {
            return Some(Entity::External(ExternalKey {
                language: SourceLanguage::Python,
                library: dotted[0].clone(),
                path: dotted.to_vec(),
                standard: STANDARD_MODULES.contains(&dotted[0].as_str()),
            }));
        }
        None
    }

    fn lookup(
        &self,
        module: usize,
        name: &str,
        depth: usize,
        visited: &mut HashSet<(usize, String)>,
    ) -> Vec<Entity> {
        if depth > MAX_DEPTH || !visited.insert((module, name.to_owned())) {
            return Vec::new();
        }
        let scope = &self.modules[module];
        let mut found: Vec<Entity> = scope
            .items
            .get(name)
            .into_iter()
            .flatten()
            .map(|id| Entity::Symbol(id.clone()))
            .collect();
        if found.is_empty() {
            for binding in scope.bindings.get(name).into_iter().flatten() {
                match binding {
                    Binding::Module(dotted) => {
                        found.extend(self.dotted_entity(dotted, &scope.root, true));
                    }
                    Binding::From(spec, imported) => {
                        found.extend(self.imported_name(
                            module,
                            spec,
                            imported,
                            depth + 1,
                            visited,
                        ));
                    }
                }
            }
        }
        if found.is_empty() {
            for spec in &scope.globs {
                if let Some(Entity::Module(source)) = self.module_spec(module, spec) {
                    let public = match &self.modules[source].all {
                        Some(all) => all.iter().any(|n| n == name),
                        None => !name.starts_with('_'),
                    };
                    if public {
                        found.extend(self.lookup(source, name, depth + 1, visited));
                    }
                }
            }
        }
        dedup(found)
    }

    /// `from spec import name`: a declaration or binding of the module, or a
    /// submodule.
    fn imported_name(
        &self,
        module: usize,
        spec: &Spec,
        name: &str,
        depth: usize,
        visited: &mut HashSet<(usize, String)>,
    ) -> Vec<Entity> {
        match self.module_spec(module, spec) {
            Some(Entity::Module(source)) => {
                let found = self.lookup(source, name, depth, visited);
                if !found.is_empty() {
                    return found;
                }
                let mut dotted = self.modules[source].dotted.clone();
                if !self.modules[source].is_package {
                    return Vec::new();
                }
                dotted.push(name.to_owned());
                self.dotted_entity(&dotted, &self.modules[source].root, false)
                    .into_iter()
                    .collect()
            }
            Some(Entity::Package(mut dotted, root)) => {
                dotted.push(name.to_owned());
                self.dotted_entity(&dotted, &root, false)
                    .into_iter()
                    .collect()
            }
            Some(Entity::External(mut key)) => {
                key.path.push(name.to_owned());
                vec![Entity::External(key)]
            }
            _ => Vec::new(),
        }
    }

    fn resolve_path(&self, module: usize, path: &[String]) -> Vec<Entity> {
        let Some((first, rest)) = path.split_first() else {
            return Vec::new();
        };
        let mut current = self.lookup(module, first, 0, &mut HashSet::new());
        if current.is_empty() && BUILTINS.contains(&first.as_str()) {
            return vec![Entity::Ignored];
        }
        let mut stopped = Vec::new();
        for segment in rest {
            let mut next = Vec::new();
            for entity in current {
                match entity {
                    Entity::Module(inner) => {
                        let mut found = self.lookup(inner, segment, 0, &mut HashSet::new());
                        if found.is_empty() {
                            let mut dotted = self.modules[inner].dotted.clone();
                            dotted.push(segment.clone());
                            found.extend(self.dotted_entity(
                                &dotted,
                                &self.modules[inner].root,
                                false,
                            ));
                        }
                        next.extend(found);
                    }
                    Entity::Package(mut dotted, root) => {
                        dotted.push(segment.clone());
                        next.extend(self.dotted_entity(&dotted, &root, false));
                    }
                    Entity::Symbol(id) => match self.children.get(&id).and_then(|c| c.get(segment))
                    {
                        Some(nested) => {
                            next.extend(nested.iter().map(|n| Entity::Symbol(n.clone())))
                        }
                        None => stopped.push(Entity::Symbol(id)),
                    },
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

    fn resolve_all(&mut self) {
        let input = self.input;
        for index in 0..self.modules.len() {
            let file = self.modules[index].file;
            let model = &input.files[file as usize].model;
            for (position, reference) in model.references.iter().enumerate() {
                let entities = self.resolve_path(index, &reference.path);
                // A name whose own import failed was reported at the import.
                let broken = entities.is_empty()
                    && reference.path.first().is_some_and(|first| {
                        self.modules[index].bindings.contains_key(first)
                            && self.lookup(index, first, 0, &mut HashSet::new()).is_empty()
                    });
                let declared =
                    !broken && !matches!(reference.kind, ReferenceKind::Use | ReferenceKind::Call);
                let targets = self.targets(entities, &reference.path, reference.span, declared);
                self.out.references.push((file, position, targets));
            }
            for import in &model.imports {
                let ImportSource::Python {
                    level,
                    module: source,
                } = &import.source
                else {
                    continue;
                };
                let spec = Spec {
                    level: *level,
                    module: source.clone(),
                };
                let entities = match &import.name {
                    ImportName::Module if *level == 0 => self
                        .dotted_entity(source, &self.modules[index].root, true)
                        .into_iter()
                        .collect(),
                    ImportName::Item { name } => {
                        self.imported_name(index, &spec, name, 0, &mut HashSet::new())
                    }
                    ImportName::Glob => self.module_spec(index, &spec).into_iter().collect(),
                    _ => Vec::new(),
                };
                let mut shown = vec![format!(
                    "{}{}",
                    ".".repeat(*level as usize),
                    source.join(".")
                )];
                if let ImportName::Item { name } = &import.name {
                    shown.push(name.clone());
                }
                let shown = if source.is_empty() && *level > 0 {
                    vec![format!(
                        "{}{}",
                        shown[0],
                        shown.get(1).map_or("", String::as_str)
                    )]
                } else {
                    shown
                };
                let targets = self.targets(entities, &shown, import.span, true);
                let own = self.modules[index].id.clone();
                let targets = targets
                    .into_iter()
                    .filter(|t| !matches!(t, Target::Symbol(id) if file_module_id(id) == own))
                    .collect();
                self.out.imports.push((own, targets, import.span));
            }
        }
    }

    fn targets(
        &mut self,
        entities: Vec<Entity>,
        path: &[String],
        span: SourceSpan,
        declared: bool,
    ) -> Vec<Target> {
        if entities.is_empty() {
            if declared {
                self.out.unresolved(&path.join("."), span);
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
                Entity::Package(..) | Entity::Ignored => {}
            }
        }
        // Conditional definitions share a module and a name; declarations from
        // different modules are ambiguous.
        let modules: HashSet<&str> = targets
            .iter()
            .filter_map(|t| match t {
                Target::Symbol(id) => Some(file_module_id(id)),
                Target::External(_) => None,
            })
            .collect();
        if modules.len() > 1 {
            if declared {
                self.out.ambiguous(&path.join("."), span);
            }
            return Vec::new();
        }
        targets
    }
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
