## Summary

<!-- What does this change and why? Link related issues (for example "Fixes #12"). -->

## How was it tested?

<!-- Automated tests added or run, and any manual checks (OS, Git version). -->

## Checklist

- [ ] `npm run check`, `cargo fmt --check`, `cargo clippy -- -D warnings` and `cargo test` pass
- [ ] Generated bindings are regenerated if IPC types changed (`npm run bindings`)
- [ ] `CHANGELOG.md` is updated under `[Unreleased]` for user-visible changes
- [ ] No code from analyzed repositories is executed and no network access is added to analysis
