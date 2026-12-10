# Acceptance checklist

Every row must have linked evidence (test name, CI run or a recorded manual test)
before `1.0.0` is released. Negative cases are part of each row.

Status legend: `todo`, `partial` (some evidence, gaps listed), `pass`, `blocked`.

| ID | Scenario | Status | Evidence |
|---|---|---|---|
| APP-01 | First launch, no account: open local repository, initial `HEAD → Working tree`, no network | todo | |
| APP-02 | Open a subdirectory or linked worktree: correct root and per-worktree HEAD/index | partial | `revisions::tests::discovers_root_from_subdirectory`, `linked_worktree_has_its_own_head`, `rejects_bare_repository_and_git_dir`; manual UI check pending |
| APP-03 | Repository switch with open comparison windows: cancel preserves, confirm closes and isolates | todo | |
| APP-04 | Corrupt settings or cache recover safely without touching source or worktrees | partial | `settings::tests::corrupt_file_is_backed_up_and_defaults_used`, `analysis::disk_cache::tests::drops_damaged_entries_and_entries_of_other_versions`; worktree recovery pending |
| GIT-01 | Primary/secondary click on divergent points compares exact A→B (no merge-base, no checkout) | partial | `app::tests::divergent_branches_compare_exact_endpoints_without_merge_base`; manual UI check pending |
| GIT-02 | Same point chosen for A and B compares A → Working tree with explicit labels | partial | `app::tests::same_point_compares_against_working_tree`, `revisions::endpoint::tests::same_point_compares_to_working_tree` |
| GIT-03 | Different refs at an identical hash show no differences | partial | `app::tests::different_refs_at_same_commit_show_no_differences` |
| GIT-04 | Repeated A selection keeps B; swap reverses the effective pair; reset restores defaults | partial | `revisions::endpoint::tests::{primary_and_secondary_replace_only_their_side, swap_reverses_the_effective_pair, reset_restores_default_pair}` |
| GIT-05 | HEAD, index and disk hold independent values; untracked included, ignored untracked excluded | partial | `snapshot::tests::head_index_and_working_tree_hold_independent_values` |
| GIT-06 | Tracked ignored file, staged deletion, symlink, gitlink handled without following links or recursing | partial | `snapshot::tests::{staged_deletion_and_deleted_files, intent_to_add_skip_worktree_gitlink_and_nested_repository, symlinked_parent_directory_is_never_read_through, junctioned_parent_directory_is_never_read_through}` |
| GIT-07 | Hovering merge/root/shallow commits uses first parent/empty tree/unknown; selection unchanged | todo | |
| GIT-08 | 100k-commit DAG scrolls and filters with correct lanes and stable pagination | todo | |
| GIT-09 | Named ref advances or is deleted: live update or unavailable, no silent fallback | partial | `app::tests::deleted_ref_is_unavailable_not_substituted`; live update pending |
| GIT-10 | Authorized manual fetch updates only intended remote refs/objects | partial | `actions::fetch::tests::{fetches_into_remote_tracking_refs_only, never_prunes_remote_tracking_refs, refuses_remotes_configured_unsafely_by_the_repository}`, `FetchDialog.test.tsx`; manual check against a real HTTPS and SSH remote pending |
| GIT-11 | Safe clean branch switch with confirmation | partial | `actions::switch::tests::switches_a_clean_worktree_to_an_existing_branch`, `SwitchDialog.test.tsx`; manual UI check pending |
| GIT-12 | Dirty/staged/untracked/conflict/ignored collision/branch-in-use blocks switching | partial | `actions::switch::tests::{reports_every_kind_of_local_work_and_never_switches_over_it, refuses_operations_flags_and_branches_used_elsewhere, refuses_to_write_over_or_into_ignored_files_and_to_change_submodules, finds_ignored_entries_in_the_way, finds_paths_that_differ_only_in_case}`; conflict fixture pending |
| WT-01 | Temporary detached worktree while original is dirty leaves original intact | partial | `actions::worktrees::tests::creates_reuses_and_removes_a_clean_worktree`; manual UI check pending |
| WT-02 | Same clean commit reuses the worktree during the session | partial | `actions::worktrees::tests::{creates_reuses_and_removes_a_clean_worktree, stays_at_its_commit_when_the_branch_advances}` |
| WT-03 | Worktree stays at original commit after its branch advances | partial | `actions::worktrees::tests::stays_at_its_commit_when_the_branch_advances` |
| WT-04 | Clean exit removes verified clean owned worktrees using Git only | partial | `actions::worktrees::tests::cleans_up_clean_worktrees_and_keeps_the_rest` (`AppState::shut_down` when quitting), `app::tests::quitting_asks_the_interface_once_and_never_after_it_confirms`; manual exit check pending |
| WT-05 | Modified, ignored, untracked or ambiguous worktrees are preserved and reported | partial | `actions::worktrees::tests::keeps_every_kind_of_change_and_never_reuses_a_changed_worktree`, `worktrees.test.tsx`, `QuitDialog.test.tsx` (kept worktrees listed with paths and recovery before quitting) |
| WT-06 | Crash recovery protects uncertain data and never touches external worktrees | partial | `actions::worktrees::tests::{reconciles_leftovers_after_a_restart, never_manages_unrecorded_folders_and_sets_a_damaged_manifest_aside, creates_worktrees_in_a_chosen_folder_and_keeps_managing_them, refuses_worktree_folders_that_are_not_plain_folders_outside_repositories}` |
| AUTH-01 | Browser sign-in once; restart reuses stored helper credentials | partial | `auth::gcm::tests::*`, `settings.test.tsx`; GCM keeps the credentials and fetch reuses them through the user's helper configuration; manual check with a real account pending |
| AUTH-02 | Fine-grained PAT works within scope; session-only fallback without keychain | partial | `auth::tokens::tests::{keeps_secrets_out_of_the_accounts_file, matches_only_the_host_and_repository_a_token_was_saved_for, keeps_session_tokens_in_memory_only}`, `auth::broker::tests::*`, integration test `credential_helper` (Git runs the app's helper and gets the token only for its scope), `actions::fetch::tests::gives_a_saved_token_only_to_the_app_helper`; manual fetch with a real fine-grained token pending |
| AUTH-03 | Expired/revoked/wrong-host token gives recoverable error; shared credentials untouched | partial | `auth::broker::tests::{answers_only_requests_for_the_saved_scope, reports_whether_the_remote_accepted_the_token}` (other hosts, repositories and redirects get nothing; Git's reject marks the token rejected and the fetch error points to Accounts); removing a token deletes only Myostrata's entry, and signing out of GCM is a separate confirmed action; manual check with a revoked token pending |
| UML-01 | Language fixtures produce expected IDs, members, spans and notation | todo | |
| UML-02 | Explicit implements/inheritance/resolved types produce directed edges with evidence | todo | |
| UML-03 | Add/delete/move/rename/modify and edge-only changes: correct union, flags and counts | todo | |
| UML-04 | Duplicate candidates or parse errors: no unsafe match or false deletion | todo | |
| UML-05 | External imports become placeholders only | todo | |
| UML-06 | Base/Target/Combined and status/group filters keep underlying totals | todo | |
| UML-07 | Search reveals, centers and pins deleted or member symbols | todo | |
| UML-08 | Real pan/zoom/pin/hover/right-click input; drag never pins | todo | |
| UML-09 | Re-layout, manual positions, resize and topology changes stay valid | todo | |
| UML-10 | Large graphs: semantic zoom, bounded rendering, cycle-safe neighborhoods | todo | |
| HEAT-01 | All heat metrics, including all-zero and unknown cases | todo | |
| HEAT-02 | Heat map with hover/pin, theme switch and restart persistence | todo | |
| DIFF-01 | Secondary click opens separate native nonmodal comparison windows | todo | |
| DIFF-02 | Independent windows keep endpoints; follow mode tracks main; unlink retains context | todo | |
| DIFF-03 | Frozen comparisons stay byte-identical through edits/commits/switches; thaw resumes | todo | |
| DIFF-04 | Frozen frame highlight setting; maximize and monitor moves | todo | |
| DIFF-05 | Left/Split/Right, separator, wrapping, restored ratio and scroll anchor | partial | `DiffView.test.tsx` (single-pane filler removal); manual window check pending |
| DIFF-06 | Added/deleted/moved/multi-file/unchanged/unknown subjects render correctly; exact copy | todo | |
| DIFF-07 | Hunk navigation ring and counter; disabled for zero changes | partial | `DiffView.test.tsx` (cyclic navigation and counter) |
| DIFF-08 | Full file diff for unsupported language and binary files | todo | |
| DIFF-09 | External editor for historical/current/frozen/staged content | partial | `actions::editor::tests` (matching, changed, missing and current working-tree files; frozen refusal; staged copy; commit file from a reused verified worktree; links refused; program path and argument checks), `EditorPrompt.test.tsx`, `DiffView.test.tsx`, `CompareApp.test.tsx`, `settings.test.tsx`; manual check with real editors pending |
| LIVE-01 | External saves, commits and branch switches update incrementally | todo | |
| LIVE-02 | Rapid A/B changes and repository switch reject stale generations | partial | `app::tests::superseded_generation_is_rejected` |
| LIVE-03 | Pause, edits, manual refresh, resume; frozen never changes | todo | |
| LIVE-04 | Cache disabled/evicted and memory pressure with frozen windows | todo | |
| EXP-01 | SVG, PNG, PDF export for three scopes | partial | `draw.test.ts` (static SVG the allowlist accepts, escaping, legend, visible-area clip, themes and backgrounds, heat), `palette.test.ts`, `ExportDialog.test.tsx` (plan facts per format, preview, save), `export::tests` (allowlist, fonts, fitted and tiled pages, PNG scale and transparency, vector PDF with embedded text, SVG byte for byte), `app::export::tests`; manual check of saved files in the app pending |
| EXP-02 | Hidden groups, metadata off, oversized export, cancel | partial | `ExportDialog.test.tsx` (metadata off by default and only on request, oversized PNG refused, closing cancels a running export), `export::tests::plans_limits_before_rendering`, `export::tests::stops_a_pdf_between_pages_when_cancelled`, `draw.test.ts` (names the repository only on request); manual check with collapsed groups pending |
| SEC-01 | Malicious hooks/filters/helpers/attributes/config execute nothing during passive analysis | partial | `app::tests::passive_analysis_runs_no_repository_programs_and_writes_nothing`, `snapshot::tests::passive_capture_leaves_repository_state_untouched`, `live::tests::fingerprints_never_run_repository_filters`, `actions::switch::tests::checks_and_switches_never_run_repository_filters`, `actions::fetch::tests::keeps_only_trusted_credential_helpers_and_ssh_commands` (repository credential helpers and SSH commands are dropped on fetch), `revisions::tests::accepts_local_borrowed_object_stores_and_refuses_unverifiable_ones`; review in [SECURITY_REVIEW.md](SECURITY_REVIEW.md); macOS and Linux CI evidence per release pending |
| SEC-02 | Traversal/symlink/unusual names/malicious IPC rejected gracefully | partial | `git::repo_path::tests::*`, `git::object_id::tests::rejects_abbreviated_uppercase_and_options`, `revisions::endpoint::tests::validates_reference_names`, `snapshot::tests::symlinked_parent_directory_is_never_read_through`, `snapshot::tests::junctioned_parent_directory_is_never_read_through`, `app::tests::every_command_checks_the_window_that_called_it` (malicious IPC from another window) |
| SEC-03 | No secrets in logs, cache, diagnostics or process arguments | done | `app::diagnostics::tests` (report from typed facts only; error command names filtered; capped), `services/ipc.test.ts` (failures kept as command and code only), `auth::tokens::tests::keeps_secrets_out_of_the_accounts_file`, `auth::tokens::tests::keeps_session_tokens_in_memory_only`, `actions::fetch::tests::gives_a_saved_token_only_to_the_app_helper`, `actions::fetch::tests::shows_urls_without_their_credentials`; logs and process arguments reviewed in [SECURITY_REVIEW.md](SECURITY_REVIEW.md) |
| A11Y-01 | Keyboard-only operation in both themes with visible focus and noncolor cues | todo | |
| REL-01 | Installers build and run on target OSs without developer tools | todo | |
| REL-02 | Opt-in signed updates; invalid signatures rejected | todo | |
| REL-03 | License, attribution, synchronized versions, changelog and CI evidence | todo | |
