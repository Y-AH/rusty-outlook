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
This check covers the demo process. Live mailbox behavior requires a separate check.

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

## Check the experimental connection

Use an approved primary test mailbox on Linux with a graphical session and
one of the [supported browser installations](development-and-config.md#managed-browser).
Keep private data out of terminal logs, captures and screenshots. Only the
account owner handles interactive sign-in. Stop on a policy refusal.

1. Choose a disposable unread plain-text message with a known folder count.
   Establish the baseline without opening it in another reading pane. Include
   an inert external image on a controlled test host if checking for tracking.
2. Run `cargo run --locked --features desktop -- --connect`. Check that a
   separate Chromium window opens. Complete normal sign-in and MFA there.
   Leave it open. A Microsoft prompt alone does not establish connectivity.
3. Verify the address in the native status bar and the distinguished Inbox,
   including its count. If these cannot be verified, sign out locally.
   Compare the first page and **Load more**. Switch folders during a request.
4. Open the unread conversation. Verify the body or labeled fallback, sender,
   folder, unchanged count and row indicator. Independently compare server
   unread state, absence of receipts and test-host traffic. Use only controlled
   test items. No mailbox writes are part of this check.
5. Close the native reader. Check that its browser exits and other browser
   sessions are undisturbed. Relaunch. Confirm the account again, allowing
   for required policy prompts. Check expiry and denial separately when those
   conditions occur. Verify that previous data disappears on failure.
6. Click **Sign out locally**. Verify that the profile directory is gone.
   For cleanup with the app closed, use
   `cargo run --locked --features desktop -- --sign-out`. This forgets local
   state. OS or organizational single sign-on can still recognize an account.

If Chromium closes, retry with **Sign in**. For a busy profile, close the
owning app and inspect its status. Never delete an unexplained browser lock
or attach to another browser. A rejected service read after sign-in can mean
the account or build requires capabilities this adapter lacks. Record the
phase and sanitized outcome only. Do not supply a HAR, token or custom header.

### Browser check without an account

```bash
cargo test --locked -p outlook-web private_chrome_pipe_and_restart -- --ignored
```

This optional check uses a temporary profile and an installed headless browser.
It intercepts the Outlook document before dispatch and substitutes synthetic
responses for startup, page and thread calls. It exercises the pipe, isolated
world, response projection, restart and local cleanup. It does not establish live service authorization.
