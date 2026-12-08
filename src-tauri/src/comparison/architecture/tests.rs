use super::*;
use crate::analysis::architecture::{build, is_manifest, InputFile, ProjectInput};
use crate::analysis::extract_file;
use crate::analysis::parse::Grammar;
use crate::git::ObjectFormat;
use crate::snapshot::blob_id::blob_id;

/// A snapshot's architecture with the bytes of its analyzed files.
struct Project {
    architecture: Architecture,
    bytes: Vec<(String, Vec<u8>)>,
}

fn project(files: &[(&str, &str)]) -> Project {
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
fn side<'a>(this: &'a Project, other: &Project) -> Side<'a> {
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

fn run(a: &Project, b: &Project, renames: &[(&str, &str)]) -> ArchitectureComparison {
    let renames: Vec<(String, String)> = renames
        .iter()
        .map(|(x, y)| ((*x).to_owned(), (*y).to_owned()))
        .collect();
    let first = compare(&side(a, b), &side(b, a), &renames);
    let second = compare(&side(a, b), &side(b, a), &renames);
    assert_eq!(first, second, "comparison is deterministic");
    first
}

/// The change for a symbol, by its B identifier, or its A identifier when
/// it has none.
fn change<'c>(comparison: &'c ArchitectureComparison, id: &str) -> &'c SymbolChange {
    comparison
        .symbols
        .iter()
        .find(|c| c.target.as_deref() == Some(id))
        .or_else(|| {
            comparison
                .symbols
                .iter()
                .find(|c| c.target.is_none() && c.base.as_deref() == Some(id))
        })
        .unwrap_or_else(|| panic!("no change for {id}: {:#?}", comparison.symbols))
}

fn lines(added: u32, removed: u32) -> Option<LineCounts> {
    Some(LineCounts { added, removed })
}

#[test]
fn identical_snapshots_are_unchanged() {
    let files = [
        (
            "app/models.py",
            "class User:\n    def __init__(self, name):\n        self.name = name\n",
        ),
        (
            "app/service.py",
            "from .models import User\n\n\ndef make():\n    return User(\"x\")\n",
        ),
    ];
    let (a, b) = (project(&files), project(&files));
    let comparison = run(&a, &b, &[]);
    assert!(!comparison.symbols.is_empty());
    for symbol in &comparison.symbols {
        assert_eq!(symbol.status, ChangeStatus::Unchanged, "{symbol:?}");
        assert_eq!(symbol.strategy, Some(SymbolMatchStrategy::Identity));
        assert!(!symbol.moved && !symbol.renamed);
    }
    assert!(comparison
        .edges
        .iter()
        .all(|e| e.status == EdgeStatus::Unchanged));
    assert_eq!(
        comparison.totals.unchanged as usize,
        comparison.symbols.len()
    );
    assert!(!comparison.limited);
}

#[test]
fn reports_modified_added_and_deleted_symbols_with_members_and_lines() {
    let a = project(&[(
        "app/models.py",
        "class User:\n    def __init__(self, name):\n        self.name = name\n\n\
         class Role:\n    def label(self):\n        return \"admin\"\n\n\
         def helper():\n    return 1\n",
    )]);
    let b = project(&[(
        "app/models.py",
        "class User:\n    def __init__(self, name):\n        self.name = name\n\n\
         class Role:\n    def label(self):\n        return \"owner\"\n\n    def rank(self):\n        return 2\n\n\
         def create():\n    return User(\"x\")\n",
    )]);
    let comparison = run(&a, &b, &[]);

    // A new incident relationship changes User's structure, not its source.
    let user = change(&comparison, "app/models.py#class:User");
    assert_eq!(user.status, ChangeStatus::Modified);
    assert!(user.structural);
    assert_eq!(user.lines, lines(0, 0));
    assert_eq!(user.strategy, Some(SymbolMatchStrategy::Identity));
    assert_eq!(user.edges_added, 1, "the new call targets User");

    let role = change(&comparison, "app/models.py#class:Role");
    assert_eq!(role.status, ChangeStatus::Modified);
    assert!(!role.structural);
    assert_eq!(role.lines, lines(4, 1));
    assert_eq!(
        role.members,
        [
            MemberChange {
                base: Some("fn:label".into()),
                target: Some("fn:label".into()),
                status: ChangeStatus::Modified,
                lines: lines(1, 1),
            },
            MemberChange {
                base: None,
                target: Some("fn:rank".into()),
                status: ChangeStatus::Added,
                lines: lines(2, 0),
            },
        ]
    );

    let helper = change(&comparison, "app/models.py#fn:helper");
    assert_eq!(
        (helper.status, helper.lines),
        (ChangeStatus::Deleted, lines(0, 2))
    );
    let create = change(&comparison, "app/models.py#fn:create");
    assert_eq!(
        (create.status, create.lines),
        (ChangeStatus::Added, lines(2, 0))
    );
    assert_eq!(create.edges_added, 1);

    // The module changed through its rows: one function out, one in.
    let module = change(&comparison, "app/models.py#");
    assert_eq!(module.status, ChangeStatus::Modified);
    assert_eq!(module.lines, lines(2, 2));

    assert_eq!(
        (
            comparison.totals.added,
            comparison.totals.deleted,
            comparison.totals.modified
        ),
        (1, 1, 3)
    );
    assert_eq!(comparison.totals.members_changed, 2);
    assert_eq!(comparison.totals.edges_added, 1);
}

