# Changelog

All notable changes to Myostrata are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- Open any folder inside a Git working tree, including subdirectories and linked worktrees, from the
  welcome screen or with Ctrl+O; recent repositories can be removed one by one or cleared.
- History panel with a real commit graph (merge rings, stable lanes, pages of 200 commits), the
  Working tree, Staging area, HEAD, local and remote-tracking branches and tags, with upstream
  ahead/behind counts and a filter for branches and tags. The panel resizes and collapses to a rail.
- Hovering or focusing a commit shows how many components it changed against its first parent (a
  root commit against an empty tree), names them in its tooltip and highlights them in the diagram;
  commit details show the full message, people, parents and the changed components.
- A/B selection: click a point to choose A (base), right-click or Shift+Enter to choose B (target);
  swap (Ctrl+Shift+S) and reset; the same point for A and B is compared with the Working tree.
- Architecture view for Rust, Python, JavaScript and TypeScript: a UML diagram of the union of A and
  B with added, deleted, modified, renamed and moved declarations, members and relationships, real
  module and package groups, and external libraries as placeholders.
- Combined, Base only, Target only and Changed only views; filters by language, status,
  relationship kind, external placeholders, group and path; search (Ctrl+K) that reveals and pins any
  declaration and says which filter it changed; Go to group; dependency neighborhoods by direction
  and depth; a details panel with related declarations; an accessible outline tree.
- Pan, zoom and fit, semantic zoom with overview and member levels, collapsible groups and a
  visible-component budget (1,000 by default, adjustable in Performance settings); automatic
  layout in the background, with layout checks, and manual arrangement saved per repository
  outside the project.
- Heat map by changed lines, members or relationships, with a legend.
- Changed files view with added, deleted, modified, moved and mode-changed files, line counts and an
  inline side-by-side diff that keeps exact line endings.
- Native comparison windows for a declaration, a member or a file, with exact source excerpts and
  original line numbers; Independent, Follow main and Frozen modes, an ice-blue frame for frozen
  windows, Left/Split/Right layouts, wrapping, change navigation (Alt+Up / Alt+Down) and copying of
  the exact original text. A menu lists open windows.
- Offline syntax highlighting for Rust, Python, JavaScript, TypeScript, JSON, YAML and shell scripts.
- Live updates when files are saved, commits are made or branches move, with a global pause, manual
  refresh and stale results never shown under new labels.
- Fetch from a remote on request, with the remote's address and transport shown, unsafe remotes
  refused, and the outcome of the last fetch in the toolbar.
- Switching to a local branch after a confirmation, refused whenever local work, an operation in
  progress or another worktree could be affected.
- Temporary worktrees of any commit, branch or tag, in a folder you can choose, reused while clean,
  removed on quit when clean and kept, with their paths listed, when they hold changes.
- Opening either side of a comparison in your editor, with checks that the file still matches.
- Accounts: Git's own sign-in (such as Git Credential Manager) and fine-grained personal access
  tokens for a host or one repository, kept in the system's secure storage or for the session only.
- Export of the diagram as SVG, PNG or PDF (fitted or tiled pages) for the current view, the visible
  area or the complete architecture, with a preview, size limits and optional metadata.
- Settings for appearance, Git, accounts, the architecture view, code comparison, worktrees,
  performance and privacy; light, dark and system themes; a diagnostic report you can read before
  copying; About with the license texts and an optional check for new releases, off by default.
- Installers for Windows (NSIS and MSI), macOS (Apple Silicon and Intel) and Linux (AppImage and
  DEB), with an installation guide and checksums.
- Myostrata emblem: a symmetrical bat built from stacked strata, used as the application icon.

### Security

- Opening a repository checks the object stores it borrows objects from, and refuses network
  locations and anything that is not a local Git object folder.
- Remotes whose address carries a password or a token as user name are refused, and the address is
  shown with the credentials hidden.
