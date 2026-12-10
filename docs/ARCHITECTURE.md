# Architecture

Myostrata is a Tauri 2 desktop application. The Rust backend owns every
repository read, snapshot, comparison and piece of authoritative state. The
WebView frontend (React, strict TypeScript) renders typed models it receives
over a small set of IPC commands and sends back only explicit user actions.

```
┌────────────── main window ──────────────┐   ┌──── comparison windows ────┐
│ React UI (src/app, src/features)        │   │ React UI (src/compare)     │
└───────────────┬─────────────────────────┘   └─────────────┬──────────────┘
                │ typed IPC (src/services/ipc.ts)            │
┌───────────────┴────────────────────────────────────────────┴──────────────┐
│ app::commands / app::windows   validate the calling window and arguments  │
│ app::session                   one open repository: generations, caches   │
│ comparison, diff               file pairing, line diffs                    │
│ snapshot, revisions            immutable snapshots, refs, history graph    │
│ git                            the only place that starts Git              │
└───────────────────────────────────────────────────────────────────────────┘
```

## Backend modules (`src-tauri/src`)

| Module | Responsibility |
|---|---|
| `git` | Locates Git, checks its version, and runs it through a single sanitized runner. Also the long-running `cat-file --batch-command` object reader and lossless repository paths. |
| `repository` | Discovers the working-tree root from any selected folder, rejects bare repositories and `.git` directories, and keeps Git's ownership (`safe.directory`) checks in force. |
| `revisions` | Endpoints (Working tree, Staging area, HEAD, commits, branches, tags), the A/B selection rules, refs, commit parsing and the history graph with lane assignment. |
| `snapshot` | Immutable snapshots of a commit tree, the staging area and the working tree, a size-bounded blob cache, and Git-compatible blob hashing. |
| `comparison` | Pairs files between two snapshots (same path, identical content, similar content) and computes statuses and line counts; pairs declarations, members and relationships between two analyses. |
| `diff` | Line splitting with exact terminators, Myers diff, aligned rows, hunks and the line-ending summary. |
| `analysis` | Parses Rust, Python, JavaScript and TypeScript with bundled Tree-sitter grammars and extracts each file's declarations, members, imports, exports and the names they mention. |
| `settings` | Versioned settings stored outside any repository, with atomic writes and corruption recovery. |
| `live` | Watches the open repository (working tree and the Git metadata that decides what endpoints resolve to), debounces and classifies changes, and falls back to periodic fingerprint checks when notifications are unreliable. |
| `actions` | Explicit actions that change the repository (branch switching, temporary worktrees), with the checks they run first and the overrides that keep repository-configured programs (content filters, hooks) from running. |
| `export` | Checks the SVG the interface draws for an export, plans its pixel and page sizes against the limits, and renders PNG (resvg) and vector PDF (svg2pdf) with the bundled diagram fonts. |
| `layouts` | Manual diagram positions per repository (keyed by the Git common directory) in the application data folder, validated on load and save, written atomically. |
| `app` | Application state, the open session, IPC commands, DTOs and the comparison-window registry. |

## Git safety boundary

Passive analysis never executes code from the analyzed repository and never
writes to it. Every Git invocation goes through `git::command`:

- the absolute Git executable, never a shell, with arguments as separate values;
- a cleared environment plus a short allowlist, and fixed variables such as
  `GIT_TERMINAL_PROMPT=0`, `GIT_OPTIONAL_LOCKS=0` and `GIT_NO_LAZY_FETCH=1`;
- global options `--no-pager --no-replace-objects --literal-pathspecs
  --no-optional-locks --no-lazy-fetch` and `-c` overrides that disable
  fsmonitor, the untracked cache, credential helpers, external diff tools,
  signature display and automatic garbage collection;
- `core.hooksPath` pointing at an empty directory owned by the application;
- bounded output, a timeout and cancellation (processes are killed on drop).