#[test]
fn renamed_files_relocate_their_declarations() {
    let shapes = "export class Circle {\n  radius = 1;\n  area(): number {\n    return 3.14 * this.radius * this.radius;\n  }\n}\n";
    let a = project(&[
        ("src/shapes.ts", shapes),
        ("src/main.ts", "import { Circle } from \"./shapes\";\n\nexport function run() {\n  return new Circle();\n}\n"),
    ]);
    let b = project(&[
        ("src/geometry/shapes.ts", shapes),
        ("src/main.ts", "import { Circle } from \"./geometry/shapes\";\n\nexport function run() {\n  return new Circle();\n}\n"),
    ]);
    let comparison = run(&a, &b, &[("src/shapes.ts", "src/geometry/shapes.ts")]);

    let circle = change(&comparison, "src/geometry/shapes.ts#class:Circle");
    assert_eq!(circle.base.as_deref(), Some("src/shapes.ts#class:Circle"));
    assert_eq!(circle.strategy, Some(SymbolMatchStrategy::Relocation));
    assert_eq!(circle.status, ChangeStatus::Relocated);
    assert!(circle.moved && !circle.renamed);
    assert!(circle.members.is_empty());

    let module = change(&comparison, "src/geometry/shapes.ts#");
    assert_eq!(module.base.as_deref(), Some("src/shapes.ts#"));
    assert_eq!(module.status, ChangeStatus::Relocated);

    // The call into the relocated class is the same relationship.
    let run_fn = change(&comparison, "src/main.ts#fn:run");
    assert_eq!(run_fn.status, ChangeStatus::Unchanged);
    assert!(
        comparison
            .edges
            .iter()
            .all(|e| e.status == EdgeStatus::Unchanged),
        "{:#?}",
        comparison.edges
    );
    assert_eq!(
        (comparison.totals.moved, comparison.totals.relocated),
        (2, 2)
    );
}

#[test]
fn declarations_moved_between_files_keep_their_identity_by_name() {
    let parse = "def parse(text):\n    return text.split()\n";
    let a = project(&[
        (
            "tools/a.py",
            &format!("{parse}\n\ndef keep():\n    return 0\n"),
        ),
        ("tools/b.py", "def other():\n    return 1\n"),
    ]);
    let b = project(&[
        ("tools/a.py", "def keep():\n    return 0\n"),
        (
            "tools/b.py",
            &format!("def other():\n    return 1\n\n\n{parse}"),
        ),
    ]);
    let comparison = run(&a, &b, &[]);

    let moved = change(&comparison, "tools/b.py#fn:parse");
    assert_eq!(moved.base.as_deref(), Some("tools/a.py#fn:parse"));
    assert_eq!(moved.strategy, Some(SymbolMatchStrategy::Name));
    assert!(moved.strategy.unwrap().inferred());
    assert_eq!(moved.status, ChangeStatus::Relocated);
    assert!(moved.moved);
    assert_eq!(moved.lines, lines(0, 0));

    let keep = change(&comparison, "tools/a.py#fn:keep");
    assert_eq!(keep.status, ChangeStatus::Unchanged);

    // Each module lost or gained the function's lines.
    let from = change(&comparison, "tools/a.py#");
    assert_eq!(
        (from.status, from.lines),
        (ChangeStatus::Modified, lines(0, 2))
    );
    let to = change(&comparison, "tools/b.py#");
    assert_eq!((to.status, to.lines), (ChangeStatus::Modified, lines(2, 0)));
}

