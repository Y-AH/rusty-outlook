# Rusty Outlook runbook

## Check the offline demo

1. Run `cargo run --offline --quiet --locked -- --demo` at the repository root.
2. Compare the result with the expected synthetic output below.
3. Run `cargo test --locked -p outlook-core unread` if the second row changes.
   Its two unread messages are outside the selected folder.

```text
Rusty Outlook | Demo inbox
Unread  Design review
Read    Lunch plans
```

## Check the desktop reader

1. Run `cargo run --locked --features desktop -- --demo` in a Linux graphical
   session. The Inbox should have six rows, including one **Lunch plans** row.
2. Open **Design review**. Check for the Inbox and Sent Items messages. Use
   **Page Down** and **Page Up** in a short window. The Inbox badge stays at
   three and the row keeps its unread dot.
3. Use **↓** to open **Lunch plans**. It appears read in Inbox. Press **→**
   to select Studio, where the same conversation appears unread. Use **←**
   to return to Inbox.
4. Open **Field guide proofs**. Click **Retry** or press **Enter**. The first
   message should remain visible and the missing reply should appear once.
5. Open **An evening at the gallery**. Expect **Preview only** with no HTML
   or image. Select Deleted Items to check the empty state. Close with **Ctrl+W**.

For a Linux network check, run the following immediately after the desktop
build above, then repeat the steps. The command traces the executable, so
Cargo downloads stay outside the trace. Expect only local display and desktop
connections. Investigate any IPv4 or IPv6 socket, DNS request or URL launch.

```bash
strace -f -e trace=socket,connect,execve target/debug/rusty-outlook --demo
```

The synthetic tracking URL also has an [offline regression test](../../crates/core/tests/thread.rs).
This check covers the demo process. Browser and live mailbox behavior are unverified.

## Diagnose a local verification failure

1. Check `git status --short --branch`, `rustc --version` and `cargo --version`.
   Compare them with the [development environment](development-and-config.md).
2. For an unavailable component, inspect `rustup component list --installed`.
   The verification commands use rustfmt and Clippy.
3. If `--locked` fails, inspect `git diff -- Cargo.toml Cargo.lock crates/`
   for an intentional dependency change. The lockfile includes the optional
   desktop dependencies.
4. Reproduce a mailbox rule failure with `cargo test --locked -p outlook-core`.
   Keep the failing input synthetic and rerun the [workspace checks](../../README.md#verify).

## Investigate a protocol mismatch

1. Identify the expected behavior in the [operation matrix](../contracts/outlook-web.md)
   and compare the capture date with the script build.
2. Determine whether the mismatch concerns a request, an individual response,
   cached state or presentation. A successful HTTP status alone is insufficient.
3. Reproduce the smallest relevant difference in a synthetic test. Use the
   [capture plan](../research/capture-plan.md) only if a specific gap remains.
4. Update the contract, the affected tests and the [tracker](../tracker.md)
   together. Record remaining uncertainty in [open questions](../open-questions.md).

## Check a proposed commit

Run `git diff --cached --check` and `git diff --cached --stat`, then review the
staged patch for credentials, mailbox data and unrelated changes. If a private
capture is staged, remove that path from the index with `git rm --cached -- <path>`
and confirm the local file still exists outside version control.