Opening a repository also checks the object stores it borrows from
(`objects/info/alternates`, followed as deep as Git follows it). Each must be
an existing local Git object folder, and Windows network paths are refused
before they are touched (`repository::check_alternates`). The rest of the
review is in [SECURITY_REVIEW.md](SECURITY_REVIEW.md).

Working-tree files are read by the backend directly (no filters or textconv),
without following symbolic links or junctions, and hashed with Git's blob
format to compare them with the index and commits.
`app::tests::passive_analysis_runs_no_repository_programs_and_writes_nothing`
installs canary hooks, filters, textconv, fsmonitor, pager and external diff
programs and checks that none runs and that `.git` stays byte-identical;
`live::tests::fingerprints_never_run_repository_filters` does the same for
live-update checks.

## Repository actions

Actions that change the repository (`actions`) run only on an explicit
request, one at a time (`AppState::actions`), through the same runner and
safety options. They add command-local overrides that empty every content
filter driver the effective configuration defines (`actions::filters`), so a
filter can never run; names that `-c` cannot spell exactly make the action
unavailable.

Switching to a local branch (`actions::switch`) is preceded by a check that
the user sees in a confirmation dialog, and that runs again immediately before
Git starts. A switch is refused when the destination is not a valid existing
local branch or is checked out in another worktree; when a merge, rebase,
cherry-pick, revert or bisect is in progress; when the index has conflicts,
staged changes, skip-worktree or assume-unchanged entries, or sparse checkout
is on; when tracked files have unstaged changes (`diff-files` with filters
emptied, so a filtered file counts as changed) or untracked, non-ignored files
exist; when submodule commits differ; when a file the switch writes would
replace, or go inside, an ignored file or directory; when destination paths
differ only in letter case on a case-insensitive file system; and when a file
the switch writes uses a configured content filter (attributes of both the
current and destination trees). Git then runs `switch --no-guess
--no-recurse-submodules --no-overwrite-ignore` with hooks and filters
disabled and `core.protectNTFS`/`core.protectHFS` on. The switch is never
cancelled, forced or rolled back; afterwards HEAD is read again and a failure
reports where it stands.

Temporary worktrees (`actions::worktrees`) are detached checkouts of one
commit in `<root>/<random id>/<repository name>`, recorded with their root in
`<data>/worktrees/manifest.json` before `git worktree add --detach` runs (with
hooks and every content filter disabled). The root is `<data>/worktrees`
unless the user chose another folder in Settings: an existing plain folder,
given by its full path and resolved, that Git finds inside no repository or
worktree, checked when it is chosen and again before each creation. The
manifest never moves, and worktrees created before a change of folder stay
where they are and stay managed; the chosen folder itself is never removed. Creation is refused when the commit
is missing, when a configured content filter applies to any of its files,
when there is not enough free space, or when the folder is a link or lies
inside the repository; files whose filter is not configured (such as LFS
pointers) are reported. A clean worktree of the same commit is reused. Each
worktree is checked again whenever it is listed, reused or removed: still a
plain folder where it was created, registered to the same common directory,
detached at its commit with a single HEAD reflog entry, and free of
operations, flagged index entries, staged, modified, untracked or ignored
files and submodule content. Only then does `git worktree remove` (without
force) run, on request or when the application quits; the empty parent
folder is then removed with a non-recursive call. Quitting (closing the main
window, or an exit request from the system or the application menu) is held
once and announced to the interface, which calls `prepare_quit`: comparison
windows close, the session's work is cancelled, any action finishes, and the
unchanged worktrees are removed (`AppState::shut_down`, which runs once and
also runs on `RunEvent::Exit`). The interface then quits at once, or first
lists the worktrees of this session that were kept, with their paths, the
reason and how to remove them. A second close or exit request goes through, so
a stuck interface never prevents quitting. Everything else is kept, marked protected with the reason,
and listed with its path. Records are dropped only when both the folder and
Git's registration are gone; a damaged manifest is set aside, which leaves its
worktrees unmanaged and therefore untouched.

