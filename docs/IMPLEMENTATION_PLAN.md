# Implementation plan

This plan tracks how Myostrata reaches its first complete stable release (`1.0.0`).
Each phase is delivered as vertical slices that keep `main` compiling and tested.
Phases never reduce the release scope; the release gates live in
[ACCEPTANCE_CHECKLIST.md](ACCEPTANCE_CHECKLIST.md).

Status legend: `todo`, `in progress`, `done` (implemented and verified by tests or
recorded manual evidence), `blocked` (with the reason).

## Phase 1 — Foundation

| Item | Status | Notes |
|---|---|---|
| Repository files: license, notice, contribution, security, code of conduct, changelog | done | Apache-2.0 official text |
| Tauri 2 + React + strict TypeScript + Vite skeleton | done | one bundle; the window label selects the main or comparison UI |
| Typed IPC with generated TypeScript bindings and contract test | done | `ts-rs`; CI fails when the generated bindings drift |
| Stable error payloads (code, message, retryable, details) | done | |
| Versioned settings with atomic writes and corruption recovery | done | corrupt files are kept as `settings.corrupt-<ms>.json` |
| Git executable detection, version and capability probes | done | minimum Git 2.45 |
| CI: format, lint, test, typecheck, build | done | `.github/workflows/ci.yml`: Linux, Windows and macOS; actions pinned by commit |
| Version consistency check script | done | `scripts/check-version.mjs` (also checks a release tag and changelog section) |

## Phase 2 — Git exploration (read-only)

| Item | Status | Notes |
|---|---|---|
| Sanitized Git command runner (no shell, allowlisted environment, bounded output, cancellation) | done | |
| Repository open: subdirectory, linked worktree, bare rejection, ownership respected | done | |
| Ref listing (branches, remote-tracking, tags peeled to commits, HEAD state) | done | |
| Commit DAG: topological order, stable lanes across pages, merge rings | done | windowed rendering; 100k-commit benchmark pending |
| Endpoint model and A/B selection state machine | done | |
| Immutable snapshots: commit tree, staging area, working tree, empty tree | done | |
| Changed files view and basic text diff | done | rename detection by identical and similar content |
| Commit change counts, hover highlight and commit details | done | first parent (root: empty tree; shallow edge: unknown), computed on hover or focus, two at a time, kept per commit; the diagram highlight never replaces a pin or focus |
| Read-only invariant tests with canary hooks/filters/fsmonitor | done | includes a positive control with plain Git |

## Phase 3 — Static analysis

| Item | Status | Notes |
|---|---|---|
| Unified model (symbols, members, relationships, groups, spans) | done | per-file models with deterministic IDs; per-snapshot architecture with crate, package, directory and module groups, qualified names, attached impl blocks, externals, and relationships with provenance and evidence |
| Rust, Python, JavaScript, TypeScript extractors (Tree-sitter) | done | declarations, members, docs, attributes and decorators, visibility as written, imports and exports, references with evidence; partial results around syntax errors |
| Per-snapshot symbol tables and relationship resolution | done | scope-aware resolvers for Rust, Python and JavaScript/TypeScript with manifests read as data; whole-snapshot analysis on bounded workers with limits, cancellation, progress and in-flight de-duplication |
| File pairing and rename detection | done | the file comparison's pairs (same path, identical content, similar content) relocate the declarations of renamed files |
| Symbol matching (exact, semantic, structural fingerprint) | done | identity, relocation, qualified name (signature first for overloads), name, exact fingerprint, bounded local token similarity; one-to-one and deterministic |
| Status, edge comparison and counts | done | symbol, member, relationship and external statuses with renamed, moved, structural, relocated and unknown states, line counts, totals and group summaries without double counting; the combined diagram is computed once per generation and served over IPC with progress events |
| Golden language fixtures | done | extraction goldens for each language, a multi-file resolution project per language, and a matching golden per language (`fixtures/comparison`: comment-only edits, renames by fingerprint and similarity, moves, renamed files, relationship changes, parse errors) |

## Phase 4 — Interactive UML

