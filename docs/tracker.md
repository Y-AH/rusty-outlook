# Delivery tracker

Baseline on 2026-12-16. [The plan](plan.md) defines milestone acceptance.
Update the relevant row with the check, revision or dated observation that
supports a status change. Keep live verification separate from local tests.

## Normal application on 2026-12-20

`fb26522` enables GPUI by default, single-instance activation, per-user menu
installation and separate sign-in and background session paths. On GNOME
the no-flag launch with automatic navigation reached a verified primary
Inbox, independent list and conversation with text. The owner confirmed
success after interactive authentication. An earlier browser replacement
required sign-in again. Keeping the authenticated process fixed that handoff.
A later unsupported response stopped the first session. Offline review found
13 of 72 folder entries without unread counts. The sparse refresh test
covers this shape. After the correction a new normal launch reached the Inbox and a full thread, then logged verified folder counts and a completed automatic refresh.
Repeated automatic refreshes completed over ten minutes. The silent restart reached a login page. Prompt-free restart remains open.

Checked a second launch and clean child exit. In isolated Xwayland, inspected
light and narrow dark layouts, mixed-direction text, automatic Archive paging
through journal 100 and selection after refresh. Checked Ctrl+F search, result activation, folder destination picker and message actions on synthetic data in wide light and 680-pixel dark layouts. Accessibility bus unavailable.

A subsequent no-flag launch at `32f793e` needed Microsoft sign-in, then
verified the independent Inbox, conversation, text, item body, counts and
automatic refresh. Both the installed executable and GNOME desktop entry
forwarded a second launch. Physical focus remains compositor-dependent.
No live writes or sends were performed. A trace of the isolated desktop
demo at that revision showed no IPv4 or IPv6 socket or browser launch.

## Mail workflow checks on 2026-12-20

Live testing paused. One approved self-addressed submission through the
service adapter produced one Sent Items copy and one received message.
No sensitivity label was supplied by the adapter. The effective label was
not checked. Native submission is now blocked under ADR 0015. A reply
remains unsent after unexpected attachment entries. No second submission.

- Verified server draft creation by inspecting Drafts after ambiguous
  readback. Updated and reopened the same draft. Verified upload,
  removal and reattachment of a small synthetic file. The JSON download
  request returned HTTP 400. The replacement GET needs live verification.
- Verified individual and conversation read and unread on the disposable
  message, including folder-count direction. Bulk, auto-read, moves,
  restore, discard, partial failures and reply delivery remain unverified.
- Normal baseline launch reached live mail after interactive sign-in.
  The managed profile survived clean exit. Both headless and minimized
  regular Chromium reached login after restart. Rusty Teams can extend
  a session cookie, which Outlook deliberately avoids. No cause established.
- The final checks used offline fixtures. Inspected light and narrow dark
  layouts and reply editing in an isolated display. A demo trace showed
  no Internet sockets or child launches. The service checks above used a
  temporary verification program outside the checkout, separate from GPUI.

## Current work