const ACCOUNT: &str = "pub struct Account {\n    pub id: u64,\n    pub owner: String,\n    pub balance: i64,\n    pub history: Vec<i64>,\n    pub frozen: bool,\n    pub currency: String,\n}\n";

#[test]
fn renamed_declarations_match_by_exact_fingerprint() {
    let a = project(&[
        ("Cargo.toml", "[package]\nname = \"bank\"\n"),
        ("src/lib.rs", ACCOUNT),
    ]);
    let b = project(&[
        ("Cargo.toml", "[package]\nname = \"bank\"\n"),
        ("src/lib.rs", &ACCOUNT.replace("Account", "Ledger")),
    ]);
    let comparison = run(&a, &b, &[]);
    let ledger = change(&comparison, "src/lib.rs#struct:Ledger");
    assert_eq!(ledger.base.as_deref(), Some("src/lib.rs#struct:Account"));
    assert_eq!(ledger.strategy, Some(SymbolMatchStrategy::Fingerprint));
    assert_eq!(ledger.similarity, Some(100));
    assert!(ledger.renamed && !ledger.moved);
    assert_eq!(ledger.status, ChangeStatus::Relocated);
    assert_eq!(ledger.lines, lines(1, 1));
    assert_eq!(comparison.totals.renamed, 1);
}

#[test]
fn renamed_and_edited_declarations_match_by_similarity() {
    let edited = ACCOUNT.replace("Account", "Ledger").replace(
        "    pub frozen: bool,\n",
        "    pub frozen: bool,\n    pub limit: i64,\n",
    );
    let a = project(&[
        ("Cargo.toml", "[package]\nname = \"bank\"\n"),
        ("src/lib.rs", ACCOUNT),
    ]);
    let b = project(&[
        ("Cargo.toml", "[package]\nname = \"bank\"\n"),
        ("src/lib.rs", &edited),
    ]);
    let comparison = run(&a, &b, &[]);
    let ledger = change(&comparison, "src/lib.rs#struct:Ledger");
    assert_eq!(ledger.base.as_deref(), Some("src/lib.rs#struct:Account"));
    assert_eq!(ledger.strategy, Some(SymbolMatchStrategy::Similarity));
    let score = ledger.similarity.expect("similarity");
    assert!((85..100).contains(&score), "{score}");
    assert_eq!(ledger.status, ChangeStatus::Modified);
    assert_eq!(
        ledger
            .members
            .iter()
            .map(|m| (m.target.as_deref(), m.status))
            .collect::<Vec<_>>(),
        [(Some("field:limit"), ChangeStatus::Added)]
    );
}

#[test]
fn small_or_ambiguous_declarations_are_not_matched_structurally() {
    // Two equally good candidates: neither leads by the required gap.
    let twin = ACCOUNT.replace("Account", "Wallet");
    let a = project(&[
        ("Cargo.toml", "[package]\nname = \"bank\"\n"),
        ("src/lib.rs", ACCOUNT),
    ]);
    let b = project(&[
        ("Cargo.toml", "[package]\nname = \"bank\"\n"),
        (
            "src/lib.rs",
            &format!("{}\n{twin}", ACCOUNT.replace("Account", "Ledger")),
        ),
    ]);
    let comparison = run(&a, &b, &[]);
    assert_eq!(
        change(&comparison, "src/lib.rs#struct:Account").status,
        ChangeStatus::Deleted
    );
    assert_eq!(
        change(&comparison, "src/lib.rs#struct:Ledger").status,
        ChangeStatus::Added
    );
    assert_eq!(
        change(&comparison, "src/lib.rs#struct:Wallet").status,
        ChangeStatus::Added
    );

    // Too few tokens to be informative.
    let a = project(&[
        ("Cargo.toml", "[package]\nname = \"bank\"\n"),
        ("src/lib.rs", "pub struct A { x: u8 }\n"),
    ]);
    let b = project(&[
        ("Cargo.toml", "[package]\nname = \"bank\"\n"),
        ("src/lib.rs", "pub struct B { x: u8 }\n"),
    ]);
    let comparison = run(&a, &b, &[]);
    assert_eq!(
        change(&comparison, "src/lib.rs#struct:A").status,
        ChangeStatus::Deleted
    );
    assert_eq!(
        change(&comparison, "src/lib.rs#struct:B").status,
        ChangeStatus::Added
    );
}