Edit A and Edit B (`actions::editor`) open a compared file in the user's
editor, only on request and only as it is displayed. A working-tree file opens
while it still has the displayed blob ID, read the way a capture reads it
(real parent folders, a regular file, no link followed); when it changed, a
live view may open the current file on a second request, and a frozen window
offers only a copy. Staged content is never opened as if it were the file on
disk: a copy is offered instead. A commit's file opens from a temporary
worktree of that commit, created or reused (and verified unchanged either way)
only after a confirmation that explains worktrees. Links and submodules are
never opened. The editor is the system's text editor (Notepad from the
Windows folder, `open -t` on macOS, and elsewhere the default application for
`text/plain` through `xdg-mime` and `gtk-launch`; never the file's own
association, which may be an interpreter) or a program the user chose by its
full path: on Windows an `.exe` or `.com` file, never a script that the
command shell would interpret, and never a file inside the repository, its
Git folders or any worktree folder. It is started directly with separate
arguments, in which `{file}` and `{line}` are replaced; nothing in the
repository's configuration is consulted.

Fetch (`actions::fetch`) is the only action that uses the network. The
repository's configuration is untrusted, so each remote is checked before it
is offered: its URL after rewrites must be HTTPS, SSH or an absolute local
path, without a password, a remote helper (`<helper>::`, `ext::`) or a host
that SSH would read as an option; it is refused when a URL rewrite from the
repository changes it, when it sets `vcs`, `uploadpack` or a proxy, or when a
refspec writes outside `refs/remotes/<name>/` (negative refspecs and
non-forced `refs/tags/*:refs/tags/*` are accepted). The fetch itself resets
`credential.helper` and adds back only the helpers from the system and global
scopes, takes `core.sshCommand` from those scopes only, forces
`http.sslVerify` (including URL-specific keys), and refuses repository-scope
proxies, certificate authorities, client certificates, cookie files and DNS
overrides. Only the needed protocols are allowed (`file` only for a local
remote), redirects are followed for the initial request only, and bundle
URIs are disabled. `git fetch --porcelain --no-recurse-submodules --no-prune
--no-auto-gc --no-auto-maintenance --no-write-commit-graph` then runs with
the user's SSH agent and proxy variables, a 30-minute limit and a
cancellation token (`cancel_fetch`), and the porcelain output becomes the list
of ref updates shown to the user. Unless a token saved in Myostrata applies
(see Authentication), Git asks the user's credential manager or SSH agent,
and prompts stay disabled.

## Authentication

Local reading needs no account, and nothing contacts a server at startup.
For fetch, Git signs in with the user's own setup (credential helpers from
the user's and system configuration, SSH keys and agents), or with a token
saved in Myostrata (`auth`).

- **Git Credential Manager** (`auth::gcm`). Settings → Accounts reads, on
  demand, the helpers Git asks for GitHub.com and GCM's version, help
  (`github login --browser`) and accounts (`github list`). Sign-in runs
  `git credential-manager github login --browser`, which opens the system
  browser; GCM keeps the result in its own store, and fetch uses it through
  the user's helper configuration. GCM commands run from the app's empty
  folder with `GIT_CEILING_DIRECTORIES` set to its parent, so no repository's
  configuration or aliases apply. Signing out of GCM is separate from
  removing a Myostrata token and asks for confirmation.
- **Saved tokens** (`auth::tokens`). The secret is kept in the operating
  system's secure storage through `keyring`, or in memory for the session
  only; `accounts.json` in the configuration folder holds the host,
  optional repository, user name and the last outcome.
