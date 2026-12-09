# Myostrata

Myostrata is a free, open-source desktop application for exploring how the
architecture of a Git repository changes between two points in its history. Pick
any two commits, branches, tags, the staging area or the working tree, and see
what changed, file by file and line by line.

> **Status: early development (`0.1.0`, unreleased).** There are no installers
> yet; build from source to try it. The architecture (UML) view, live updates,
> Git actions and exports described in the [implementation plan](docs/IMPLEMENTATION_PLAN.md)
> are still being built.

## What works today

- Open any folder inside a Git working tree (linked worktrees and subdirectories
  included). Bare repositories are not supported.
- Browse history as a commit graph with branches, remote-tracking branches and tags.
- Choose **A** (base) with a click and **B** (target) with a right-click or
  Shift+Enter. Choosing the same point for both compares it with the Working tree.
  Swap reverses the comparison; Reset returns to HEAD → Working tree.
- See every changed file: added, deleted, modified, moved (by identical or similar
  content) and mode changes, with added/removed line counts.
- Read side-by-side diffs that keep exact line endings, with change navigation
  (Alt+Up / Alt+Down), Left / Split / Right layouts, line wrapping, offline syntax
  highlighting for Rust, Python, JavaScript, TypeScript, JSON, YAML and shell, and
  "Copy source" that returns the exact original text.
- Open any file comparison in its own native window. A window can keep its own A
  and B (Independent), follow the main window (Follow main), or be frozen so it
  never changes (Frozen, shown with an ice-blue frame).
- Light, dark and system themes.

## Safety

Myostrata only reads your repository. While analyzing it never runs hooks, filters,
`textconv` programs, fsmonitor, pagers, credential helpers or any other program
configured by the repository, never writes to `.git`, and makes no network
requests. Working-tree files are read without following symbolic links. See
[docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) for how this is enforced and tested.

## Requirements

- Windows 10 or later, macOS, or Linux (x64) with a system WebView
  (WebView2 on Windows, WebKitGTK 4.1 on Linux)
- [Git](https://git-scm.com/) 2.45 or newer, installed and on your `PATH`

Exact minimum operating-system versions will be documented once release builds
have been tested.

## Build from source

Prerequisites: [Rust](https://rustup.rs/) (stable, see `rust-toolchain.toml`),
[Node.js](https://nodejs.org/) 22 or newer with npm, Git 2.45+, and the
[Tauri 2 prerequisites](https://v2.tauri.app/start/prerequisites/) for your platform.

```sh
git clone https://github.com/FranEnguix/myostrata.git
cd myostrata
npm ci
npm run tauri dev      # run in development mode
npm run tauri build    # build an installer for this platform
```

## Language support

Myostrata reads source code statically and never executes it. Architecture
analysis is planned for Rust, Python, JavaScript and TypeScript; it will report
declarations and relationships that are explicit in the source and will not
infer runtime behavior (macros, dynamic imports, metaclasses, structural typing
and similar constructs are only partly understood). Every text file can already
be compared line by line.

## Contributing

Issues, ideas and pull requests are welcome. Read [CONTRIBUTING.md](CONTRIBUTING.md)
and the [Code of Conduct](CODE_OF_CONDUCT.md). Report security problems privately as
described in [SECURITY.md](SECURITY.md).

## License

Myostrata is licensed under the [Apache License 2.0](LICENSE). See [NOTICE](NOTICE).
The third-party software it includes is listed, with its licenses, in
[THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md); the application shows the same texts in
Settings, under About.
