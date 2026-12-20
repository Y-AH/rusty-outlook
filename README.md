# Rusty Outlook

A native Outlook mail and calendar client for Linux, inspired by
[Rusty Teams](https://github.com/danieldaeschle/rusty-teams).

Explore a synthetic mailbox in a native three-pane reader or print its first
two Inbox rows in the terminal. Opening a thread preserves unread counts.
The reader shows plain text and [blocks remote content](docs/adr/0003-remote-content.md).
The default demo runs in memory. An opt-in SQLite demo supports restart.
The experimental connection uses a dedicated Chromium profile. In the
[live check](docs/tracker.md#connection-check-on-2026-12-20) the reader
verified a primary mailbox and displayed folder counts and the initial
Inbox previews from startup. [ADR 0010](docs/adr/0010-browser-application-authorization.md)
now reuses the browser startup read's own in-memory application authorization
for typed service reads, matching the `Authorization` observed on all 46
Firefox Outlook service requests. A live run confirmed conversation reads
and plain-text body delivery. Independent All Inbox paging and the standalone
one-item check still need separate confirmation.

## Run locally

Use current stable Rust and Cargo. To open the desktop demo on Linux with
Wayland or X11, run the following command. Cargo may need to download GPUI
and its dependencies on the first build.

```bash
cargo run --locked --features desktop -- --demo
```

Click a folder or conversation, or use **← / →** for folders and **↑ / ↓**
for conversations. Use **Page Up / Page Down** to scroll the thread.
In **Design review**, press **H** to toggle quoted history when both
plain-text versions are available. Try **Lunch plans** in Inbox and Studio to compare the unread indicators.

For the terminal demo, run without the desktop feature.

```bash
cargo run --locked -- --demo
```

## Reopen synthetic mail offline

Run these separately. Close the first reader before starting the next one.
The terminal accepts the same options without `--features desktop`.

```bash
cargo run --locked --features desktop -- --demo-persistent
cargo run --locked --features desktop -- --demo-persistent offline
```

Use **F5** to refresh, **Esc** to cancel and **F6** to switch synthetic
accounts. **D** switches light and dark themes. **F9** toggles folders in
a narrow window. **Home / End** jump within loaded conversations.
See the [scenario commands](docs/operations/runbook.md#exercise-synthetic-storage)
for interrupted refreshes, partial failures, paging and cleanup.

## Connect a primary mailbox on Linux

Use an approved test account. Start the experimental reader explicitly.

```bash
cargo run --locked --features desktop -- --connect
```

Complete Microsoft's prompts in the separate Chrome or Chromium window and
keep that window open. If mailbox startup fails, the reader closes its browser.
An HTTP 401 at this stage does not identify a problem with the sign-in method.
Reproduce the error screen offline with
`cargo run --locked --features desktop -- --demo unauthorized`.

The reader checks primary account and folder identity before displaying
mail. Verify the account shown below the list.

- **Inbox previews only** starts with the initial Inbox and folder counts.
  Selection stays local. **F5** refreshes the page. Where offered, **F7**
  requests [one identified Inbox message](docs/adr/0008-one-inbox-message.md).
  **Enter** separately requests a conversation. Leave refused operations
  disabled until an authorized path is available. **F8**
  separately tries the All Inbox from the beginning. A first refusal can
  leave previews available after the account is reverified.
- After a verified independent Inbox read, select other folders or use
  **Load more**. Selecting an uncached conversation requests plain text
  if the operation is available. Press **Enter** to retry a missing item.
- Rehearse the separate checks offline with
  `cargo run --locked --features desktop -- --demo guarded` for success or
  `cargo run --locked --features desktop -- --demo previews` for refusal.
  Select **Lunch plans** and press **F7** for the single-message check.
  See [ADR 0007](docs/adr/0007-independent-read-checks.md) for the limits.

Times are UTC. Closing the reader retains browser
state for a possible restart. **Sign out locally** removes only Rusty
Outlook's browser profile. With the reader closed, the equivalent command is

```bash
cargo run --locked --features desktop -- --sign-out
```

The [runbook](docs/operations/runbook.md#check-the-experimental-connection)
covers prerequisites, policy limitations and live acceptance. No imported
session material, registration or real mailbox database is used.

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