- **Handing a token to Git** (`auth::broker`, `auth::helper`). When a token
  covers the fetch's HTTPS URL (after rewrites), the app opens a channel (a
  named pipe that refuses remote clients on Windows, a Unix socket in a new
  `0700` folder elsewhere) and runs the fetch with `credential.helper` reset
  and set to `!'<Myostrata executable>' git-credential` alone, with
  `credential.useHttpPath=true`. Git runs the executable, which detects the
  `git-credential` argument in `main` before the application starts,
  forwards Git's request with the channel's one-time key (both from the
  environment), and prints the answer. The app answers only HTTPS requests
  for the saved host and repository, at most four times, compares the key
  and secrets in constant time, and records Git's `store` (accepted) or
  `erase` (rejected). The channel closes when the fetch ends. The token never
  appears in arguments, environment variables, files or logs.

## Comparisons and generations

The main window's comparison is a numbered generation. Starting a new one
cancels the previous one, and a result that is no longer current is rejected
with `STALE_GENERATION`, so an old answer can never replace a newer one. Both
sides of a generation are resolved against one ref snapshot.

Live updates (`live`, `app::live`) never recompute anything themselves. The
watcher reports kinds of change (working tree, index, refs, ignore rules, or
lost events) to every window with a revision number; while updates are
paused, they accumulate and are released once on resume. Each consumer
compares the report with its own requested endpoints (a commit never changes,
refs move HEAD and branches, files and the index move the working tree) and
recomputes only when affected, one automatic refresh at a time. Watching
excludes object databases, ignored directories and nested repositories; on
Linux, where watches are per directory, they are not watched at all, and past
16,384 directories, or without notifications, a fingerprint of HEAD, the
index, refs and the type, size and modification time of every tracked or
untracked, non-ignored file (listed by `ls-files`) is compared every 5 seconds
and whenever the main window regains focus. `git status` is never used, since
comparing a file whose timestamp changed runs the repository's clean filters.

Comparison windows compute their own comparisons through the same session (and
therefore the same snapshot and blob caches) without disturbing the main
generation. A window is Independent (its own A/B), Follow main (the main
window's requested A/B) or Frozen (the last displayed view, kept in memory
only and dropped when the window closes).

A window compares a file pair or a declaration (optionally one member).
Declarations are identified by their exact A and B identifiers and found
again in later generations by identity only. Their view (`app::symbol_diff`)
pairs the extracted spans as the symbol comparison does, widens each to whole
original lines, diffs each excerpt separately and lays them out with their
paths and original line numbers. The view retains its comparison generation so
each constituent file can also be shown in full, frozen windows included.

## Static analysis

Source files are parsed as data with grammars compiled into the application;
analysis never runs build scripts, macros, imports, package managers or
language servers. Parsing is bounded and cancellable, and a file with syntax
errors keeps every declaration outside the error regions (each one marked
`Partial` when it contains an error).

Extraction (`analysis::extract_file`) produces one `FileModel` per file:

- **Symbols**: types, modules, namespaces, functions, constants and variables,
  with members, the header as written, visibility in UML terms plus the
  modifier as written (`pub(crate)`, `private`, `#`, a Python underscore),
  modifiers, stereotypes, generic parameters, attributes or decorators,
  documentation and source spans.
- **Rust `impl` blocks** stay separate from their type until resolution can
  attach them; an impl whose type does not resolve is never given an owner.
- **Imports and exports** as written: Rust `use` trees, Python absolute and
  relative imports, ES modules, literal CommonJS `require` and `module.exports`.
- **References**: every name a declaration mentions (extension, implementation,
  field and signature types, bounds, construction, calls through a name or
  path, decorators), unresolved and with the exact evidence span.

Identifiers are deterministic: the escaped file path, the enclosing scopes, the
declaration kind and name, and an occurrence number for repeated declarations
(`cfg` variants, overloads, conditional definitions), so duplicates stay
distinct. Spans include attached documentation, attributes or decorators and
the original indentation; byte offsets are exact even with a BOM or CRLF.

Language limits are explicit: Rust macros are not expanded and `cfg` is not
evaluated; Python dynamic attributes, metaclass behavior and runtime imports
are not followed; JavaScript dynamic imports and prototype changes are not
followed; TypeScript structural compatibility never implies `implements`.

