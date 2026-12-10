# Contributing to Myostrata

Thank you for your interest in Myostrata. Issues, suggestions and pull requests are
welcome. The maintainer, [@FranEnguix](https://github.com/FranEnguix), reviews every
contribution.

By participating you agree to follow the [Code of Conduct](CODE_OF_CONDUCT.md).
Report security problems privately as described in [SECURITY.md](SECURITY.md).

## Licensing of contributions

Myostrata is licensed under the [Apache License 2.0](LICENSE). Unless you explicitly
state otherwise, any contribution you intentionally submit is licensed under the
same terms (Apache-2.0, section 5). No CLA or DCO sign-off is required. Keep the
attribution of any third-party code you include, and only include code whose
license is compatible with Apache-2.0.

## Development setup

Prerequisites:

- [Rust](https://rustup.rs/) stable (see `rust-toolchain.toml`)
- [Node.js](https://nodejs.org/) LTS with npm
- [Git](https://git-scm.com/) 2.45 or newer
- The platform prerequisites for [Tauri 2](https://v2.tauri.app/start/prerequisites/)
  (Windows: Microsoft C++ Build Tools and WebView2; macOS: Xcode Command Line Tools;
  Linux: WebKitGTK 4.1 and the listed development packages)

```sh
npm ci
npm run tauri dev
```

## Checks

Run these before opening a pull request; CI runs the same checks.

```sh
npm run check          # typecheck, lint, frontend tests
cargo fmt --manifest-path src-tauri/Cargo.toml --check
cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings
cargo test --manifest-path src-tauri/Cargo.toml
```

If you change a Rust type that crosses the IPC boundary, regenerate the TypeScript
bindings with `npm run bindings` and commit the result.

If you add, remove or update a dependency, regenerate `THIRD_PARTY_NOTICES.md` with
`npm run notices` (it needs `cargo` and installed npm packages) and commit the result.
Fonts in `public/fonts` are listed from the table at the top of
`scripts/third-party-notices.mjs`; update it when you change them.
New dependencies need licenses compatible with Apache-2.0.

## Guidelines

- Write code, comments, documentation, UI text and commit messages in US English.
- Keep changes small and focused, with tests at the lowest layer that verifies the
  behavior. Include negative cases.
- Never execute code from analyzed repositories, add network access to analysis, or
  weaken the Git command safety controls. See [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).
- Use descriptive names and explain *why* in comments, not *what*.
- Update `CHANGELOG.md` under `[Unreleased]` for user-visible changes.
- Commit messages follow [Conventional Commits](https://www.conventionalcommits.org/)
  when practical, for example `fix: keep pinned node after refresh`.

## Test fixtures

Fixtures are generated in temporary directories with an isolated Git configuration.
Never add real or private repositories, credentials or personal data to fixtures.
Update golden files deliberately and explain the change in the pull request.

## Benchmarks

`npm run bench -- --runs 10 all` times the backend on generated repositories
(created once in `target/bench-fixtures`), and `npm run bench:layout` times
the diagram layout. Neither runs in CI or in `npm run check`. Use them before
changing analysis, comparison, history or layout code, and update
[docs/PERFORMANCE.md](docs/PERFORMANCE.md) with the machine and the results
when they change.