| Item | Status | Notes |
|---|---|---|
| Combined/base/target/changed views and filters | done | views; language, status, relationship-kind, external, group (subtree) and path (case-insensitive, A or B path) filters; counts show what is hidden; revealing a result or following a link clears only the filters that hide it, and says so |
| ELK layout in a worker, layout validation | done | worker, superseding, validation exposed as `data-layout`; manual arrangement as preferred positions per repository: move mode (drag or arrow keys), `Arrange automatically`, undoable `Reset layout`, conflicts explained with a reset; randomized validity tests |
| Hover, pin, details panel, search, group navigation | done | hover highlight, tooltips, pin, details with related-symbol links, search (Ctrl+K) with filter changes reported, Go to group; right-click, Shift+Enter, the context-menu key and `Compare code` open symbol and member comparisons (also from the outline); externals explain that they have no source |
| Semantic zoom, group collapse, visible-node budget | done | overview below 0.4×, member rows from 0.85×, both with hysteresis; level lock; collapse/expand; budget enforced by collapsing with a notice; offscreen culling; budget set in Settings → Performance (1,000 by default, kept within 200–5,000) |
| Dependency neighborhood focus | done | both, incoming or outgoing; depth 1, 2 or all; breadth-first with a visited set over the view's shown relationships; large neighborhoods aggregate by the budget |
| Heat map and legends | done | changed lines, members or relations; remembered in settings; linear tint with theme floors; legend with range and scope |
| Themes, accessibility, keyboard support | in progress | outline tree alternative (WAI-ARIA tree, windowed) synchronized with the pin; Reduce dimming setting; diagram keys F, +, −, arrows, Enter/Space, Shift+Enter, Escape; named boxes and controls; manual contrast and screen-reader checks pending |

## Phase 5 — Native comparison windows

| Item | Status | Notes |
|---|---|---|
| Multiple nonmodal windows bound to backend sessions | done | file, symbol and member subjects; each later generation finds its subject by exact identifiers only |
| Symbol, member and file diffs with aligned rows | done | exact extracted spans widened to whole original lines, paired like the comparison pairs them, diffed per excerpt with original line numbers, labeled file boundaries and ellipses; full-file view of each constituent file from the displayed generation; absent and unknown sides distinguished |
| Hunk navigation, Left/Split/Right, wrapping, copy fidelity | in progress | offline highlighting and block virtualization done; manual window checks pending |
| Independent, follow and frozen modes with frame highlight | in progress | independent windows update themselves on changes to their endpoints, follow windows with the main window, frozen windows never; manual window checks pending |

## Phase 6 — Live updates

| Item | Status | Notes |
|---|---|---|
| Filesystem and Git metadata watching with reconciliation | in progress | `notify` watcher (per-directory on Linux, skipping `.git`, ignored directories and nested repositories), 250 ms debounce with 2 s cap, change classification (working tree, index, refs, rules), ignore check per burst, fingerprint fallback every 5 s and on window focus, end-to-end watcher test; manual LIVE-01 run pending |
| Generations, cancellation, stale-result rejection | done | main and comparison windows; automatic refreshes run one at a time and then once more, so bursts of changes cannot starve analysis |
| Shared caches with budgets and eviction | done | blob, commit-snapshot, extracted-model and snapshot-analysis caches in memory; disk cache of extracted models (512 MiB default, versioned, verified on read, atomic writes, least-recently-used eviction, private folder); Settings → Performance turns it on or off, sets its size, shows what it holds, where and how much, clears it, and lists the fixed file and memory limits |
| Pause/resume semantics across windows | in progress | global pause in the backend (initial state from the Automatic updates setting); changes held while paused and released once on resume; `Updates paused · changes pending` in the main status bar and comparison windows; explicit refresh and A/B changes still work; a pin that disappears is cleared with a notice; manual LIVE-03 run pending |

## Phase 7 — Authentication and Git actions

