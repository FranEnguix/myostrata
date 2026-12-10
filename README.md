# Myostrata

Myostrata is a free, open-source desktop application for exploring how the
architecture of a Git repository changes between two points in its history. Pick
any two commits, branches, tags, the staging area or the working tree, and see
what changed, file by file and line by line.

> **Status: preparing the first release, `1.0.0`.** Release installers will be
> published on the [releases page](https://github.com/FranEnguix/myostrata/releases);
> see [docs/INSTALL.md](docs/INSTALL.md). Until then, build from source.

## Features

- **Open any repository.** Choose any folder inside a Git working tree, including
  subdirectories and linked worktrees. Bare repositories are not supported.
- **Browse history** as a commit graph with branches, remote-tracking branches and
  tags. Hovering or focusing a commit shows the components it changed and
  highlights them in the diagram.
- **Choose what to compare.** Click a point to choose **A** (base) and right-click
  it, or press Shift+Enter, to choose **B** (target). Any commit, branch, tag, the
  staging area or the working tree can be either side. Choosing the same point for
  both compares it with the working tree.
- **See the architecture change.** For Rust, Python, JavaScript and TypeScript,
  Myostrata draws a UML diagram of both sides at once. Added, deleted, modified,
  renamed and moved declarations, members and relationships are marked, inside
  their real modules and packages. Filter, search (Ctrl+K), focus on a
  declaration's dependencies, or switch on a heat map of how much changed. The
  diagram has a keyboard-operable outline as an alternative.
- **Read every change.** The Changed files view lists every file with line counts.
  Side-by-side diffs keep exact line endings, highlight syntax offline, and copy
  the original text exactly.
- **Compare in separate windows.** Right-click a component, member or file to
  compare it in its own native window. A window can keep its own A and B, follow
  the main window, or be frozen so it never changes.
- **Stay current.** Comparisons update when you save files, commit or switch
  branches, unless you pause updates.
- **Act deliberately.** Fetch from a remote, switch to a local branch, or open any
  commit in a temporary worktree, always after you ask and only when it is safe.
  You can also open either side of a comparison in your editor.
- **Export** the diagram as SVG, PNG or PDF.

## Safety

Reading and analyzing a repository never runs hooks, filters, `textconv`
programs, fsmonitor, pagers, credential helpers or any other program configured
by the repository. It never writes to `.git` and makes no network requests.
Working-tree files are read without following symbolic links. Fetching, switching
branches and temporary worktrees run only when you ask, after checks that refuse
unsafe states. They never use force options. See
[docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) and
[docs/SECURITY_REVIEW.md](docs/SECURITY_REVIEW.md) for how this is enforced and
tested.

Myostrata sends nothing anywhere: no telemetry, usage analytics or crash reports.

## Requirements

- Windows 10 (version 1809 or later) or 11, macOS 11 or later, or an x64 Linux
  distribution with WebKitGTK 4.1. See [docs/INSTALL.md](docs/INSTALL.md).
- [Git](https://git-scm.com/) 2.45 or newer, installed and on your `PATH`.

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

Myostrata reads source code statically and never executes it. It analyzes Rust,
Python, JavaScript and TypeScript, and reports the declarations and relationships
that are explicit in the source. It does not infer runtime behavior: macros,
dynamic imports, metaclasses, structural typing and similar constructs are only
partly understood. Every text file can be compared line by line.

## Contributing

Issues, ideas and pull requests are welcome. Read [CONTRIBUTING.md](CONTRIBUTING.md)
and the [Code of Conduct](CODE_OF_CONDUCT.md). Report security problems privately as
described in [SECURITY.md](SECURITY.md).

## License

Myostrata is licensed under the [Apache License 2.0](LICENSE). See [NOTICE](NOTICE).
The third-party software it includes is listed, with its licenses, in
[THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md); the application shows the same texts in
Settings, under About.