Resolution (`analysis::architecture::build`) turns the extracted files of one
snapshot, plus their manifests read as data (`Cargo.toml`, `package.json`,
`tsconfig.json`, `jsconfig.json`), into an `Architecture`: groups, declarations
with qualified names, external placeholders and relationships. Each language
builds its module structure the way its toolchain does for files that are
present:

- **Rust**: crates from manifests (library, binaries, tests, examples,
  benches, build scripts) and the module tree from `mod` declarations and
  `#[path]`; `crate`, `self`, `super`, `use` bindings, globs and re-exports;
  other workspace crates by their library names; the standard crates and the
  prelude. `impl` blocks attach to the type they resolve to.
- **Python**: dotted module names from regular packages (`__init__.py`
  chains), absolute and relative imports, star imports filtered by `__all__`,
  attribute paths through modules and nested classes, and the builtins.
- **JavaScript and TypeScript**: relative specifiers with extension and `index`
  probing and the `.js`-to-`.ts` mapping, `paths` and `baseUrl` with relative
  `extends`, workspace packages by name with `exports`, `imports` and entry
  fields (falling back from a missing build directory to `src`), named,
  default, namespace and star re-exports, CommonJS, namespaces, ambient
  `declare module` declarations and globals from declaration scripts.

A reference resolves from the scope where it is written; there is no lookup by
unqualified name across the snapshot. A name with candidates in different
modules is reported as ambiguous and draws no edge. Declared references that
cannot be resolved produce a diagnostic, but a name whose own import already
failed is reported once, at the import. Names outside the repository become
external placeholders identified by the path the source uses (`std::fmt`,
`requests.Session`, `react/createElement`), flagged when they belong to the
standard library or runtime.

References become UML relationships: extension is generalization,
implementation is realization, a field type is an association labeled with
the field name, and everything else (signatures, bounds, aliases, body uses,
constructions, calls, decorators, imports) is a dependency. Body uses,
constructions and calls are marked `Inferred`; the rest are `Declared`.
Identical edges are merged and keep every evidence span.

A snapshot is analyzed as a whole (`analysis::snapshot::AnalysisCache`): every
regular or executable file with a supported extension, plus manifests, in path
order. Symbolic links and submodules are never followed. Files over the
per-file limit (5 MiB), files whose content is unavailable, files that are not
UTF-8, files nested deeper than 1,024 syntax levels and paths that are not
UTF-8 are listed with an explicit status and diagnostic instead of being
dropped. Extraction runs on min(cores - 1, 4) worker threads with a 64 MiB
stack, which the nesting limit keeps out of reach; a file whose extraction
fails yields an unavailable model rather than failing the analysis.

Two in-memory caches, both bounded and least-recently-used, make repeated
analysis cheap. Extracted models are keyed by content identity, path and
grammar and are reused by unchanged files in any snapshot; resolution always
runs again, because a change in one file can change what names mean in
another. Whole analyses are keyed by a digest of every input (paths, content
identities, limits and the analyzer version), so an unchanged snapshot costs a
lookup, and concurrent requests for the same inputs share one computation.
A cancelled analysis caches nothing.

Extracted models can also persist between sessions (`analysis::disk_cache`,
on by default, 512 MiB). Each model is one JSON file in the application data
folder (`cache/models`, readable only by the current user where permissions
exist), named by a SHA-256 digest of the application and analyzer versions,
content identity, path and grammar. Every entry starts with a header line
that repeats its key and holds a SHA-256 digest of the model's JSON, and both
are checked on read: a damaged, foreign or outdated entry is deleted and
treated as a miss. Only declarations, names and spans are stored, never source text,
diffs, resolved analyses or frozen views. Memory misses are looked up in one
batch before extraction, and new models are written atomically on a blocking
thread after it, so the disk never delays an analysis. When the cache passes
its limit, the least recently used entries (by modification time, touched on
read) are removed down to 90%. Disabling the cache stops reads and writes;
clearing it deletes the folder and leaves analyses in memory untouched.

