# Rusty Outlook

A Rust 2024 workspace for a native Outlook client. Use `--demo` for offline work.
Normal startup uses a dedicated managed browser. Start with
[CONTEXT.md](CONTEXT.md) for vocabulary and [docs/README.md](docs/README.md)
for decisions, contracts and operations.

## Truth and conflicts

- Check the current checkout, revision, changes and target environment first.
  Code and passing tests establish local behavior. [The tracker](docs/tracker.md)
  records what has been verified and what still needs evidence.
- Accepted [architecture decisions](docs/adr/) describe design intent. Keep
  proposals and [open questions](docs/open-questions.md) distinct from accepted decisions.
- For Outlook behavior, compare the [protocol notes](docs/contracts/outlook-web.md)
  with dated observations. Identify the client build when possible. A code path
  in a bundle can be disabled for a given account.

## Boundaries

- Use `--demo` and synthetic fixtures for development, tests and screenshots.
  Keep real account data, credentials, profiles, HARs, private exports and
  downloaded application bundles outside the repository.
- The browser owns sign-in. Respect account policies and interactive prompts.
  Never replay captured credentials or attach to a personal browser profile.
- Keep mailbox writes explicit. Preserve unread state unless the user opts
  into automatic marking. Test live writes only on approved disposable mail. Separate sending mail and meeting responses from local
  tests. Verify the account, action and recipients before any live write.
- Keep local changes, commits, pushes and releases within the requested scope.
  The [CI workflow](.github/workflows/ci.yaml) only runs verification.

## Design rules

- Keep launch and presentation in [the app](crates/app/). Pure mailbox rules
  belong in [outlook-core](crates/core/). Keep Chromium and service operations in
  [outlook-web](crates/web/). Keep wire objects out of the views. Add storage
  when its first callers need it.
- Parse identifiers at the adapter boundary. Preserve case and distinguish
  account, folder, conversation and item identities. Use enums and exhaustive
  matches for closed alternatives. Handle unknown remote values explicitly.
- Follow the [mailbox contract](docs/contracts/mailbox.md) for folder counts,
  overlapping pages and partial updates. Test each new rule with a small example.
- Document a change to behavior with its contract and verification. Record
  material design choices in a numbered ADR with status, date, context, decision
  and consequences. Keep implementation status in the tracker.

## Verification

Run the narrowest relevant test while iterating. For folder counts use
`cargo test --locked -p outlook-core unread`. Run the [full checks](README.md#verify)
and `cargo run --locked -- --demo` before handing off a workspace change.
Report checks that could not run and distinguish offline tests from live account
verification.

## Commits and pre-push checks

- **Conventional Commits.** Every commit message must follow Conventional
  Commits: `<type>(<optional-scope>): <imperative summary>` using standard types
  (`feat`, `fix`, `docs`, `refactor`, `test`, `chore`, `ci`, `build`, `perf`,
  `style`) and workspace scopes when helpful (`app`, `core`, `web`, `store`,
  `docs`, `ci`, `repo`). Keep the subject lowercase, concise (<= 72 chars), and
  without a trailing period; add a body explaining *why* for non-trivial changes.
- **Pre-push checklist.** Before pushing any commits to a remote:
  1. **Privacy & hygiene.** Confirm no real account data, PII, credentials,
     cookies, bearer tokens, tenant IDs, HAR files, or private paths exist in
     the diff or commit metadata.
  2. **Identity & signing.** Confirm `git log -1` shows the intended author
     email and a valid signature for this repository.
  3. **Docs & tracking.** Update affected docs, ADRs, contracts, or
     [the tracker](docs/tracker.md) alongside behavior changes.
  4. **Workspace verification.** Ensure all checks pass locally:
     - `git diff --check`
     - `cargo fmt --all --check`
     - `cargo clippy --workspace --all-targets --locked -- -D warnings`
     - `cargo clippy --workspace --all-targets --no-default-features --locked -- -D warnings`
     - `cargo test --workspace --locked`
     - `cargo run --locked --no-default-features --quiet -- --demo`
  5. **Remote & branch check.** Confirm `git status`, `git remote -v`, and the
     commits being pushed (`git log @{u}..HEAD`) match the intended target.
