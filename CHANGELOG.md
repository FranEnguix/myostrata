# Changelog

All notable changes to Myostrata are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- Project foundation: Apache-2.0 license, contribution and security policies, code of conduct.
- Safe, read-only Git access: Git 2.45+ detection, a sanitized command runner that never runs
  repository hooks, filters or helpers, and immutable snapshots of commits, the staging area and
  the working tree.
- Opening a repository from any folder inside a working tree, with a recent-repositories list.
- History panel with a commit graph, branches, remote-tracking branches and tags.
- A/B selection: click a point to choose A (base), right-click or Shift+Enter to choose B (target);
  swap and reset, and the same point compared with the Working tree.
- Changed files view with added, deleted, modified, moved and mode-changed files, line counts and
  an inline side-by-side diff that keeps exact line endings.
- Native comparison windows for a file, with Independent, Follow main and Frozen modes, an
  ice-blue frame for frozen windows, Left/Split/Right layouts and change navigation.
- Light, dark and system themes; settings saved atomically, with recovery from corrupt files.
- Continuous integration on Linux, Windows and macOS, and a version-consistency check.
- Offline syntax highlighting in diffs for Rust, Python, JavaScript, TypeScript, JSON, YAML and
  shell scripts; large diffs render only the rows near the viewport.
- Myostrata emblem: a symmetrical bat built from stacked strata, used as the application icon.

### Security

- Opening a repository checks the object stores it borrows objects from, and refuses network
  locations and anything that is not a local Git object folder.
- Remotes whose address carries a password or a token as user name are refused, and the address is
  shown with the credentials hidden.