| Item | Status | Notes |
|---|---|---|
| Credential helper and browser sign-in integration | in progress | Settings → Accounts reads the user's Git setup on demand (never at startup): the credential helpers Git asks for GitHub.com from the user's and system configuration, Git Credential Manager's version, whether its help lists `github login --browser`, whether Git uses it, and its accounts (`github list`); browser sign-in runs `git credential-manager github login --browser` from a folder where no repository can be found, cancellable, with sign-in again (`--username --force`) and a separately confirmed sign-out from GCM; GitHub CLI is recognized when it is the configured helper; setup instructions when neither is available; manual check with a real account pending |
| Fine-grained PAT stored in OS secure storage | in progress | tokens for a host or one repository, kept in Windows Credential Manager, the macOS Keychain or the Secret Service (`keyring`), or for the session only (offered when secure storage is missing or fails, never in a file); `accounts.json` holds only the scope, user name and last outcome; during a fetch whose HTTPS URL a token covers, Git gets the app's own executable as its only credential helper, which asks the running app over a private named pipe or Unix socket with a one-time key; the app answers only HTTPS requests for the saved host and repository, a few times, and records Git's accept or reject; masked input cleared after saving; manual check with a real token pending |
| Manual fetch with validated remotes | in progress | toolbar Fetch with a remote picker that shows each URL (after rewrites) and transport and explains refused remotes; HTTPS, SSH and absolute local paths only; refused: unencrypted protocols, remote helpers, passwords in URLs, relative paths, repository URL rewrites, `vcs`/`uploadpack`, repository proxies, CA, client certificates, cookie files and DNS overrides, and refspecs outside `refs/remotes/<name>/` (non-forced tags allowed); credential helpers and the SSH command come from the user's and system configuration only; TLS verification forced; no prune, submodules, maintenance, commit graph or bundle URIs; cancellable, serialized with other actions; results list each ref update and refresh the history; manual check against a real remote pending |
| Safe branch switching | in progress | explicit action on local branch rows with a confirmation showing current and destination; checks (branch validity, other worktrees, operations in progress, conflicts, staged, unstaged and untracked files, skip-worktree and assume-unchanged entries, sparse checkout, submodule changes, ignored files in the way, case collisions, content filters) run again just before `git switch --no-guess --no-recurse-submodules --no-overwrite-ignore`; actions are serialized; a blocked switch offers a temporary worktree of the destination; manual check pending |
| Managed temporary worktrees and recovery | done | "Open in temporary worktree" on commits, branches and tags, explained before the first use; detached `git worktree add` under `<data>/worktrees/<random id>/` or a folder chosen in Settings with hooks and content filters disabled, after checks for the commit, filters (refused when a configured filter applies; unconfigured ones are reported), free space and the folder's location; manifest written before creation; clean worktrees of the same commit reused; manager to show, copy and remove; removal and exit cleanup only after verifying registration, detached HEAD at the original commit with one reflog entry, no operation, flagged entry, staged, modified, untracked or ignored file or submodule content, then `git worktree remove` without force; leftovers reconciled after a restart; quitting ends the work first and lists the worktrees of the session that were kept, with their paths and how to remove them |
| External editor integration | done | Edit A / Edit B in the main window's diff, comparison windows and a symbol window's full-file view, opening at the selected change; working-tree files only while they match what is shown (a live view may then open the current file, a frozen one offers a copy), staged content copied instead, commit files from a verified temporary worktree after confirmation; links and submodules never opened; the system's text editor or a program chosen by full path in Settings → Code comparison, with `{file}`/`{line}` arguments, started without a shell; manual check with real editors pending |

## Phase 8 — Export and polish

| Item | Status | Notes |
|---|---|---|
| Settings dialog | done | sections Appearance (theme, size, frozen-frame highlight, panel reset), Git (automatic updates; fetching stays manual), Accounts, Architecture (placeholders, dimming, heat map, layout reset), Code comparison (default layout, wrapping, code font size, editor), Worktrees (folder, which can be chosen, count, kept worktrees and disk usage, retention, manager), Performance and Privacy & security (local-only statement, settings file, clearing recent repositories); About (see below), Privacy & security also states the permission model (nothing trusted permanently, repository-named programs never run, tokens scoped and removable in Accounts), turns the optional update check on or off and previews the diagnostic report |
| SVG, PNG, PDF export with preview and limits | done | current, visible-area and complete-architecture scopes drawn as a static SVG in theme colors with scope lines, warnings, legend and optional metadata; SVG allowlist check, size and page plan with limits, preview, PNG (resvg) and vector PDF (svg2pdf) with bundled fonts, fitted or tiled pages with continuation notes, native save dialog, atomic write, progress and cancel |
| Localization resource for all UI strings | done | every label, tooltip, placeholder, accessible name and message in `src/i18n/en-US.ts`; whole sentences that take keys and numbers, never other translated words; numbers and dates formatted in one locale through `src/i18n/format.ts`, Git times shown in the commit's recorded timezone; `format.test.ts` fails on locale formatting or literal labels in components; backend messages see the decision below |
| Diagnostics report with redaction | done | built only from typed facts (versions, platform, Git features, setting choices, counts, error codes); previewed in full in Privacy & security, copied on request, never sent; Open GitHub Issues opens the official page |
| Icon and branding assets | done | vector master `assets/brand/myostrata.svg`, PNG renders and the Tauri icon set (ICO, ICNS, PNG) |
| Optional update checks and About/Sponsor links | done | Settings → About shows the name, version, maintainer and license, opens the license, notice and third-party notices bundled in the application, and opens the repository, issues and releases pages (fixed addresses, system browser); Check for updates asks GitHub for the official repository's release tags with `git ls-remote` (HTTPS, verified TLS, no credential helpers) only on request, or at startup when Settings → Privacy & security allows it (off by default); no Sponsor link while the maintainer's Sponsors profile is inactive; `THIRD_PARTY_NOTICES.md` is generated by `npm run notices` and checked in CI |