## Symbol comparison

`comparison::architecture` pairs the declarations of two analyses one-to-one,
in a fixed order, so the same inputs always give the same result:

1. **Identity**: the same identifier (file, enclosing scopes, kind, name,
   occurrence). Occurrence numbers are positional, so repeated declarations
   (overloads) keep their identifier only when their signature is unchanged.
2. **Relocation**: identifiers translated through renamed files (from the
   file comparison) and through already-paired enclosing declarations.
3. **Qualified name**, unique on both sides (with the signature first, for
   overloads), then **name** under the same paired owner, then name unique in
   the whole snapshot.
4. **Fingerprint**: the declaration's tokens without comments or whitespace,
   with its own name normalized, unique on both sides and at least 20
   meaningful tokens long.
5. **Similarity**: `2 * LCS / (len a + len b)` over those tokens, at least 0.85,
   between mutual best candidates that lead the runner-up by 0.10 and share an
   identifier that is not a keyword. Candidates are local (same or renamed
   file, same directory, same owner), at most 64 per declaration and at most
   2,000 tokens long, and the whole stage has a work budget.

Name, fingerprint and similarity matches are labelled as inferred. Whatever
remains is added or deleted, unless the counterpart file could not be fully
analyzed (or the manifest is incomplete), in which case it is unknown.

A paired declaration is flagged as renamed (its own name changed) and moved
(its file or owning module changed). It is modified when its source differs
by more than its own and its owners' renames, or structurally when only its
members or incident relationships changed; otherwise it is relocated if
renamed or moved, and unchanged if not. Members pair by identifier, then by a
unique kind, name and signature, then by a unique kind and name; overloads
(repeated names) pair only by an unchanged signature. Declarations inside a
declaration matched by structure are matched again through it. Line counts
come from the same line diff as files and include rename-only lines.

Only the bytes of changed files are loaded (within a 256 MiB budget); a
declaration in a file with identical content at the same offsets needs none. Modules and namespaces change through their rows (free
functions and values directly inside them) and their relationships, so a
change is counted once, in the declaration that holds it. Relationships
compare by kind, paired endpoints and label; evidence positions never make an
edge change. A missing budget or byte marks the result as limited, and the
affected values are unknown, never zero.

`comparison::diagram` turns the two analyses and their comparison into the
combined diagram the interface draws: one node per paired declaration with
B's definition and A's former name, qualified name and path; A-only
declarations, members, relationships and groups with A's definitions,
marked deleted; group summaries that count each node once and add line
changes only for top-level declarations and module rows, so nested source
is not counted twice. The base and target perspectives show only A's or
only B's definitions under the same node, edge and group identifiers, so a
pin or a position survives switching views. A comparison generation
analyzes and compares once, and builds each perspective once, on first
request (`get_architecture`), on blocking threads; progress goes to
the requesting window as `architecture-progress` events, and superseding
the generation cancels the work without caching anything. Documentation
and relationship evidence stay out of the payload, and past 200,000 member
rows the rows of unchanged declarations are left out (and marked so).

## Frontend (`src`)

