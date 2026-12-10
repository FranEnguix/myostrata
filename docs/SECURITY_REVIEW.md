# Security review

This review checks Myostrata against its security model, described in
[SECURITY.md](../SECURITY.md) and in [ARCHITECTURE.md](ARCHITECTURE.md),
"Git safety boundary". For each area it names the code that enforces the rule
and the tests that show it. A full review is repeated before each release.
A change that touches a boundary is reviewed against the matching section.

- **Reviewed:** 2026-12-10, on `main` before the first release.
- **Method:** a source reading of each boundary, searches for risky
  constructs (listed under each area), and the automated tests named below.
  All of them run in CI on Linux, Windows and macOS.

## Summary

| Area                                                  | Result                                                                             |
| ----------------------------------------------------- | ---------------------------------------------------------------------------------- |
| Passive analysis runs no repository code              | Holds; one gap fixed (borrowed object stores)                                      |
| Paths, names and references from repositories         | Holds                                                                              |
| Interface and window boundary                         | Holds; one test added (window checks)                                              |
| Repository actions (fetch, switch, worktrees, editor) | Holds                                                                              |
| Credentials                                           | Holds; one gap fixed (credentials in remote addresses)                             |
| Logs, diagnostics and process arguments               | Holds                                                                              |
| Dependencies                                          | JavaScript and Rust audited: 0 vulnerabilities; unmaintained upstream crates noted |

## Passive analysis

Rule: reading and analyzing a repository runs no program the repository
names. It also makes no network request.

- Git is the only program passive analysis starts (`git/command.rs`,
  `git/batch.rs`). It runs by its absolute path, without a shell. The
  environment is rebuilt from an allowlist, so every `GIT_*` variable is
  dropped, including `GIT_DIR`, `GIT_CONFIG_*` and
  `GIT_ALTERNATE_OBJECT_DIRECTORIES`. Every command carries command-local
  settings. They turn off fsmonitor, hooks (an app-owned empty
  `core.hooksPath`), credential helpers, askpass, proxies, SSH commands,
  external diff, every network protocol, lazy fetch, replacement objects,
  maintenance and submodule recursion.
- Contents come from raw object reads (`cat-file --batch` without
  `--filters`) and raw file reads. No command that can run a filter or
  `textconv` is used. `git status` is not used.
- Discovery goes through Git with `-C`, so Git's ownership check
  (`safe.directory`) stays in force. A `core.worktree` that points outside
  the chosen folder is refused.
- **Fixed in this review:** a repository's `objects/info/alternates` file
  makes Git read objects from other folders. It was not validated, so a
  repository could point passive reads at another location, including a
  network share. Opening a repository now checks the file, and every file it
  chains to, as deep as Git follows. Each entry must be an existing local Git
  object folder. Network (UNC) paths are refused on Windows before they are
  touched, and quoted entries are refused rather than interpreted
  (`repository::check_alternates`).

Evidence:

- `app::tests::passive_analysis_runs_no_repository_programs_and_writes_nothing`
- `snapshot::tests::passive_capture_leaves_repository_state_untouched`
- `live::tests::fingerprints_never_run_repository_filters`
- `git::command::tests::environment_drops_git_redirection_variables`
- `git::command::tests::safety_options_precede_subcommand_arguments`
- `git::command::tests::plain_path_commands_keep_every_other_safety_option`
- `git::command::tests::classifies_ownership_failures`
- `git::batch::tests::rejects_specs_that_could_desync_protocol`
- `revisions::tests::accepts_local_borrowed_object_stores_and_refuses_unverifiable_ones`

## Paths, names and references

Rule: no read or write outside the authorized repository, metadata or
app-owned folders, and no failure on unusual names.

- Repository paths are logical paths (`git/repo_path.rs`). They refuse
  traversal, `.git` components, absolute forms and names Windows cannot
  represent. Working tree reads do not follow links or junctions in parent
  folders.
- Object IDs must be full lowercase hexadecimal, and reference names are
  checked before use. Arguments end with `--end-of-options` or `--` where Git
  accepts it.
- Parsing is bounded: file size limits, nesting depth on analysis threads,
  and similarity budgets.

Evidence:

- `git::repo_path::tests::*`
- `git::object_id::tests::rejects_abbreviated_uppercase_and_options`
- `revisions::endpoint::tests::validates_reference_names`
- `snapshot::tests::symlinked_parent_directory_is_never_read_through`
- `snapshot::tests::junctioned_parent_directory_is_never_read_through`
- `snapshot::tests::intent_to_add_skip_worktree_gitlink_and_nested_repository`
- `analysis::snapshot::tests::deep_nesting_is_bounded_on_analysis_threads`
- `analysis::snapshot::tests::reports_files_over_limits_and_undecodable_files`

## Interface and window boundary

Rule: the interface renders untrusted text only as text. Each window reaches
only what it may.

- The Content Security Policy allows only packaged scripts, styles and fonts.
  It allows no remote pages, frames or forms, and no inline scripts. The
  prototype is frozen and no global Tauri object is injected.
- Searched for `dangerouslySetInnerHTML`, `innerHTML`, `eval`,
  `new Function`, `document.write`, links and `window.open` in `src`. None
  are present outside tests. Diagram export builds SVG from typed data and
  checks the result against an element and attribute allowlist before
  rendering.
- Capabilities grant events, window controls and, for the main window only,
  native open, save and message dialogs. Neither window gets generic
  filesystem, shell or HTTP access. Links open from Rust, from a fixed list
  of official addresses only.
- Every command checks the calling window. Main-window actions refuse other
  windows, and a comparison window reaches only the session recorded for its
  own label. The two exceptions, `get_environment` and `get_live_state`, are
  read-only.
