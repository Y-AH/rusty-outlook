# Implementation plan

Build a daily-use desktop Outlook client for one primary mailbox, including
mailbox operations, composition and delivery, then calendar workflows.
The initial read milestone is complete. Prioritize normal launch, reliable
mail navigation and synchronization, scoped writes, then drafts and sending.
Follow [ADR 0011](adr/0011-desktop-mail.md) for launch and user controls.
The [tracker](tracker.md) owns progress. The [project context](context.md)
records the original investigation and [open questions](open-questions.md)
lists decisions that could change the plan.

## Architecture

| Area | Responsibility | Dependency boundary |
|---|---|---|
| `crates/app` | Launch, GPUI views, keyboard focus, selection and account status | Reads view models and issues user commands. |
| Embedded MCP | Account-bound reads, attachment downloads and Inbox events | Shares the serial worker. Has no mailbox write commands or Outlook credentials. |
| `crates/core` | Typed IDs, merge rules, provider-independent pages and thread outcomes | Pure domain logic. |
| Browser session | Interactive login, lifecycle, session expiry and sign-out | Owns a dedicated profile. Returns account and session state. |
| Outlook Web adapter | Folder, list, thread, item and calendar operations | Maps wire responses and per-item failures into domain values. |
| Store | SQLite migrations, mailbox isolation, checkpoints and optional search | Publishes committed snapshots. Never holds a transaction across a network request. |
| Renderer | Safe message display, link handling and inline attachments | Receives explicitly allowed content without session access. |

The [outlook-web crate](../crates/web/) owns the browser session
and wire adapter under [ADR 0004](adr/0004-chromium-read-session.md).
The app runs blocking reads on one worker and delivers typed updates to GPUI.
Both providers stage snapshots under [ADR 0005](adr/0005-reader-refresh.md).
[SQLite](../crates/store/) is enabled only for explicit synthetic persistence.

## Phase 0 — Investigation and foundation

1. Compare the reference client's browser lifecycle, synchronization and
   dependency graph with Outlook's own service operations.
2. Map each observed operation to its response shape and expected effects.
   Distinguish captured responses from code paths present in a bundle.
3. Trace remaining compose, attachment, search and notification paths using
   existing sources. Document when different builds disagree.
4. Define synthetic inputs for the [mailbox cases](contracts/mailbox.md).
   Keep the repository free of real messages and session material.

**Exit check.** The workspace runs offline, each first-release workflow has
evidence or a named gap, and the next live check has a specific question.
Missing write evidence can remain open while work on reading proceeds.

## Phase 1 — Browser session and initial connectivity

1. Prototype an isolated Chromium profile on Linux. Present the normal
   Microsoft sign-in when interaction is required. Keep the user's existing
   browser and Rusty Teams sessions independent.
2. Model signed out, awaiting interaction, connected, expired, offline and
   denied states. Keep policy denial distinct from a transient network error.
3. Establish which mailbox is active before displaying cached data. Attempt
   one authorized folder listing and one conversation page.
4. Classify calls by mailbox effect. Allow the small set of verified reads
   needed for the prototype. Exclude read receipts, read-state changes,
   automatic draft saves, sends and meeting responses.
5. Exercise session resume, expired sign-in, sign-out and a second launch.
   Verify that exit only closes browser processes owned by this app.

**Exit check.** On an authorized test account, sign in, list folders, open a
thread, restart and sign out without entering captured credentials or changing
mailbox state. Record any policy or browser limitation. If connectivity fails,
continue the offline model and UI against a synthetic provider.

## Phase 2 — Mail engine and local storage

1. Decode startup data and standalone folder refreshes. Keep parent links and
   names when count updates omit them. Present missing hierarchy data as
   incomplete until the next successful load.
2. Model a list view by mailbox, folder, filter and sort. Support indexed
   pages and condition-based continuation. Merge the overlapping boundary row,
   reject stalled cursors and discard stale results after a view switch.
3. Fetch a conversation on demand. Request missing items in bounded batches
   and handle each response independently. Preserve existing bodies and other
   omitted fields as described in the [mailbox contract](contracts/mailbox.md).
4. Prototype the [SQLite design](adr/0002-mailbox-cache-and-sync.md) with
   synthetic data. Test interruption, invalid checkpoints and migration from
   the preceding schema. Settle data retention before caching real mail.
5. Implement manual and bounded background refresh with
   backoff, cancellation and a visible last-successful-sync time.

**Exit check.** Replay overlapping pages and partial updates twice without
duplicates or lost bodies. Interrupt a refresh and reopen the previous consistent
snapshot offline. Switching mailboxes must never show another account's data.