| Folder | Contents |
|---|---|
| `app` | Main-window shell, the Zustand store that sequences requests, themes. |
| `features` | Architecture diagram, history panel and graph, changed files, diff view, details panel, repository screens. |
| `compare` | The comparison-window UI. |
| `services` | Typed wrappers around IPC commands and backend events. |
| `i18n` | All user-visible strings (US English) in one typed resource, whose sentences take keys and numbers rather than other translated words, and every number and date format (`i18n/format`, one locale; Git times in the commit's own timezone). A test keeps locale formatting and literal labels, tooltips and placeholders out of the components. |
| `styles` | Design tokens and application styles. |
| `types/generated` | TypeScript types generated from Rust with `ts-rs` (`npm run bindings`); never edit by hand. |

The Architecture view (`features/architecture`) is a pipeline of pure
steps: `model.ts` turns the backend diagram, the view, filters and collapsed
groups into the drawable graph (module rows, aggregates of collapsed groups,
merged aggregated relationships, external placeholders); `measure.ts` sizes
boxes from their text, drawn in the bundled IBM Plex Sans and Mono fonts
(`public/fonts`), which are loaded before the first layout so that every
platform measures the same widths; `layout.ts` lays the graph out with ELK (layered,
orthogonal routing, fixed seed, sorted input) in a module worker, where a
newer request stops the running one, and validates the geometry (placement,
overlaps, containment, edge endpoints). The result is drawn as SVG by
`DiagramLayers.tsx`, which delegates interaction through `data-target`
attributes; `viewport.ts` holds the pan, zoom, fit and culling math, and
`interaction.ts` the hover highlight and tooltips, and `search.ts` the
global search (exact names first, then prefixes, qualified and former
names, members, paths, kinds and states, in a stable order). Choosing a
result changes only the filters that hid it, and says so. Layout runs only when the
drawn graph changes: hover and pin never trigger it, and zoom only when it
crosses into or out of the overview (`semantic.ts`: below 0.4× the first
level of groups that splits the model is drawn as aggregates; the element
at the center of the view is kept in place across the change). Expanding
groups or showing more never exceeds the visible budget silently: further
groups collapse, deepest first, and a notice says how many.
`neighborhood.ts` limits the drawn graph to a declaration's dependencies
(by direction and depth, over the relationships the view shows), and
`heat.ts` computes the heat map over the drawn boxes; neither lays out
anything that the filters and groups would not. `outline.ts` and
`OutlineView.tsx` present the same view as an accessible tree of groups,
declarations and members, windowed, sharing the pin with the diagram. The canvas
exposes the validation result as `data-layout` (`pending`, `ok`, `invalid`,
`error` or `empty`).

Manual arrangement (`arrange.ts`) is a pure step after ELK: each saved
position is relative to the group frame the component is drawn in, clamped
to the frame's content area, and moved to the nearest free place if it
would overlap a sibling. A component past the frame's right or bottom edge
grows the frame by inserting space level by level up to the diagram, so
siblings beyond that edge move as rigid blocks; relationships whose routes
no longer end on their boxes or stay orthogonal are routed again. The
result is validated like an automatic layout, and an invalid result falls
back to the automatic one. `arrangementStore.ts` loads and saves the
positions (one save at a time, coalescing bursts); the view's move mode
moves boxes by dragging (ordinary drags still pan) or with the arrow keys.

The Content Security Policy allows only bundled scripts and styles and IPC
connections. The UI renders source text as text, never as HTML.

## Diagram export

The interface draws an export as one self-contained SVG; `export` treats it
as untrusted, because its text comes from analyzed repositories. The check
(`export::svg`) parses it without a document type, and accepts only drawing
elements (groups, shapes, paths, text, markers, patterns, clip paths) with
presentation attributes, `xml:space`, and `url(#id)` references to elements
that exist in the same document. Scripts, styles, links, images, foreign
content, event attributes and namespaced attributes make it fail; nothing is
removed silently. The check also bounds the size (64 MiB, 400,000 elements,
one million pixels a side) and collects the characters drawn and the
smallest font size.

Before anything renders, the plan computes the PNG pixel size at the chosen
scale (at most 16,384 pixels a side and 64 million in all, in checked
integer arithmetic) and the PDF pages (`export::pages`): fitted to one page
of A4 or Letter with 10 mm margins (never enlarged past natural size, with a
warning when the smallest text falls below 6 pt), or tiled at natural size
(96 pixels per inch) with 5 mm overlaps, the orientation with fewer pages
when automatic, and at most 200 pages. An export over a limit is refused
with the alternatives, never cut short.

Rendering parses the SVG with usvg using the bundled IBM Plex fonts only;
the system's fonts are loaded (once) only when the diagram has characters
those lack, and characters no font has are counted in the plan. Image
references resolve to nothing. PNG comes from resvg, with transparency kept
where the drawing has no background. PDF comes from svg2pdf as one form
object with embedded font subsets, placed on each page with a clip; tiled
pages carry their number, row, column and neighbors in the bottom margin
(standard Helvetica, ASCII text) and marks where the shared strip begins.
If a character has no font, the PDF falls back to text as outlines and the
result says so; nothing is rasterized.

The interface (`features/export`) draws the export from a snapshot of the
diagram taken when the dialog opens: the current layout with the user's
arrangement, the part in view, or the complete architecture (both versions,
every group expanded, filters ignored), which is laid out in a separate
layout worker (`LayoutRunner`) so the diagram on screen is never interrupted,
and only up to 3,000 boxes. The drawing uses presentation attributes only,
in colors copied from the chosen theme's tokens, with the bundled fonts; a
header names the scope and any filters and repeats warnings about incomplete
results, and the legend lists only the states and relationships drawn. The
repository name, revisions and date are added only when the user asks.
Changes are planned and previewed (a PNG at most 1,600 pixels a side) after
a short pause, and each answer is kept with the drawing and options it
describes, so an outdated plan never enables the Export button.

Saving (`app::export`) checks and plans first, then asks for the
destination with the native save dialog from Rust (which asks before
replacing a file), adds the format's extension when it is missing (and
refuses if that names an existing file the dialog never asked about),
refuses folders inside the open repository's Git directories, renders on a
blocking thread with progress events and cancellation between pages, and
writes through a temporary file renamed over the destination, so an
existing file is either replaced whole or left as it was. Closing the
dialog or cancelling writes nothing.

