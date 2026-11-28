## What and why

<!-- What changes, and what it fixes or enables. -->

## Checklist

- [ ] A test covers the change (a regression test for a fix)
- [ ] `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings` and `cargo test --workspace` pass
- [ ] No public signature changed (or the old one is `#[deprecated]`)
- [ ] Any new fixture is mine or minimal, with names and paths stripped
- [ ] `CHANGELOG.md` updated for user-visible changes
