# Rusty Outlook

A native Outlook mail and calendar client for Linux, inspired by
[Rusty Teams](https://github.com/danieldaeschle/rusty-teams).

This repository currently runs a synthetic inbox in the terminal. It demonstrates
how a conversation can be read in the Inbox while it still has unread messages
elsewhere. Sign-in, synchronization and the desktop interface are planned.

## Run locally

Use stable Rust with edition 2024 support and Cargo. The demo runs offline
without a Microsoft account, browser profile or mailbox capture.

```bash
cargo run --locked -- --demo
```

## Verify

```bash
git diff --check
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
```

For the folder unread rule, run `cargo test --locked -p outlook-core unread`.
[AGENTS.md](AGENTS.md) covers change boundaries and verification.

## Documentation

The [documentation index](docs/README.md) links the [project context](docs/context.md),
[implementation plan](docs/plan.md), [tracker](docs/tracker.md) and
[runbook](docs/operations/runbook.md). [CONTEXT.md](CONTEXT.md) defines mailbox terms.