## Diagnostic report

The report (`app::diagnostics`) is built only from typed facts: the
application, system and Git versions, which optional Git features are
available, setting values that are choices or numbers (never paths or editor
arguments), whether a repository is open and its object format, the live-update
state, counts of windows, worktrees and saved tokens by storage and status, the
disk cache size, and recent failures as a command name and an error code. No
message text, path, URL, reference, commit, person or source text can reach
it, so redaction does not depend on recognizing secrets in free text. The
interface remembers its last 20 failed IPC commands by name and code only
(cancelled and superseded requests are expected and skipped) and passes them
in; command names that are not plain identifiers are replaced. The report is
shown in full in Privacy & security, copied only when the user asks, and never
sent: the dialog still tells the user to read it before sharing.

## Tests

- `cargo test` (in `src-tauri`) runs unit tests and integration tests against
  real temporary Git repositories with isolated Git configuration.
- Analysis golden tests render each fixture in `src-tauri/fixtures/analysis`
  and compare it with its `.golden` file: single files for extraction, and
  each directory under `projects` as one snapshot for resolution
  (`projects/<name>.architecture.golden`). To accept an intended change, run
  `MYOSTRATA_UPDATE_GOLDENS=1 cargo test analysis::golden` and review the diff
  of the golden files before committing.
- Matching golden tests compare the `base` and `target` projects of each
  fixture in `src-tauri/fixtures/comparison` (with the file renames listed
  in its `renames.txt`) and check every pairing, its strategy, flags, line
  counts, members, relationships and totals against
  `<name>.comparison.golden`. One fixture per language covers comment-only
  edits, renames matched by fingerprint and by similarity, a rename too
  small to match, moves between files, renamed files, added and removed
  relationships, and a parse error. Update them with
  `MYOSTRATA_UPDATE_GOLDENS=1 cargo test comparison::golden`, the same way.
- `npm test` runs frontend unit tests with Vitest and Testing Library.
- `npm run check` runs typecheck, lint and frontend tests.