## Phase 3 — Native desktop reader

1. Start the GPUI shell with a synthetic folder tree, virtualized conversation
   list and reading pane. Keep `--demo` usable without a browser.
2. Add selection, keyboard navigation, scrolling, folder badges, sender,
   subject, timestamp, preview, unread styling and attachment indicators.
3. Support empty, loading, offline, stale, signed-out and partial-error views.
   Preserve selection and scroll position when results arrive out of order.
4. Connect the views to the same core used by the synthetic provider. Check
   GNOME/Wayland resizing, scaling, light and dark themes, and bidirectional text.

**Exit check.** Navigate folders and threads by keyboard, switch folders
during a delayed refresh and reopen a cached thread offline. Verify layout with
synthetic screenshots and confirm no mailbox write occurs on selection.

## Phase 4 — Reading, attachments and local search

1. Provide a readable plain-text fallback. Evaluate isolated HTML rendering
   with scripts, forms, unsolicited navigation and remote resources disabled.
2. Separate quoted history from unique message content when available.
   Preserve an explicit fallback for preview-only and unsupported items.
3. Resolve inline resources on demand. Coalesce identical requests within the
   correct mailbox scope, bound memory and disk use, and handle missing data.
4. Offer user-initiated attachment downloads with safe filenames, a destination
   choice and explicit handling of conflicts, failures and cancellation.
5. Evaluate local full-text search over permitted cached fields. Explain the
   coverage of local results. Keep server search separate until verified.

**Reading check.** Complete the Phase 1–4 checks on Linux. Open a
multi-folder conversation, view a safe body, download a test attachment,
find cached mail and restart offline. Confirm that external images stay blocked
by default and that reading leaves the account unchanged.

## Phase 5 — Mailbox actions

Separate per-item and per-conversation actions. Start with explicit read/unread,
then flags and categories, followed by move, archive, delete and restore.
Check destination, selected scope and read-receipt behavior for each action.
Reconcile changed identifiers, folder counts and partial failures against the
server. Keep unavailable actions out of the interface.

**Exit check.** Verify each operation on disposable test items, including a
conflict and an interrupted request. Refresh and compare both source and
destination folders with Outlook Web.

## Phase 6 — Drafts, composition and delivery

Trace new mail, reply, reply all and forward independently. Implement draft
creation, update, reopen and discard before enabling delivery. Preserve the
reference item, recipients and attachment state. Handle pending uploads and
draft conflicts visibly. Require an explicit send action and reconcile unknown
outcomes before allowing a repeated delivery attempt.

**Exit check.** Test draft restoration and interrupted uploads offline.
On an approved test mailbox verify recipient selection, one intended delivery,
one Sent Items copy and no duplicate after an ambiguous response.

## Phase 7 — Calendar

Start with read-only day, week and month ranges. Handle time zones, all-day
events, recurrence exceptions and cancellations. Add reminders, then explicit
responses, creation and editing as separate actions. Show whether an action
will notify other people.

**Exit check.** Compare range boundaries, a recurring series and an exception
with Outlook Web. Verify any response or invitation separately with approved
test participants.

## Phase 8 — Desktop integration and packaging

Evaluate notification subscriptions against bounded polling. Reconcile after
sleep, reconnect and missed events. Add notification privacy controls, tray
behavior, single-instance launch and a Linux package. Evaluate AppImage first.
Measure startup, idle memory, cache growth and background network activity,
including the managed browser.

**Exit check.** Install and launch on a clean test desktop. Exercise offline
startup, suspend/resume, a second launch, sign-out and a version upgrade.
Record measurements and verify notification deduplication before release.

## Embedded MCP milestone

Follow [ADR 0021](adr/0021-embedded-mail-mcp.md) and the [MCP contract](contracts/mcp.md).

1. Verify discovery, an authenticated HTTP read and a synthetic push stream with OpenCode.
2. Exercise the Settings toggle, restart, account replacement, rotation, port conflict and shutdown.
3. Verify six tools against synthetic live and cached data, preserving UI selection and unread state.
4. Baseline an Inbox, add two replies to one thread and a new conversation. Expect three arrivals even from another view. Exclude read changes, old moves and repeats.
5. Check concurrent watches, cancellation, heartbeats, bounded recovery and explicit gaps.
   Verify replay across restart and reauthentication, including interrupted
   scans and equal-time replies. Only explicit disable should revoke a stream.
6. Drive a local OpenCode event automation that reads the synthetic message.
7. Run workspace verification and both demos. Record evidence and remaining live gaps in the tracker.
