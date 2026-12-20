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
7. In `--demo guarded`, select **Lunch plans** and press **F7**. Expect
   one Inbox message with the extra sentence about sketches. Press **F5**
   to return to the refreshed preview. **Enter** opens all three messages.
   Repeat with `--demo previews`. Each refused read should disappear and
   stay unavailable after refresh. Counts should remain unchanged.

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

**Pending authenticated acceptance.** Use an approved primary test mailbox on Linux with a graphical session and
one of the [supported browser installations](development-and-config.md#managed-browser).
Keep private data out of terminal logs, captures and screenshots. Only the
account owner handles interactive sign-in. Stop on a policy refusal.

1. Choose a disposable unread plain-text message with a known folder count.
   Establish the baseline without opening it in another reading pane. Include
   a prearranged controlled tracking URL and a receipt-requesting message
   from a monitored test sender. Record baseline test-host hits and receipts
   separately to account for automated scanning. Do not create or send
   anything from this client.
2. Run `cargo run --locked --features desktop -- --connect`. Check that a
   separate Chromium window opens. Complete normal sign-in and MFA there.
   Choose any supported method that Microsoft offers in that window.
   For a [phone passkey](https://learn.microsoft.com/en-us/entra/identity/authentication/how-to-sign-in-passkey),
   keep both devices nearby with Bluetooth enabled. Scan only the browser's
   QR code using your phone. Never share the code or a screenshot.
   Leave it open. The browser should park on a Rusty Outlook notice. Stop
   if it opens an actual web mailbox, another tab or an unsupported policy
   prompt. Check the independent mailbox state before selecting a native
   row to isolate any browser-only effects. A prompt proves no authorization.
3. Verify the address in the native status bar and the distinguished Inbox,
   including its count. If these cannot be verified, sign out locally.
   Compare folder names, counts, subjects, senders and UTC delivery times
   against an independent list with automatic reading disabled. Check
   the status bar before testing further. In **Inbox previews only** mode,
   verify the initial rows, counts and plain previews. Press **F5** once and
   compare the account and selection. Leave the window open for the two-minute
   identity check. Stop on a new login requirement or unexpected account.
   For a preview-only check, stop here. Closing the reader retains the
   managed profile. Perform restart or sign-out only when separately intended.
4. The typed reads now reuse the browser startup POST's own application
   authorization in memory under [ADR 0010](../adr/0010-browser-application-authorization.md).
   If a legacy session still receives HTTP 401, leave the refused operation
   disabled for that session. On a separately authorized test
   use a controlled unread message. If **Open one
   Inbox message** appears on its preview, **F7** requests only that item.
   A successful read shows **Inbox message only**. Check for **Item body
   read verified** and **Plain text body received**. The absence of the
   button can mean there was no unambiguous local item ID.
   **Enter** is a separate conversation request.
   **Conversation read verified** can still mean a thread without text.
   An item body can also arrive via GetItem for missing thread text.
   **F8** independently tries the first All Inbox page. Only after
   **Independent Inbox read**, check **Load more**, switch folders during
   a request and press **F5** for hierarchy and count refresh. Selecting an
   uncached row in this list can initiate a thread request.
   Verify the body or labeled fallback, sender,
   folder, unchanged count and row indicator. Independently compare server
   unread state, absence of receipts and test-host traffic. Use only controlled
   test items. Refresh the selected thread again and check for lost bodies.
   Compare independent list state, the test sender's receipts and controlled
   host hits after each stage. Never accept a receipt prompt. Stop if any
   state changes unexpectedly. No mailbox writes are part of this check.
5. Close the native reader. Check that its browser exits and other browser
   sessions are undisturbed. Relaunch. Confirm the account again, allowing
   for required policy prompts. Check expiry and denial separately when those
   conditions occur. Wait for normal expiry or use a prearranged short-lived
   test session. Trigger a refresh and confirm identity or authorization
   loss clears all mail. Distinguish stale transient failures. Do not
   change account policies to simulate denial.
6. Click **Sign out locally**. Verify that the profile directory is gone.
   For cleanup with the app closed, use
   `cargo run --locked --features desktop -- --sign-out`. This forgets local
   state. OS or organizational single sign-on can still recognize an account.
   Relaunch only if authorized and confirm no previous mailbox appears
   before fresh verification.

### Diagnose a connection failure

The reader closes its managed browser on connection failure. A disappearing
window alone does not establish a browser crash. Read the native message or
the fixed `Rusty Outlook ·` status in the launch terminal.

On connection, `Inbox previews only` identifies the bundled startup page.
`Independent Inbox read` confirms a separate conversation list request.
Neither confirms that a thread body was retrieved. The first verified
nonempty plain body in a session produces **Plain text body received**.
This does not imply the rest of the conversation is complete. The reader reports a
completed manual refresh and the first successful automatic identity check
in each live session. The latter runs after two minutes without another
successful request. Earlier builds printed only `Connected · Read only`.
Use these fixed messages to identify the path without capturing live mail.

| Stage or outcome | Action |
|---|---|
| Busy profile | Close the owning reader. Never delete an unexplained lock or attach to another browser. |
| Unsupported login destination, Outlook page or additional window | Stop and review the permitted browser flow. Never disable the guard or override policy. |
| Mailbox startup HTTP 401 | Stop. The service did not accept the reader's request. Review the [current evidence](../contracts/outlook-web.md#startup-authorization) before repeating sign-in. This error alone gives no reason to switch passkeys. |
| Startup blocked | The request failed validation before dispatch. Record only the fixed category, such as message count or folder settings. Do not capture login or supply a replacement request. |
| Startup HTTP 440 or redirect | The session may have expired. Retry once if an approved session is available. |
| Explicit access denial | Stop. Respect the account's policy. |
| Unexpected startup or Inbox data, or identity mismatch | Keep the view empty. Investigate the relevant adapter stage using synthetic data. |

Record only the phase, date, browser version, known client build and
sanitized outcome.
Separate a missing executable or profile lock, unsupported redirect, denied
login, startup refusal, identity mismatch and request or response mismatch.
If the UI cannot distinguish a phase, record it as unknown. Never collect
screenshots of live mail, raw URLs, headers, profile files, cookies, HARs,
debug-pipe traffic, body text or identifiers. Do not supply custom headers.

### Browser check without an account

```bash
cargo test --locked -p outlook-web private_chrome_pipe_and_restart -- --ignored
cargo test --locked -p outlook-web browser_owns_the_request -- --ignored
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
cargo run --locked -- --demo-persistent
cargo run --locked --features desktop -- --demo-persistent
cargo run --locked --features desktop -- --demo-persistent interrupted
cargo run --locked --features desktop -- --demo-persistent offline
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
   status bar is the last completed folder refresh in UTC.

The following independent scenarios also accept `--demo-persistent`. Use
fresh state for the original failed reply. An offline persistent launch
without an existing snapshot must report missing mail.

```bash
cargo run --locked --features desktop -- --demo slow
cargo run --locked --features desktop -- --demo network
cargo run --locked --features desktop -- --demo offline
cargo run --locked --features desktop -- --demo interrupted
cargo run --locked --features desktop -- --demo expired
cargo run --locked --features desktop -- --demo unauthorized
cargo run --locked --features desktop -- --demo previews
cargo run --locked --features desktop -- --demo guarded
cargo run --locked --features desktop -- --demo denied
cargo run --locked --features desktop -- --demo partial
cargo run --locked --features desktop -- --demo switch
```

Switch folders during the slow refresh or press **Esc**. The previous
response must not change the new selection. Network exhaustion, interruption
and offline startup leave a readable snapshot. Expiry and denial clear the
view. Unauthorized simulates startup HTTP 401 before a snapshot is loaded.
Previews shows Inbox summaries and folder counts. Change selection, press
**Enter** and **F8** to simulate separate refusals. Press **F5** and check
that selection and the explanation remain visible. In guarded mode, start
with two summaries. **Enter** opens the selected thread. **F8** replaces
the page with six rows and enables navigation. Both scenarios leave the
stored All view unchanged after opening.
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
