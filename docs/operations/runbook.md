# Rusty Outlook runbook

## Check the offline demo

1. Run `cargo run --offline --quiet --locked --no-default-features -- --demo` at the repository root.
2. Compare the result with the expected synthetic output below.
3. Run `cargo test --locked -p outlook-core unread` if the second row changes.
   Its two unread messages are outside the selected folder.

```text
Rusty Outlook | Demo inbox
Unread  Design review
Read    Lunch plans
```

## Check the desktop reader

1. Run `cargo run --locked -- --demo` in a Linux graphical
   session. The Inbox should have six rows, including one **Lunch plans** row.
2. Open **Design review**. Check for the Inbox and Sent Items messages. Use
   **Page Down** and **Page Up** in a short window. The Inbox badge stays at
   three and the row keeps its unread dot. Verify the reply label and
   UTC times. Press **H** for the normalized version with quoted history
   and again to return to the unique text.
3. Use **↓** to open **Lunch plans**. It appears read in Inbox. Press **→**
   to select Studio, where the same conversation appears unread. Use **←**
   to return to Inbox.
4. Open **Field guide proofs**. Click **Retry** or press **Enter**. The first
   message should remain visible and the missing reply should appear once.
5. Open **An evening at the gallery**. Expect **Preview only** with no HTML
   or image. Select Deleted Items to check the empty state. Close with **Ctrl+W**.
6. Run the desktop demo with `--demo previews`. Check **Lunch plans** and
   **Workshop notes**. Their multiline excerpts should occupy one line each
   in the list, with intact subjects and paragraph breaks in the pane.
   Press **End** and shrink the window. The selected row stays visible and
   the train subject wraps in the pane. Maximize and check the wider Inbox.
7. In `--demo guarded`, verify the full page replaces the initial rows.
   Select **Lunch plans** and check the conversation opens. Repeat with
   `--demo previews`. Refused operations should leave the preview available.

For a Linux network check, run the following immediately after the desktop
build above, then repeat the steps. The command traces the executable, so
Cargo downloads stay outside the trace. Expect only local display and desktop
connections. Investigate any IPv4 or IPv6 socket, DNS request or URL launch.

```bash
strace -f -e trace=socket,connect,execve target/debug/rusty-outlook --demo
```

The synthetic tracking URL also has an [offline regression test](../../crates/core/tests/thread.rs).
This check covers the demo process. Live mailbox behavior requires a separate check.

### Check the work-mail showcase

1. Launch `cargo run --locked -- --demo showcase`. In **Facilities briefing**,
   inspect the table and Arabic text, expand **Signature** and **Quoted
   history**, and check the two file cards and the inline-image count.
2. Click **Review room allocations**. Check `facilities.example.invalid/rooms`
   in the destination prompt and use **Cancel**. The demo has no browser action.
3. Open **Invitation: Facilities review**, then **View in Calendar**. Respond
   to the synthetic invitation and verify that its response is reflected after reload.
4. Repeat the reading steps at 680 logical pixels with the dark theme (`D`).
   Append `showcase` to the `strace` command above to trace the same path.

For the encrypted cache, run `cargo test --locked -p outlook-store protected`.
The test does not need Secret Service or Outlook.

## Check local MCP access

Run `cargo test --locked -p rusty-outlook mcp` for the server and read tools,
`cargo test --locked --workspace arrivals` for Inbox recovery,
`cargo test --locked -p outlook-store event_journal` for checkpoint storage and
`cargo test --locked -p outlook-web protected` for protected content.
Run the ignored keyring test only in a disposable login environment with a
private home, D-Bus session and unlocked, empty Secret Service. It replaces
and deletes test credentials. The explicit test guard is
`RUSTY_OUTLOOK_DISPOSABLE_MCP_TEST=yes`.

