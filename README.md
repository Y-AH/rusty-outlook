# Rusty Outlook

A native Outlook mail and calendar client for Linux, inspired by
[Rusty Teams](https://github.com/danieldaeschle/rusty-teams).

Explore a synthetic mailbox in a native three-pane reader or print its first
two Inbox rows in the terminal. Opening a thread preserves unread counts.
The reader shows plain text and [blocks remote content](docs/adr/0003-remote-content.md).
The demo runs in memory. Sign-in, synchronization and storage are still planned.

## Run locally

Use current stable Rust and Cargo. To open the desktop demo on Linux with
Wayland or X11, run the following command. Cargo may need to download GPUI
and its dependencies on the first build.

```bash
cargo run --locked --features desktop -- --demo
```

Click a folder or conversation, or use **← / →** for folders and **↑ / ↓**
for conversations. Use **Page Up / Page Down** to scroll the thread.
Try **Lunch plans** in Inbox and Studio to compare the unread indicators.

For the terminal demo, run without the desktop feature.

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

For desktop changes, repeat Clippy and tests with `--features desktop`
and follow the [reader checks](docs/operations/runbook.md#check-the-desktop-reader).
For the folder unread rule, run `cargo test --locked -p outlook-core unread`.
[AGENTS.md](AGENTS.md) covers change boundaries and verification.

## Documentation

The [documentation index](docs/README.md) links the [project context](docs/context.md),
[implementation plan](docs/plan.md), [tracker](docs/tracker.md) and
[runbook](docs/operations/runbook.md). [CONTEXT.md](CONTEXT.md) defines mailbox terms.