| ID | Work | Status | Evidence or next check |
|---|---|---|---|
| F01 | Rust workspace and offline launch | Tested offline | [App entry point](../crates/app/src/main.rs) and [demo procedure](operations/runbook.md#check-the-offline-demo). |
| F02 | Selected-folder unread rule | Tested offline | [Two unit tests](../crates/core/src/lib.rs) cover messages unread in this folder and elsewhere. |
| R01 | Reference client review and capture inventory | Reviewed | [Investigation context](context.md) records dates, revisions and limitations. |
| R02 | Mail and calendar operation map | Partial | [Operation matrix](contracts/outlook-web.md) identifies remaining gaps. |
| R03 | Static analysis of unconfirmed workflows | Partial | Follow the [capture plan](research/capture-plan.md) for send, upload, search and notifications. |
| R04 | Synthetic page and thread fixtures | Tested offline | [Page replay and isolation](../crates/core/tests/mailbox.rs), [partial bodies and mixed batches](../crates/core/tests/thread.rs) and the [synthetic provider](../crates/app/src/demo.rs). |
| R05 | Account and cache policy | Open | Resolve [session and persistence questions](open-questions.md) before storing real mailbox data. |
| D01 | Native read-only demo | Tested offline | On 2026-12-16 the [GPUI reader](../crates/app/src/desktop.rs) launched under headless Mutter on Wayland. Checked keyboard navigation, scrolling, resize, retry and empty folders in a nested X11 display. |
| D02 | Remote content blocked by default | Tested offline | On 2026-12-16 the gallery fixture showed a plain preview. The [desktop trace](operations/runbook.md#check-the-desktop-reader) showed no IPv4 or IPv6 sockets in the demo process. See [ADR 0003](adr/0003-remote-content.md). |
| C01 | Dedicated Chromium profile and process | Tested locally | `025e66c`, `69efa6f` and `69f787f`. Private pipe, ownership, directory replacement, interrupted targets, restart and local removal have offline checks. |
| C02 | Interactive sign-in | Connected live | [2026-12-20 check](#connection-check-on-2026-12-20) at `0f992f4`. The managed browser session reached the read-only reader. |
| C03 | Primary mailbox and read operations | Verified live | Startup, independent Inbox, folder counts, conversation and text confirmed on 2026-12-20. |
| C04 | Native provider and session lifecycle | Restart reached previews | At `3602f00` the same managed profile reached the verified Inbox again. Prompt-free resume, expiry and sign-out remain pending. |
| S01 | Synthetic persistence | Tested offline | `7f62745` and `d658ca4`. [Store tests](../crates/store/src/tests.rs) cover migrations from v1, v2 and v3, rollback, invalid checkpoints, replay, body representations and isolation. |
| D03 | Reader navigation and recovery | Tested offline | `42c93ab` and `eff8873`. Both continuation styles, restart, responsive layouts, themes, Arabic and English, selection and scroll retention exercised under nested Xwayland. |
| C05 | Independent read checks from the initial Inbox | Thread verified live | [ADR 0010](adr/0010-browser-application-authorization.md) reuses the verified browser startup POST's own application authorization. A live run logged `Conversation read verified` and `Plain text body received`; the All Inbox check and earlier HTTP 401 evidence remain below. |
| C06 | One identified Inbox message | Item body path verified live | A live thread read after [ADR 0010](adr/0010-browser-application-authorization.md) retrieved plain text. The automatic single-item fallback still needs live confirmation. |
| D04 | Reply context and expanded text | Tested offline | [Reading pane](../crates/app/src/desktop/reading.rs) and [reader checks](operations/runbook.md#check-the-desktop-reader). |
| D05 | Multiline Inbox previews | Tested offline | Reproduced vertically clipped subjects with synthetic CRLF text. Inspected corrected rows, wrapping subjects and selection on resize across 680–2560 px, light and dark themes and Arabic text. |
| N01 | Native Rust HTTP transport and keyring credential vault | Verified live (reads & cold restart) ([ADR 0016](adr/0016-native-rust-http-and-token-vault.md)) | On 2026-12-21 at `4ade317`, interactive PKCE sign-in closed Chromium cleanly, saved encrypted `session.vault` (`0600`) keyed in Linux Secret Service, and verified `Independent Inbox read`, `Conversation read verified`, `Item body read verified`, `Plain text body received`, and browserless cold restart from the vault. Cached vault key in memory and skipped minor `Set-Cookie` expiry rewrites to avoid per-request Secret Service calls. 24h+ silent renewal and live writes from Rust remain to verify. |
| N02 | Sensitivity-label policy and compliant native send | Implemented and tested offline ([ADR 0017](adr/0017-sensitivity-labels-and-compliant-send.md)) | Loads `/compliancepolicy/api/v1.0/user/label`, surfaces selectable unencrypted email labels in the compose pane, fails closed on missing mandatory or RMS-protected labels, and attaches the three MSIP extended properties on `UpdateItem(SendAndSaveCopy)`. Live self-addressed send check pending. |
| N03 | Protected encrypted offline mailbox cache | Implemented and tested offline ([ADR 0018](adr/0018-protected-mailbox-cache.md)) | `ProtectedCache` in `crates/store/src/protected.rs` encrypts bounded live snapshots with ChaCha20-Poly1305 (`0600`) keyed in Linux Secret Service, serves read-only offline fallback when `Error::Offline` occurs on launch, and wipes on sign-out or session revocation. |
| N04 | Flags, categories, attachments on `attachments.office.net`, and calendar | Implemented and tested offline | `GetFileAttachment` routed to `attachments.office.net` (25 MiB download / 10 MiB upload); conversation flagging (`ApplyConversationAction` `Flag`), category display, quick Archive/Delete, and native Calendar (`GetCalendarFoldersV2`, `GetCalendarView`, `RespondToCalendarEvent`, `CreateCalendarEvent` with `SendToNone`) implemented and tested offline. Live verification pending. |
| N05 | SQLCipher cache with a separate keyring key | Implemented and tested with synthetic data | [ADR 0020](adr/0020-sqlcipher-mailbox-cache.md). Store tests cover legacy transition, rollback journal, missing or wrong keys and tamper rejection. A separate-process smoke test reopened the database and removed the file and key using disposable Linux Secret Service. Work-account offline startup remains unverified. |
| U01 | Offline work-mail showcase and reading cards | Implemented and tested offline | Xvfb review at wide light and 680-pixel dark sizes. Confirmed the unwrapped link review, folded sections, invitation card and accepted demo RSVP. The interactive `strace` run observed no IPv4/IPv6 sockets or additional executable launch. Live rich bodies and meeting item types remain open. |

## Single-message and display checks on 2026-12-20

**Live.** At `012b6a4` the managed reader reconnected in startup preview
mode. It reported conversation and item reads unavailable, then a successful
automatic mailbox identity check. No complete live body was verified.
The [four-capture comparison](contracts/outlook-web.md#comparison-with-successful-outlook-web-reads)
ties the successful December reads to Outlook's data worker. The reader
and its Chromium child subsequently exited. The managed profile was retained.

**Additional protocol evidence.** A separate [Firefox export](contracts/outlook-web.md#firefox-comparison-on-2026-12-20)
recorded both Authorization and Cookie header names on all five successful
thread and 17 item requests. The captured bodies were HTML. Authorization
and plain-text delivery for the native client remain unresolved.

**Offline.**
After the live thread refusal at `3602f00`, fixed clipped list text in
`c6eadc3` and added an explicit independent item read. In synthetic GPUI
checks the button and F7 opened just the Inbox message. Enter separately
opened the three-message conversation. Refusal retained previews. F5
discarded the standalone text on page replacement. Checked cancellation,
offline restart through Archive journal 100, Arabic rendering, the simulated
startup refusal and both compact and wide layouts. SQLite quick and
foreign key checks passed.

Formatting, diff checks, both Clippy runs, 66 default tests and 79 desktop
tests passed. Both disposable Chromium tests passed separately. Network
traces of the terminal and seven desktop demo runs showed no IPv4 or IPv6
sockets or further program launches by the demo. The nested accessibility
bus remained unavailable.

## Independent reads and offline verification on 2026-12-20

At `c4611cc` reproduced the previous 44 default and 51 desktop test passes.
The running reader and its Chromium child predated the rebuilt executable.
Left them running. No new live access or authenticated restart was tested.

- `39e6201` and `e58a58c` cover sparse thread updates, rejected sync state,
  protected content, truncated excerpts, single-item repair and body evidence.
- `ef3db08` separates list, thread, item and count results. The synthetic
  guarded demo opened a conversation before the All Inbox. Refusal retained
  previews. Fixtures reject changed identity and expired access.
- `a6c34a3` covers pipe timeout, browser loss and replaced profile parents.
  `7e68f8e` covers shared snapshots with 5,000 rows and selection pushed
  across a page boundary. `51ae30f` adds local text expansion, parent sender,
  item delivery times and the synthetic-only v4 migration.

At `e58a58c`, diff and formatting checks, both warning-denying Clippy runs,
61 default and 71 desktop tests passed. Both installed Chrome 158.0.8127.88
tests passed separately with temporary profiles. They covered protected
text exclusion, cancellation during a pending command, restart, startup
response isolation and refused requests. The browser tests use synthetic
replies and loopback. They cannot establish service authorization.

Ran the terminal and desktop demos in isolated state. Inspected synthetic
GPUI screenshots under headless Mutter and Xwayland, including narrow and
dark layouts, Arabic and English, quoted history, cross-folder messages,
preview fallback, refusal, retry, cancellation and stale mail. The nested
accessibility bus could not start. Screen-reader behavior is unverified.
Traces of the terminal demo and ten desktop scenarios showed no IPv4 or
IPv6 sockets or additional program launches by the demo. This covers
the demo processes only.

Two repaired messages survived an interrupted refresh and offline restart.
Resumed Archive at 80 rows, loaded through journal 100, refreshed and
reopened offline. SQLite contained 101 distinct Archive rows. Its quick
check passed and the foreign key check found no violations.

## Connection check on 2026-12-20

**Successful retest.** At `0f992f4` on Linux with Chrome 158.0.8127.88, the
managed reader reported `Connected · Read only` after validating the primary
identity, hierarchy and Inbox page. The owner reported the expected account
and Inbox after refresh. The reader and browser remained running for over
five minutes without a reported failure. The live Outlook build was unknown.

The native **Folder counts** heading matched the synthetic preview reader
in a local screen check. At this revision the [sidebar](../crates/app/src/desktop.rs)
uses that heading only for the [bundled Inbox page](adr/0006-browser-inbox-previews.md).
The connected status alone cannot confirm completion of the automatic
identity check. See the [protocol evidence](contracts/outlook-web.md#startup-authorization).

Subsequent builds report the read path, manual refresh completion and the
first successful automatic check separately. Both demo modes were inspected
using synthetic screenshots. The updated checks passed 44 default and 51
desktop tests, both Clippy configurations and both installed-Chrome tests.

**Earlier failures.** The inert request reported HTTP 401 after handoff.
A subsequent attempt used [ADR 0006](adr/0006-browser-inbox-previews.md). Its
first request validator stopped before dispatch. It required two saved
settings and 25 rows. The revised validator handles missing settings and
window-dependent counts. The specific rejected field remains unknown.

Offline, formatting, both Clippy configurations, 44 default and 50 desktop
workspace tests passed. The separate installed-Chrome check passed with
the synthetic bootstrap, blocked startup POST, inert page, 401, successful
reads, restart and cleanup. The terminal and GPUI demos ran. In nested
Xwayland, inspected the simulated 401 screen, clicked **Retry demo** and
verified the synthetic Inbox reopened. The trace showed no IPv4 or IPv6
sockets or child launches by that demo. A second installed-browser test
used loopback with fresh and saved settings. The adapter parsed the startup
rows while the page script saw a rejected fetch. The same test checked a
redirect, HTTP 401 and HTTP 403. In the GPUI preview demo, selection
survived refresh and the trace showed no IPv4 or IPv6 sockets or child
launches. Synthetic storage migration, interruption, restart and account
isolation passed separately.

## Offline verification on 2026-12-16

At `69f787f`, diff checks, formatting, both warning-denying Clippy runs,
37 default and 42 desktop workspace tests passed. The optional installed
Chrome 158.0.8127.88 test passed separately. It used two temporary-profile
launches, intercepted navigation, synthetic replies for all five reads,
an unexpected extra target and cleanup. A nested session had previously
triggered a desktop keyring prompt. The disposable test now avoids that
dependency and disables host resolution. No live session was started.

The terminal and desktop launch commands ran. A native Wayland launch
submitted frames to headless Mutter 51.1. Inspected synthetic screenshots
on nested Xwayland, including narrow dark and wide light layouts, mixed
Arabic and English, preview-only HTML, a slow refresh cancelled by changing
folders, simulated errors and retry. The terminal demo and twelve desktop
scenario traces showed no IPv4 or IPv6 sockets. The desktop traces showed
no additional program launches. This evidence covers the demo processes
only. It cannot establish the browser's or service's effects.

After repairing a partial reply, both messages survived offline restart.
The other demo account displayed its own thread despite matching IDs. A
second process could not clear an open demo. Archive restarted at 80 rows
with a condition checkpoint, continued to 101 unique rows and reopened
offline with 101. A SQL abort during body insertion restored the previous
snapshot and offset. See the [runbook](operations/runbook.md#exercise-synthetic-storage).

## Milestones

| Phase | Status | Next evidence required |
|---|---|---|
| 0. Foundation | In progress | Complete remaining static review and list any narrowly scoped live checks. |
| 1. Connectivity | Connected | Verify prompt-free restart, expiry, denial and local sign-out. |
| 2. Sync and storage | Synthetic checks passed | Live thread retention and eviction tested offline under ADR 0014. Verify invalidation and protection before offline storage. |
| 3. Native reader | Live Inbox displayed | Physical GNOME scaling, accessibility and full thread display remain to be checked. |
| 4. Reading and attachments | In progress | Text extraction, lists, tables, local search and HTTPS link recognition tested offline. Verify link opening, inline resources and downloads. |
| Initial live reading | Complete | Continue daily-use work under ADR 0011. |
| 5. Mailbox actions | Read state verified live | Item, folder-scoped thread and bulk read status, partial result handling, receipt suppression, conversation move to Archive, Deleted Items, Inbox or another folder, stale target rejection and no replay. Remaining live checks are paused. |
| 6. Compose | Drafts verified live, submission blocked | [Session draft](contracts/mailbox.md#compose-a-session-draft), explicit recipient fields, reply history, plain-text lists and local suggestions. Checked keyboard entry, resume, reply, close prompt and narrow layout in isolated GPUI. The service tests cover version conflicts, recipient validation, one submission and read-only reconciliation. See the mail workflow checks above. |
| 7. Calendar | Planned | Verify range reads, recurring events and authorized responses separately. |
| 8. Desktop and packaging | Per-user installer | Measure a clean install, restart, resource use and notifications. |

## Next verification

Verify background refresh, folder changes, expiry and restart with the
account owner. Use only approved disposable messages for mutations.

## Embedded MCP goal — 2026-12-27

The [seven milestones](plan.md#embedded-mcp-milestone) passed local synthetic
verification in the working tree based on `7313093`. See the
[contract](contracts/mcp.md) and [reproduction steps](operations/mcp.md).

| Check | Evidence |
|---|---|
| Desktop lifecycle | In isolated X11, confirmed off by default, loopback binding, occupied port handling, copy controls, rotation, disable, demo identity switch and shutdown. The old token returned 401. A disposable Secret Service verified restoration, pause, re-enable, rotation, identity mismatch and deletion. |
| Tools | OpenCode 2.6.7 discovered and called all six tools against synthetic mail. Worker tests covered overlap, limited reads, cached results, invalid IDs and preservation of selection and unread state. |
| Inbox | With Archive selected, the watcher test observed exactly two replies to one thread and one item in another. Old deliveries, read changes and repeats produced no extra events. Adapter fixtures covered unsupported and protected items, other folders, incomplete data and identity checks. |
| Transport | Local tests covered authentication, header validation, request limits, concurrent subscriptions, heartbeats, cancellation, revocation, resume, expiry and gaps. |
| Automation | Two isolated OpenCode event automations each fired once, including one with Archive selected. Each used the event item ID to call `mail_read` and verified the demo reply. A local scripted model supplied Code Mode calls. The client, MCP server and automation engine ran normally. |
| Workspace | Diff and formatting checks, both Clippy configurations, 145 workspace tests and both demos passed. The two ignored tests passed separately with disposable Chromium and Secret Service environments. |

Live delivery, actual service fields and throttling, suspend and resume,
and a desktop restart with a real mailbox remain unverified. No live mail,
installed client configuration, deployment or release was involved.

## MCP attachment downloads — 2026-12-27

Implemented [explicit local saves](contracts/mcp.md#attachment-downloads)
in the working tree based on `9f6eff4`. An isolated desktop demo served
seven tools over authenticated HTTP. Two requests saved separate copies
of the same file. A client-supplied path failed and the item remained unread.
OpenCode 2.6.7 ran the [documented example](operations/mcp.md#download-an-attachment)
using a local scripted model. All three files had the expected 48 bytes,
0600 permissions and separate 0700 directories.

Worker and adapter tests checked cancellation, offline or limited access,
item and attachment mismatches, protection, size, folder changes and
identity replacement. All 148 workspace tests passed. Both ignored tests
passed separately in disposable environments. Formatting, both Clippy
configurations and both demos passed. Live Outlook downloads and actual
mailbox policies remain unverified.

## MCP event recovery — 2026-12-28

Implemented [restart recovery](contracts/mcp.md#restart-and-recovery) in
the working tree based on `9f6eff4`. Two isolated OpenCode 2.6.7 automations
remained active across separate synthetic server processes. One exercised
listener shutdown and the other the worker disconnect used on expiry.
A temporary test harness passed an overlapping synthetic Inbox page to
the restored watcher before reconnect. Each automation replayed the new
reply, called `mail_read` and verified the message once.

Tests covered a silent first watch, interrupted pages, simultaneous
replies, unchanged event IDs, age and count limits, partial scans, failed
writes and explicit disable. A disposable Secret Service verified that
upgrading existing consent preserves the bearer and that disable, rotation,
identity change and sign-out discard recovery state. Storage tests covered
cache purge, private modes, tampering and a different key.

Both Clippy configurations, formatting, 153 workspace tests and the two
demos passed. The ignored Chromium and Secret Service tests passed in
isolation. Live Outlook expiry, actual offline deliveries and recovery
with a real mailbox remain unverified.

## Earlier token renewal — 2026-12-29

The [December 21 observation](contracts/outlook-web.md#oauth2-pkce-and-token-lifecycle-on-2026-12-21)
shows access outliving the refresh grant. On December 29, a read-only
comparison of saved deadlines showed access expiring first. While the
previously installed build continued running, the access deadline moved
forward and the remaining refresh window kept shrinking. Both orders
need coverage. These observations do not establish why a previous
sign-in prompt appeared.

Implemented [renewal based on both deadlines](contracts/outlook-web.md#native-token-renewal)
in the working tree based on `9f6eff4`. Local OAuth and HTTP tests cover
access first, refresh first, unchanged and shortened refresh windows,
a missing lifetime, old vaults, backoff, denial and silent reauthorization.
An idle identity check against a local service rotated the pair and saved
the schedule in an encrypted test vault. Reloading it avoided a duplicate
request. Forced read renewal and the single-attempt write check passed.

Formatting, both Clippy configurations, 157 workspace tests, both demos
and the separately isolated Chromium and Secret Service tests passed.
The updated schedule and silent renewal beyond the original grant still
need live verification.

## Explicit sign-in and HTTP 440 — 2026-12-31

Reviewed the [interactive sign-in path](contracts/outlook-web.md#native-token-renewal).
Explicit sign-in starts browser authorization directly. Normal startup
still checks the vault. In a disposable copy of the HTTP fixtures, replacing
401 with 440 verified forced renewal and one retry for a read, and a single
attempt for a write. No live sign-in or mailbox operation was requested.
