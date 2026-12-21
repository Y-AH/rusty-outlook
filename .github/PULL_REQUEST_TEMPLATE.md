## Summary

- What changed and why?
- Related issue / ADR / milestone (if any):

## Verification

- [ ] `git diff --check`
- [ ] `cargo fmt --all --check`
- [ ] `cargo clippy --workspace --all-targets --locked -- -D warnings`
- [ ] `cargo clippy --workspace --all-targets --no-default-features --locked -- -D warnings`
- [ ] `cargo test --workspace --locked`
- [ ] `cargo run --locked --no-default-features --quiet -- --demo`
- [ ] Live account check (only if applicable — describe disposable/safe scope):

## Hygiene & safety checklist

- [ ] Commits follow Conventional Commits (`feat:`, `fix:`, `docs:`, `refactor:`, `test:`, `chore:`, `ci:`).
- [ ] No real account data, PII, credentials, tokens, HARs, or private paths included.
- [ ] Docs, contracts, ADRs, or `docs/tracker.md` updated where behavior changed.