- **Added in this review:**
  `app::tests::every_command_checks_the_window_that_called_it`. It fails when
  a new command lacks a window check.

Evidence:

- `app::tests::every_command_checks_the_window_that_called_it`
- `export::tests::refuses_anything_but_static_drawing`
- `app::about::tests::links_only_to_the_official_repository`
- `draw.test.ts` (escaping)
- `app::export::tests::refuses_relative_missing_and_protected_locations`
- `layouts::tests::rejects_invalid_positions`

## Repository actions

Rule: actions that change files or use the network need an explicit request.
They refuse unsafe states and never use force options.

- **Fetch** accepts only HTTPS and SSH remotes that have no embedded
  credentials, no `ext::` transport and no rewrite. Credential helpers and
  SSH commands set by the repository are dropped. Only those from user or
  system configuration remain, or the app's own helper. Remote-tracking
  references are never pruned.
- **Fixed in this review:** a token used as the user name
  (`https://<token>@host/...`) was accepted, and the address of a refused
  remote went to the fetch dialog unchanged, password included. A user name
  with a GitHub or GitLab token prefix, or 40 or more token characters, now
  counts as a credential. Credentials of any scheme refuse the remote, and the
  interface receives the address with them replaced by `***`
  (`actions::fetch::shown_url`).
- **Switch and worktrees** run with an empty hooks folder. They refuse
  commits whose attributes need content filters, and run none. They never use
  `--force` or `git clean`, and refuse to write over local work or ignored
  files. Cleanup removes only worktrees recorded in the app's manifest whose
  folders still match it.
- **Editor**: the program is the system default for plain text, or a
  user-chosen executable. It cannot be a script run through the command shell,
  and cannot sit inside the repository or a temporary worktree. The file is
  passed as one argument, never through a shell.

Evidence:

- `actions::fetch::tests::refuses_remotes_configured_unsafely_by_the_repository`
- `actions::fetch::tests::keeps_only_trusted_credential_helpers_and_ssh_commands`
- `actions::fetch::tests::never_prunes_remote_tracking_refs`
- `actions::fetch::tests::classifies_urls`
- `actions::fetch::tests::shows_urls_without_their_credentials`
- `actions::switch::tests::*`
- `actions::worktrees::tests::refuses_commits_that_need_content_filters_and_runs_none`
- `actions::worktrees::tests::never_manages_unrecorded_folders_and_sets_a_damaged_manifest_aside`
- `actions::worktrees::tests::refuses_worktree_folders_that_are_not_plain_folders_outside_repositories`
- `actions::editor::tests::*`

## Credentials

Rule: tokens live only in the system's secure storage, or in memory for the
session. They reach only the host and repository they were saved for.

- Token values are never written to the accounts file and never sent to the
  interface.
- During a fetch, Git runs Myostrata's own helper. The helper asks the
  running app over a private channel: a named pipe that refuses remote
  clients on Windows, or a socket in a new private folder elsewhere. The
  channel is opened with a random per-fetch key from the system's secure
  random source.
- The broker answers only HTTPS requests for the saved host and repository,
  a limited number of times. The token never appears in arguments,
  environment variables or files. The environment carries only the channel
  address and the per-fetch key, and both stop working when the fetch ends.

Evidence:

- `auth::tokens::tests::*`
- `actions::fetch::tests::gives_a_saved_token_only_to_the_app_helper`
- `auth::broker::tests::*`

## Logs, diagnostics and process arguments

Rule: no secret or source content in logs, diagnostics or process arguments.

- The backend writes to standard error once, when startup fails. There is no
  logging framework, and the frontend has no `console` calls outside tests.
- I/O errors expose the error kind, not the operating system's message,
  which can contain paths. The diagnostic report is built from typed facts
  and shown for review before it is copied.
- Git arguments are object IDs, checked reference names, logical paths and
  fixed options. Tokens are never among them.

Evidence:

- `app::diagnostics::tests`
- `services/ipc.test.ts`

## Dependencies

- **JavaScript:** `npm audit` on 2026-12-10 found 0 vulnerabilities.
- **Rust:** CI runs `cargo audit` against the RustSec advisory database on
  every push and pull request (job "Rust dependency audit"). A vulnerability
  fails the run. On 2026-12-10 it found 0 vulnerabilities in 554 crates.
  - Three yanked releases (serde, serde_core and serde_derive 1.0.229) were
    updated to 1.0.230.
  - Six crates are marked unmaintained. None has a known vulnerability, and
    each comes from an upstream dependency:
    - `chrono`, through Tauri's build utilities (`serde_with`);
    - `rustybuzz` and `ttf-parser`, through the resvg and svg2pdf export stack.
      Myostrata also reads font names with `ttf-parser`, because it must match
      the fonts resvg uses;
    - `zbus_names`, `zvariant` and `zvariant_derive`, through the Linux D-Bus
      stack used by `keyring` and the opener plugin.

    They are reviewed again when those dependencies move to maintained
    replacements.
- **Licenses:** `npm run notices:check` keeps `THIRD_PARTY_NOTICES.md` in
  step with `Cargo.lock` and the installed packages. CI runs it.

## Known limits

- Network locations are recognized only as Windows UNC paths. A Windows
  drive letter mapped to a share, or a network mount on macOS or Linux, looks
  local, so an alternate placed there would still be read.
- A token used as a user name is recognized by its prefix or its length. A
  short token without a known prefix looks like a user name, and is shown and
  passed to Git as the remote's address.
- The program chosen as external editor runs with the user's own rights and
  environment. Myostrata checks where it is, not what it does.
- A repository on a network share that the user opens is read like any other
  folder. Opening it is the user's choice.