#[test]
fn relationship_changes_make_the_source_structurally_modified() {
    let a = project(&[
        (
            "app/people.py",
            "class User:\n    pass\n\n\nclass Guest:\n    pass\n",
        ),
        (
            "app/admin.py",
            "from .people import User as Base\n\n\nclass Admin(Base):\n    pass\n",
        ),
    ]);
    let b = project(&[
        (
            "app/people.py",
            "class User:\n    pass\n\n\nclass Guest:\n    pass\n",
        ),
        (
            "app/admin.py",
            "from .people import Guest as Base\n\n\nclass Admin(Base):\n    pass\n",
        ),
    ]);
    let comparison = run(&a, &b, &[]);
    let admin = change(&comparison, "app/admin.py#class:Admin");
    assert_eq!(admin.status, ChangeStatus::Modified);
    assert!(admin.structural, "the declaration's own text is unchanged");
    assert_eq!((admin.edges_added, admin.edges_removed), (1, 1));
    assert_eq!(admin.lines, lines(0, 0));

    // The import is the module's own dependency.
    let module = change(&comparison, "app/admin.py#");
    assert_eq!(module.status, ChangeStatus::Modified);
    assert!(module.structural);

    // Targets count the changes (supertype and import) and are structurally
    // modified by them; their own module is not.
    let user = change(&comparison, "app/people.py#class:User");
    assert_eq!(
        (user.status, user.structural, user.edges_removed),
        (ChangeStatus::Modified, true, 2)
    );
    let guest = change(&comparison, "app/people.py#class:Guest");
    assert_eq!(
        (guest.status, guest.structural, guest.edges_added),
        (ChangeStatus::Modified, true, 2)
    );
    let people = change(&comparison, "app/people.py#");
    assert_eq!(people.status, ChangeStatus::Unchanged);

    let kinds: Vec<(EdgeStatus, Option<&str>)> = comparison
        .edges
        .iter()
        .filter(|e| e.status != EdgeStatus::Unchanged)
        .map(|e| (e.status, e.target.as_deref().or(e.base.as_deref())))
        .collect();
    assert_eq!(
        kinds,
        [
            (
                EdgeStatus::Removed,
                Some("dependency|app/admin.py#|app/people.py#class:User|")
            ),
            (
                EdgeStatus::Removed,
                Some("generalization|app/admin.py#class:Admin|app/people.py#class:User|")
            ),
            (
                EdgeStatus::Added,
                Some("dependency|app/admin.py#|app/people.py#class:Guest|")
            ),
            (
                EdgeStatus::Added,
                Some("generalization|app/admin.py#class:Admin|app/people.py#class:Guest|")
            ),
        ]
    );
}