## Phase 9 — Hardening and release

| Item | Status | Notes |
|---|---|---|
| Acceptance checklist complete with evidence | in progress | every row in [ACCEPTANCE_CHECKLIST.md](ACCEPTANCE_CHECKLIST.md) has evidence; rows that need the installed application on each platform wait for manual checks, and REL-02 waits for an updater signing key |
| Performance benchmarks recorded | in progress | see [PERFORMANCE.md](PERFORMANCE.md): reproducible backend (`npm run bench`) and layout (`npm run bench:layout`) benchmarks on generated fixtures, Windows results recorded; shared comparisons and a model-order limit came from them; input latency, frame timings and macOS and Linux runs pending |
| Platform builds, installers, install documentation | in progress | `.github/workflows/release.yml` builds NSIS and MSI, Apple Silicon and Intel DMGs, AppImage and DEB, with optional signing secrets; a version tag creates a draft release with checksums and changelog notes; [INSTALL.md](INSTALL.md); installing on each platform pending |
| Security review | in progress | see [SECURITY_REVIEW.md](SECURITY_REVIEW.md): boundaries reviewed against the security model; borrowed object stores are now validated, credentials in remote addresses refused and hidden, and every command's window check tested; JavaScript and Rust dependencies audited (0 vulnerabilities; Rust audited in CI on every push); unmaintained upstream crates recorded |

## Engineering decisions

Decisions that deviate from, or refine, the product defaults are recorded here with
their reason.

