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
| `comparison` | Pairs files between two snapshots (same path, identical content, similar content) and computes statuses and line counts. |
| `diff` | Line splitting with exact terminators, Myers diff, aligned rows, hunks and the line-ending summary. |
| `settings` | Versioned settings stored outside any repository, with atomic writes and corruption recovery. |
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

Working-tree files are read by the backend directly (no filters or textconv),
without following symbolic links or junctions, and hashed with Git's blob
format to compare them with the index and commits.
`app::tests::passive_analysis_runs_no_repository_programs_and_writes_nothing`
installs canary hooks, filters, textconv, fsmonitor, pager and external diff
programs and checks that none runs and that `.git` stays byte-identical.

## Comparisons and generations

The main window's comparison is a numbered generation. Starting a new one
cancels the previous one, and a result that is no longer current is rejected
with `STALE_GENERATION`, so an old answer can never replace a newer one. Both
sides of a generation are resolved against one ref snapshot.

Comparison windows compute their own comparisons through the same session (and
therefore the same snapshot and blob caches) without disturbing the main
generation. A window is Independent (its own A/B), Follow main (the main
window's requested A/B) or Frozen (the last displayed view, kept in memory
only and dropped when the window closes).

## Frontend (`src`)

| Folder | Contents |
|---|---|
| `app` | Main-window shell, the Zustand store that sequences requests, themes. |
| `features` | History panel and graph, changed files, diff view, details panel, repository screens. |
| `compare` | The comparison-window UI. |
| `services` | Typed wrappers around IPC commands and backend events. |
| `i18n` | All user-visible strings (US English). |
| `styles` | Design tokens and application styles. |
| `types/generated` | TypeScript types generated from Rust with `ts-rs` (`npm run bindings`); never edit by hand. |

The Content Security Policy allows only bundled scripts and styles and IPC
connections. The UI renders source text as text, never as HTML.

## Tests

- `cargo test` (in `src-tauri`) runs unit tests and integration tests against
  real temporary Git repositories with isolated Git configuration.
- `npm test` runs frontend unit tests with Vitest and Testing Library.
- `npm run check` runs typecheck, lint and frontend tests.