#[test]
fn unanalyzable_counterparts_make_changes_unknown() {
    let a = project(&[
        (
            "app/models.py",
            "class User:\n    pass\n\n\nclass Role:\n    pass\n",
        ),
        ("app/gone.py", "class Old:\n    pass\n"),
    ]);
    let mut b = project(&[(
        "app/models.py",
        "class User:\n    pass\n\n\nclass Fresh:\n    pass\n",
    )]);
    // B's file could not be fully analyzed: Role may still be there.
    b.architecture.files[0].status = AnalysisStatus::Partial;
    let comparison = run(&a, &b, &[]);
    assert_eq!(
        change(&comparison, "app/models.py#class:Role").status,
        ChangeStatus::Unknown
    );
    assert_eq!(
        change(&comparison, "app/models.py#class:Fresh").status,
        ChangeStatus::Added
    );
    // A deleted file is certain.
    assert_eq!(
        change(&comparison, "app/gone.py#class:Old").status,
        ChangeStatus::Deleted
    );

    // Without a complete manifest, a path missing from B proves nothing.
    let b = project(&[(
        "app/models.py",
        "class User:\n    pass\n\n\nclass Role:\n    pass\n",
    )]);
    let (base, mut target) = (side(&a, &b), side(&b, &a));
    target.manifest_complete = false;
    let comparison = compare(&base, &target, &[]);
    assert_eq!(
        change(&comparison, "app/gone.py#class:Old").status,
        ChangeStatus::Unknown
    );
    assert_eq!(
        change(&comparison, "app/gone.py#").status,
        ChangeStatus::Unknown
    );
    assert_eq!(comparison.totals.unknown, 2);
}

#[test]
fn missing_bytes_leave_line_counts_unknown() {
    let a = project(&[("app/models.py", "class User:\n    name = 1\n")]);
    let b = project(&[("app/models.py", "class User:\n    name = 2\n")]);
    let base = side(&a, &b);
    let mut target = side(&b, &a);
    target.bytes.clear();
    let comparison = compare(&base, &target, &[]);
    let user = change(&comparison, "app/models.py#class:User");
    assert_eq!((user.status, user.lines), (ChangeStatus::Unknown, None));
    assert!(comparison.limited);
}

#[test]
fn repeated_declarations_pair_by_signature_not_position() {
    let a = project(&[(
        "lib/api.py",
        "from typing import overload\n\n\n@overload\ndef load(x: int) -> int: ...\n\n\n@overload\ndef load(x: str) -> str: ...\n",
    )]);
    let b = project(&[(
        "lib/api.py",
        "from typing import overload\n\n\n@overload\ndef load(x: bytes) -> bytes: ...\n\n\n@overload\ndef load(x: int) -> int: ...\n\n\n@overload\ndef load(x: str) -> str: ...\n",
    )]);
    let comparison = run(&a, &b, &[]);
    let pairs: Vec<(Option<&str>, Option<&str>, ChangeStatus)> = comparison
        .symbols
        .iter()
        .filter(|c| {
            c.target
                .as_deref()
                .or(c.base.as_deref())
                .is_some_and(|id| id.contains("load"))
        })
        .map(|c| (c.base.as_deref(), c.target.as_deref(), c.status))
        .collect();
    // The first B overload is new; the old two are unchanged.
    assert!(
        pairs.contains(&(None, Some("lib/api.py#fn:load"), ChangeStatus::Added))
            && pairs.contains(&(
                Some("lib/api.py#fn:load"),
                Some("lib/api.py#fn:load~2"),
                ChangeStatus::Unchanged
            ))
            && pairs.contains(&(
                Some("lib/api.py#fn:load~2"),
                Some("lib/api.py#fn:load~3"),
                ChangeStatus::Unchanged
            )),
        "{pairs:#?}"
    );
}

#[test]
fn externals_are_compared_by_identifier() {
    let a = project(&[(
        "tool.py",
        "import os\n\n\ndef run():\n    return os.getcwd()\n",
    )]);
    let b = project(&[(
        "tool.py",
        "import sys\n\n\ndef run():\n    return sys.argv\n",
    )]);
    let comparison = run(&a, &b, &[]);
    let statuses: Vec<(&str, ChangeStatus)> = comparison
        .externals
        .iter()
        .map(|e| (e.id.as_str(), e.status))
        .collect();
    assert!(
        statuses.contains(&("external:python:sys", ChangeStatus::Added)),
        "{statuses:?}"
    );
    assert!(statuses
        .iter()
        .any(|(id, s)| id.starts_with("external:python:os") && *s == ChangeStatus::Deleted));
}