| Date | Decision | Reason |
|---|---|---|
| 2026-12-08 | Git commands are run with repository discovery (`-C <worktree root>`) rather than an explicit `--git-dir` | Explicit Git directories bypass Git's `safe.directory` ownership check, which must stay in force |
| 2026-12-08 | IPC types are generated from Rust with `ts-rs` and checked in; a test fails if they drift | Avoid duplicating DTOs by hand in TypeScript |
| 2026-12-08 | Text diffs compare exact bytes; with `core.autocrlf` a `HEAD → Working tree` diff can show line-ending-only changes, labelled as such | The specification forbids silent newline normalization; Git's conversion is not applied implicitly |
| 2026-12-08 | A frozen comparison window keeps the rendered diff (text and labels) in memory rather than a reference to live snapshots | The frozen view must stay byte-identical even if caches are evicted or files change |
| 2026-12-08 | Comparison windows track a file subject by exact path identity (same pair, then same side, then other side) | Paths are unique per side, so the match is never ambiguous |
| 2026-12-08 | Symbol windows track their subject by exact identifiers (same pair, then B's, then A's, then either on the other side), and members by identifier paired as the comparison pairs them | Identifiers are unique per side; a name match could silently substitute a different declaration |
| 2026-12-08 | Symbol excerpts show the whole original lines around each span, each excerpt diffed on its own and labeled with its path and line range | Partial first lines would lose indentation, and diffing joined excerpts would present separate blocks as contiguous source |
| 2026-12-08 | The path filter is a case-insensitive substring of a declaration's B or A path, applied on Enter | Covers prefixes and file names without a glob syntax, finds moved files by their old location, and avoids a re-layout per keystroke |
| 2026-12-08 | A symbol view keeps its comparison generation (immutable snapshots) so `Full file` works in frozen windows too | Content is captured or addressed by object ID, so the retained generation shows exactly what was frozen |
| 2026-12-08 | Files nested deeper than 1,024 syntax levels are not analyzed, and extraction runs on threads with a 64 MiB stack | Extraction walks declarations recursively; the bound makes stack use independent of untrusted input |
| 2026-12-08 | Extracted models are cached by content, path and grammar rather than content alone | Identifiers embed the path; a renamed file is parsed again, which is rare and always correct |
| 2026-12-08 | Modules and namespaces change through their rows (free functions and values) and relationships, not through every byte they enclose | Nested declarations are components of their own; comparing the enclosing text would mark every module touched by any change and count lines twice |
| 2026-12-08 | The diagram payload carries no documentation or relationship evidence, and leaves out the member rows of unchanged declarations past 200,000 rows | Bounds IPC size by the model rather than the source; details are read per declaration on demand |
| 2026-12-08 | Similarity scores are computed down to 0.75 although matches need 0.85 | A candidate just below the threshold is still a runner-up; ignoring it would accept matches that are not clearly better |
| 2026-12-08 | Zooming out keeps box sizes and shows member rows as placeholders instead of re-laying out | Layout runs only when the drawn graph changes, never for zoom, hover or pin; positions stay stable while zooming |
| 2026-12-08 | Collapsed groups expand on click; a pinned declaration's links reveal it by expanding its groups | No collapsed group is a dead end, and following a relationship never lands on a hidden box |
| 2026-12-08 | Switching detail levels keeps the element under the view's center in place, and clicking an overview aggregate zooms in on it | Each level has its own layout; anchoring by identity avoids losing the user's place, and zooming in is how the overview opens |
| 2026-12-08 | The budget collapses the deepest open groups first, largest first, and never the groups being expanded or holding the pinned declaration | Keeps the higher-level structure visible, honors the user's explicit expansion, and never drops nodes; the diagram may exceed the budget rather than hide what was asked for |
| 2026-12-08 | Manual positions are applied after ELK as a geometric step, relative to the component's group frame | ELK's interactive and model-order options are ignored or rejected with hierarchical layout, which the compound diagram needs; a post-layout step keeps the automatic layout deterministic and treats positions as preferences |
| 2026-12-08 | A component placed past its frame grows the frame by inserting space level by level, moving siblings beyond that edge as rigid blocks | Keeps every box, frame and containment valid without a second layout run, and moves nothing that is not in the way |
| 2026-12-08 | Positions are stored per repository (Git common directory) in the application data folder and saved as the arrangement resolved them | Worktrees of one repository share identities; never writing inside the project; saving the resolved place avoids reporting the user's own drop as a conflict |
| 2026-12-08 | Live updates report kinds of change (working tree, index, refs, rules, lost events), and consumers decide what to recompute from their endpoints | A commit never changes, HEAD and branches only move with refs, and the working tree only with files or the index, so unaffected views are never recomputed |
| 2026-12-08 | On Linux the watcher adds one watch per directory, skipping `.git`, ignored directories and nested repositories, and falls back to checks past 16,384 directories | inotify recursive watches would cover object databases, dependencies and build output and exhaust the watch limit; other platforms watch the tree with one subscription and filter |
| 2026-12-08 | Automatic refreshes never interrupt each other: one runs, and changes meanwhile cause exactly one more | Superseding on every event would starve analysis while an editor saves repeatedly; explicit refreshes still supersede |
| 2026-12-08 | Live-update checks compare file metadata from `ls-files` and never run `git status` | Status runs the repository's clean filters to compare a file whose timestamp changed, which passive reading must never do |
| 2026-12-08 | Fetch trusts only the system and global configuration for programs, proxies and certificate authorities, and refuses a remote rather than silently dropping a repository setting that changes where data goes | A cloned repository's configuration is untrusted; quietly ignoring a proxy or URL rewrite could send the fetch somewhere the user did not see |
| 2026-12-08 | Fetch never prunes, even when configured to | Deleting remote-tracking refs is not needed to compare and would remove points the user may have selected |
| 2026-12-09 | A saved token reaches Git through the Myostrata executable acting as Git's credential helper, which asks the running app over a private channel, rather than through askpass, environment variables or files | Git's helper protocol says which protocol, host and path are being asked for, so the app can refuse redirects and other repositories; the secret never leaves memory except on that channel |
| 2026-12-09 | When a saved token covers a remote, it is the only credential helper for that fetch | Git offers working credentials to every helper to store; another helper (possibly a plaintext one) must not keep a token the user saved in Myostrata |
| 2026-12-09 | Saved tokens are shown as `Not verified` and no account API is called | Verifying the account would need an extra network request with the token; whether the remote accepted it is recorded from Git's own result |
| 2026-12-09 | Git Credential Manager is run through `git credential-manager` from the app's empty folder with discovery stopped there | Git finds GCM the way it does for fetch, and no repository's configuration or aliases can apply |
| 2026-12-08 | Actions never run content filters: checks and the switch itself pass command-local overrides that empty every configured filter driver, and a switch that would write a file using a configured driver is refused | Filters are programs named by repository configuration; emptying them makes a filtered file count as changed (refusing the switch) rather than run anything, and refusing avoids writing unconverted, misleading files |
| 2026-12-08 | Any untracked, non-ignored file blocks a switch, even one the destination leaves alone | The specification asks for a verified clean state; Git only protects untracked files it would overwrite |
| 2026-12-08 | Paths are compared without letter case on Windows and macOS whatever `core.ignoreCase` says | Their default file systems ignore case; a wrong setting must not let a switch overwrite a file |
| 2026-12-08 | A switch is never cancelled once Git starts, and has a one-hour limit | Stopping a checkout halfway would leave files of both branches |
| 2026-12-08 | Temporary worktrees live in `<data>/worktrees/<random id>/<repository name>` and are recorded in a manifest there before Git creates them | A durable, user-owned folder outside every repository and the OS temp folder; a fresh random parent per worktree makes ownership checkable and keeps editor folder names meaningful |
| 2026-12-08 | A worktree is removed only when nothing untracked exists in it, ignored files included, and its HEAD reflog has only the creation entry | `git worktree remove` deletes ignored files without force, and a HEAD that moved and came back may hold commits only the reflog remembers |
| 2026-12-08 | Unchanged worktrees are removed when the application exits (after the session's work is cancelled and any action finishes), not when windows close or the repository changes | The specification keeps them for the whole session; exit is the one point where nothing can still use them through Myostrata |
| 2026-12-08 | Revealing a worktree uses `tauri-plugin-opener`'s Rust function on a path checked against the manifest; the plugin is not registered and no window gets its permissions | Platform file-manager integration without exposing a generic open or reveal capability to web content |
| 2026-12-08 | The disk cache keeps only extracted file models, one JSON file per content identity, path and grammar, never source text, diffs, resolved analyses or frozen views | Extraction is the expensive, repository-independent step; resolution is cheap and depends on the whole snapshot; plain data needs no executable deserialization and is easy to verify |
| 2026-12-08 | Disk entries are named by a digest of the application and analyzer versions and their key, and every entry repeats its key and a digest of the model, both checked on read | An upgrade or a damaged, foreign or colliding file becomes a miss and is deleted, never a wrong model |
| 2026-12-08 | Disk cache eviction uses file modification times, touched on read, and runs at session open, on settings changes and after each sixteenth of the limit is written | Last use without an index file that could itself be damaged; writes stay off the analysis path |
| 2026-12-09 | The system editor is Notepad on Windows, `open -t` on macOS and the default application for `text/plain` elsewhere; never the opened file's own association | A file's association may be an interpreter (Windows Script Host for `.js`, the Python launcher for `.py`), which would run the code instead of showing it |
| 2026-12-09 | A chosen editor is a program given by its full path, outside the repository, its Git folders and the worktrees folder, and on Windows an `.exe` or `.com` file | A relative name is resolved through folders the user does not see; a batch file runs through `cmd.exe`, which parses its arguments again |
| 2026-12-09 | A commit's file opens from a managed worktree verified unchanged by Git, without comparing its bytes to the blob | Line-ending conversion legitimately changes checked-out bytes; Git's own status check already accounts for it |
| 2026-12-09 | The credential helper passes nothing on unless the app's answer arrived whole | A channel that closes early, for example as a fetch ends, must leave Git without a credential, never with part of one |
| 2026-12-09 | Split view has no synchronized-scrolling setting | Both sides are drawn in shared rows, so they always scroll together; a setting could only make them drift apart |
| 2026-12-09 | No Sponsor link or `FUNDING.yml` yet | The specification links Sponsors only once the maintainer's GitHub Sponsors profile is active; on 2026-12-09 it was not |
| 2026-12-09 | Update checks read the official repository's release tags with `git ls-remote` instead of an HTTP client | Git is already required and hardened here; no new network library or API token, and only tag names are exchanged |
| 2026-12-09 | License, notice and third-party texts are compiled into the application | They stay available offline and cannot drift from the build; the Markdown file in the repository is the same text |
| 2026-12-09 | The diagram is drawn in bundled IBM Plex Sans and Mono (OFL-1.1), not system fonts | Box sizes come from measured text; the same fonts on every platform and in the PNG and PDF renderer make exports match the screen and layouts identical across systems |
| 2026-12-09 | PNG and PDF are rendered in Rust with resvg 0.45 and svg2pdf 0.13, which share one usvg | Maintained local converters from one family: the same parsed tree and fonts give both formats, and PDF stays vector with embedded font subsets |
| 2026-12-09 | The export SVG is drawn by the interface and checked in Rust against an allowlist before any use | The interface already has the layout and styles; the check keeps repository text from smuggling scripts, links, styles or external resources into a file or the renderer, whichever code drew it |
| 2026-12-09 | The export's save dialog runs in Rust, and a missing extension is added only when no file has that name | The destination never comes from web content; a name the dialog did not confirm must not replace an existing file |
| 2026-12-09 | Tiled PDF notes use the standard Helvetica font with ASCII text | Page numbers and directions need no embedded font, and keep the notes outside the diagram's own fonts |
| 2026-12-10 | Diagrams of more than 400 boxes are laid out without ELK's model order | Model-order crossing minimization took about 20 s for 1,000 boxes and over 10 minutes for 3,000; without it they take 2.3 s and 12.5 s, and smaller diagrams keep the source order that makes them readable and stable |
| 2026-12-10 | Commit snapshots and file comparisons of commit pairs are computed once and shared by concurrent callers | Several windows of the same commits otherwise captured trees and counted lines once each, tripling the time for five |
| 2026-12-09 | No standing trust per repository or remote: fetch, branch switch and temporary worktrees ask on every use | A remembered approval is a permission a repository could later exploit; asking each time keeps consent scoped to one action, so there is nothing to revoke except saved tokens, which Accounts removes |
| 2026-12-09 | Backend error and progress messages stay US English sentences written in Rust, each with a stable error code | Version 1 ships one language; the interface can replace a message by its code when another language is added, without changing the command contract |
| 2026-12-09 | Quitting asks the interface once to end the work and show the worktrees kept; a second close or exit request goes through | The user sees what stays on disk before the window disappears, and a stuck interface can never prevent quitting; cleanup still runs, once, at exit |
| 2026-12-09 | The worktree manifest stays in the application data folder when the user chooses another worktree folder, and each record keeps its own folder | Recovery never depends on a folder the user may move, empty or unmount; changing the folder never abandons worktrees already created |
| 2026-12-09 | A complete-architecture export is laid out in its own layout worker, up to 3,000 boxes | The user's diagram and arrangement must not change or wait; past that size an automatic layout of everything is neither quick nor readable, and the current diagram with collapsed groups remains |
| 2026-12-09 | Export drawings use presentation attributes with colors copied from the theme tokens, checked by a test | The allowlist accepts no styles, and a file read outside the app cannot resolve CSS variables; the test keeps the copy equal to `tokens.css` |
| 2026-12-09 | The diagnostic report is assembled from typed values and never from messages, paths or Git output | Pattern-based redaction of free text misses what it does not recognize; values that cannot hold a name or a secret need no redaction |
| 2026-12-09 | The interface keeps its recent failures as a command name and an error code, in memory, for the report only | Error messages may quote paths, references or remote text; the code is enough to tell which area failed |
| 2026-12-10 | Unmaintained crates reported by `cargo audit` are kept while they come from upstream dependencies (Tauri, resvg/svg2pdf, keyring) | They have no known vulnerability, and replacing them means forking those dependencies; a vulnerability still fails CI |
| 2026-12-10 | A version tag creates a draft release; publishing it is a separate, manual step | The maintainer checks the installers before anyone can download them, and a pushed tag can never move |
| 2026-12-10 | macOS 11 is the minimum system version | Module workers, which run the diagram layout, need the WebKit of Safari 15, which macOS 11 and later can run |