Follow the [synthetic automation check](mcp.md#verify-a-demo-arrival).
Run the [demo attachment download](mcp.md#download-an-attachment) and
verify that a repeat creates a separate private copy. Run
`cargo test --workspace --locked attachment_download` for membership,
cancellation, size and account checks.
Confirm that enabling opens only the loopback listener and that disabling
or exiting closes it. Check token rotation rejects the previous token and
that switching demo identities stops access. The stream should report
access revocation only on explicit disable. The demo has no durable
consent. Use the worker restart tests for replay across lifetimes and
the [reconnect guide](mcp.md#resume-a-watch) for existing watches.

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

## Check normal startup

Use an authorized primary mailbox on Linux. Keep private data out of logs
and screenshots. Only the account owner handles Microsoft prompts.

1. Check running instances. Run `cargo run --locked` and verify silent
   startup or choose **Sign in** to complete Microsoft authentication.
   Stop on policy refusal. A second launch should request window activation.
2. Verify the address, hierarchy, Inbox counts and local delivery times.
   Select a folder, open a conversation and scroll near the list end.
   Check counts and selection after refresh and after 90 seconds idle.
   An initial list refusal should leave the startup page available.
3. Use approved disposable mail to check unread state, receipt suppression
   and blocked tracking content independently. Test writes separately.
4. Close the window and verify the owned browser exits. Reopen and check
   whether the browser session survived. Do not force persistence.
5. Test **Account** → **Sign out locally…** and cancel to retain sign-in.
   Confirm **Sign out** only when removal is intended.
   With the app closed, `rusty-outlook --sign-out` also removes its profile.

### Diagnose a connection failure

If the application cannot reach the desktop session, check for another
running copy and a private XDG_RUNTIME_DIR. The app never starts the
mailbox worker when the single-instance check fails.

Check the fixed stage messages without collecting raw browser traffic.
Distinguish an interactive MFA prompt from a bootstrap timeout, a denied
operation, an identity mismatch or an unsupported response. Never delete
a profile to recover a failed refresh. If sign-in stalls, close the app
and wait for its owned browser to exit before another attempt.

When sign-in recurs near a day boundary, check the
[renewal rules](../contracts/outlook-web.md#native-token-renewal). The
refresh deadline survives rotation. A closed or suspended app can miss
the early renewal window. Complete Microsoft's prompts when required.
To exercise both expiry orders without signing in, run
`cargo test --locked -p outlook-web auth::tests` and
`cargo test --locked -p outlook-web http::tests` against local fixtures.

### Browser check without an account

```bash
cargo test --locked -p outlook-web -- --ignored
```

These checks use disposable profiles and an installed headless browser.
The test build blocks resolution outside loopback and avoids a desktop
keyring prompt. The visible live launch retains its normal credential store.
The first test supplies a local bootstrap on the alternate Outlook origin, blocks the
synthetic startup POST and checks the inert page. It exercises a synthetic
401 and successful responses for all five reads, the pipe, isolated world,
response projection, protected text exclusion, cancellation during an outstanding
call, restart and local cleanup. Live authorization remains
an independent check. The second test serves a synthetic response on
loopback. Both fresh and saved-settings requests reach the web adapter.
The browser page receives a failed fetch without the response data.
The test also checks redirects and authorization failures.

## Exercise synthetic storage

Run one reader at a time. For an isolated run, first set
`export XDG_STATE_HOME="$(mktemp -d)"` in a temporary shell. Keep that
shell for the restart. These commands use synthetic data only.

```bash
cargo test --locked -p outlook-store
cargo run --locked --no-default-features -- --demo-persistent
cargo run --locked -- --demo-persistent
cargo run --locked -- --demo-persistent interrupted
cargo run --locked --no-default-features -- --demo-persistent offline
cargo run --locked -- --demo-persistent offline
cargo run --locked -- --demo-persistent switch
cargo run --locked -- --demo-persistent interrupted
```

1. In a fresh persistent reader, open **Field guide proofs**. Press **Enter**
   and wait for two messages. Close with **Ctrl+W**. The interrupted desktop
   scenario stages a refresh and drops it before commit. Reopen offline.
   Both messages and the last successful refresh time should remain. The
   terminal interrupted scenario only inspects the previous snapshot.
2. In the regular persistent reader, use **F6** to switch from Alex to Noura.
   Verify one Arabic conversation and no designs from Alex. The accounts
   deliberately reuse IDs. Switch back and check the repaired thread.
3. In Archive, press **End**, then **Down** to load another page. Repeat
   once, then **End**. Expect journal 100, with no duplicate boundary at
   79. Press **F5**. Keep the same selection. Repeat with a restart between
   pages. An offline launch can show only the committed prefix.
4. Switch with **D**, resize below 940 logical pixels, toggle folders with
   **F9** and check the Arabic and English paragraphs. The time in the
   status bar is the last completed folder refresh in local time.

The following independent scenarios also accept `--demo-persistent`. Use
fresh state for the original failed reply. An offline persistent launch
without an existing snapshot must report missing mail.

```bash
cargo run --locked -- --demo slow
cargo run --locked -- --demo network
cargo run --locked -- --demo offline
cargo run --locked -- --demo interrupted
cargo run --locked -- --demo expired
cargo run --locked -- --demo unauthorized
cargo run --locked -- --demo previews
cargo run --locked -- --demo guarded
cargo run --locked -- --demo denied
cargo run --locked -- --demo partial
cargo run --locked -- --demo switch
```

Switch folders during the slow refresh or press **Esc**. The previous
response must not change the new selection. Network exhaustion, interruption
and offline startup leave a readable snapshot. Expiry and denial clear the
view. Unauthorized simulates startup HTTP 401 before a snapshot is loaded.
Previews simulates refusal of independent operations. Guarded allows
automatic loading of the full list. Neither changes the stored All view.
**Retry demo** restores the synthetic reader without any browser.
Partial opens the failed reply. Switch starts with the second account.
In-memory offline and interrupted modes use preloaded fixtures.

To remove each synthetic account with the persistent reader closed, run

```bash
cargo run --locked -- --forget-demo
cargo run --locked -- --forget-demo switch
```

This removes logical records from the demo database. It neither clears
Chromium state nor securely erases SQLite files.