#[test]
fn overloaded_members_pair_by_signature() {
    let a = project(&[(
        "lib/api.py",
        "from typing import overload\n\n\nclass Api:\n    @overload\n    \
         def get(self, x: int) -> int: ...\n\n    @overload\n    \
         def get(self, x: str) -> str: ...\n",
    )]);
    let b = project(&[(
        "lib/api.py",
        "from typing import overload\n\n\nclass Api:\n    @overload\n    \
         def get(self, x: bytes) -> bytes: ...\n\n    @overload\n    \
         def get(self, x: int) -> int: ...\n\n    @overload\n    \
         def get(self, x: str) -> str: ...\n",
    )]);
    let comparison = run(&a, &b, &[]);
    let api = change(&comparison, "lib/api.py#class:Api");
    assert_eq!(api.status, ChangeStatus::Modified);
    assert_eq!(
        api.members,
        [MemberChange {
            base: None,
            target: Some("fn:get".into()),
            status: ChangeStatus::Added,
            lines: api.members[0].lines,
        }],
        "only the new overload changed"
    );

    // A changed overload is not paired with a different one by name alone.
    let c = project(&[(
        "lib/api.py",
        "from typing import overload\n\n\nclass Api:\n    @overload\n    \
         def get(self, x: int) -> int: ...\n\n    @overload\n    \
         def get(self, x: bytes) -> bytes: ...\n",
    )]);
    let comparison = run(&a, &c, &[]);
    let statuses: Vec<(Option<&str>, Option<&str>, ChangeStatus)> =
        change(&comparison, "lib/api.py#class:Api")
            .members
            .iter()
            .map(|m| (m.base.as_deref(), m.target.as_deref(), m.status))
            .collect();
    assert_eq!(
        statuses,
        [
            (Some("fn:get~2"), None, ChangeStatus::Deleted),
            (None, Some("fn:get~2"), ChangeStatus::Added),
        ]
    );
}

#[test]
fn a_rename_alone_is_a_relocation_but_an_edit_is_a_modification() {
    let before =
        "class Account:\n    def copy(self) -> \"Account\":\n        return Account()\n\n    \
                  def describe(self, accounts):\n        return [a.owner for a in accounts]\n\n    \
                  def total(self, accounts):\n        return sum(a.balance for a in accounts)\n\n    \
                  class Entry:\n        def parent(self) -> \"Account\":\n            return None\n";
    let a = project(&[("bank/core.py", before)]);
    // Every whole-word use of the name changes with it; the `accounts`
    // parameter is another identifier.
    let b = project(&[("bank/core.py", &before.replace("Account", "Ledger"))]);
    let comparison = run(&a, &b, &[]);
    let ledger = change(&comparison, "bank/core.py#class:Ledger");
    assert_eq!(ledger.base.as_deref(), Some("bank/core.py#class:Account"));
    assert!(ledger.renamed);
    assert_eq!(ledger.status, ChangeStatus::Relocated);
    assert!(ledger.members.is_empty(), "{:?}", ledger.members);
    assert_eq!(ledger.lines, lines(4, 4));

    // A nested declaration is neither renamed nor modified by its owner's
    // rename, even where it mentions the owner.
    let entry = change(&comparison, "bank/core.py#class:Ledger/class:Entry");
    assert_eq!(
        entry.base.as_deref(),
        Some("bank/core.py#class:Account/class:Entry")
    );
    assert!(!entry.renamed);
    assert_eq!(entry.status, ChangeStatus::Unchanged);
    assert_eq!(entry.lines, lines(1, 1));

    let edited = before
        .replace("Account", "Ledger")
        .replace("a.owner", "a.holder");
    let b = project(&[("bank/core.py", &edited)]);
    let comparison = run(&a, &b, &[]);
    let ledger = change(&comparison, "bank/core.py#class:Ledger");
    assert!(ledger.renamed);
    assert_eq!(ledger.status, ChangeStatus::Modified);
    assert!(!ledger.structural);
}

#[test]
fn replaces_whole_identifiers_only() {
    let text = b"User UserId user_User $User User. (User) \xc3\xa9User Team User";
    let renames = [("User", "Member"), ("Team", "User")];
    assert_eq!(
        String::from_utf8(rename_identifiers(text, &renames)).unwrap(),
        "Member UserId user_User $User Member. (Member) \u{e9}User User Member",
        "one pass: a new name is never renamed again"
    );
    assert_eq!(rename_identifiers(b"a b", &[]), b"a b");
}
