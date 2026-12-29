# Mailbox behavior

Use small synthetic examples to define expected behavior. The
[tracker](../tracker.md) records which examples have tests.

## Implemented folder rule

[UnreadCounts](../../crates/core/src/lib.rs) determines whether to highlight
a conversation row using the selected folder's unread count.

| In folder | Global | Expected row |
|---:|---:|---|
| 0 | 2 | Read |
| 1 | 3 | Unread |

The first case occurred in the December capture. The counts here are synthetic.
An entire folder's badge is a separate value from an individual row.

## In-memory reader

Each list row reserves one line each for sender, subject and preview.
Collapse whitespace for these lines and ellipsize horizontal overflow.
In the reading pane, wrap the subject and preserve preview paragraphs.
The server may provide only part of a message even when every line fits.

The [mailbox](../../crates/core/src/mailbox.rs) keeps one unfiltered list per
folder in provider order. Each request belongs to an account, mailbox, folder,
selection generation and page position. Switching away and back invalidates
the previous request. A repeated row replaces its summary in place. Keep the
last page's rows and stop on a repeated instance key or a non-increasing offset.

[Thread updates](../../crates/core/src/thread.rs) are keyed by item ID within
a conversation. When supplied, Internet message IDs link conversation nodes
to parents. Each node can reference several distinct mailbox item IDs.
An omitted body, a supplied value and a removal are distinct
for each representation. The wire signals for removal remain an
[open question](../open-questions.md). Read the unique plain text first, then
normalized plain text, then a labeled preview. Otherwise report unavailable
text. When the normalized plain text differs, H toggles that local version
and the unique text, without requesting anything. Show an available parent
sender, folder and local item delivery time. A metadata-only reply preserves
the prior time. Order messages newest first when all have times. Otherwise
retain their merge order. [Remote content is blocked](../adr/0003-remote-content.md).

The [page tests](../../crates/core/tests/mailbox.rs),
[item tests](../../crates/core/tests/thread.rs) and
[demo tests](../../crates/app/src/demo.rs) cover these cases offline.

| Case | Input | Expected result |
|---|---|---|
| Partial folder refresh | A named folder later receives only a count. | Keep the name and parent, update the count. |
| Page overlap | `[A, B]` followed by `[B, C]` in the same view. | Show `A, B, C` once each. Stop if the cursor stops advancing. |
| Cross-folder thread | One thread has Inbox and Sent items. | Show both when reading the thread and retain the folder-specific list summaries. |
| Partial body | A message with a cached body receives a metadata-only update. | Preserve the body. Handle explicit removal separately. |
| Mixed batch | One item succeeds and another fails. | Keep the successful item and offer a retry for the failed item. |
| Stale view | A slow Inbox response arrives after moving to Sent. | Keep the active Sent view selected and its contents intact. |
| Default opening behavior | A user opens an unread conversation. | Issue no mailbox mutation or receipt. Preserve the unread state. |
| Remote content | HTML contains tracking images, scripts or styles. | Extract inert text, require confirmation for visible HTTPS links and fetch nothing on display. |

## Primary mailbox

A normal launch starts the managed browser worker. Demo launches never
create one. Publish the address, named hierarchy and startup rows only after
verifying the primary mailbox. Automatically load All from offset zero.
Keep startup and All cursors separate. On refusal retain verified previews.
Select a row to request its conversation. When conversation access is refused,
an unambiguous startup item can supply a separately verified fallback.

Opening a folder loads its first page. Near the list end, prefetch another
page only while idle. Pause automatic paging on error. Refresh the active
view and selected conversation every 90 seconds while idle. Retain selection
by conversation ID and keep scroll handles per folder. Treat missing folder
counts as unknown and preserve counts from the named hierarchy.
An unsupported optional response cannot replace good data. Verify identity
again before retaining the last snapshot.

A terminal session failure, sign-out or reconnect drops the in-memory mailbox. Ignore
replies from a superseded worker, including a pending Inbox. The
[reader model tests](../../crates/app/src/live.rs) exercise late results,
partial retry and unread preservation with synthetic data. Live effects
are still unverified.

## Search and panes

Ctrl+F filters the current folder's loaded conversations by sender, subject,
preview, cached message text and attachment names. Queries stay in memory
and never trigger a service search. Enter opens a result and Escape restores
the old list. Drag either vertical divider in wide layouts and double-click
it to restore the default width. Lists and table cells retain structural
separators when converting HTML to inert text.

## Read state and message details

Message actions target one eligible non-draft message in the active folder.
Conversation actions affect that conversation in the active folder. Use
Ctrl+Q for read and Ctrl+U for unread. Ctrl+click builds a selection of up
to 50 distinct conversations in this folder. Changing folders, starting a
search or pressing Escape clears it. Invalidate affected threads on bulk
changes and verify every selected row against the refreshed folder.
Account can opt in to marking the
first displayed message on opening a thread, for this session only. Require
complete readable text and a known unread message in this folder. A preview,
background refresh or missing flag never triggers a write. Suppress receipts.
Rebuild the active prefix, counts and selected thread after a change.
Check the returned item state or folder-local summary before reporting success.

When supplied, show sender address, To, Cc and attachment names, sizes and
inline status. Retain them across partial updates in memory. Only an
explicit request for a file with a mailbox attachment ID can request
bytes. Check membership in the fresh item first. Desktop **Save as…**
uses a native picker. [MCP downloads](mcp.md#attachment-downloads) use
a private directory in Downloads. Never replace or automatically open a file.

## Read-only clients

[MCP reads](mcp.md) use the serial mailbox worker. Client pagination is
independent of the selected folder and conversation. Reading an item,
searching or resolving an arrival cannot trigger automatic marking or a
receipt. A flagged protected row or item reference suppresses the row
preview before it reaches the reader and search. Watch the distinguished
Inbox by item ID and delivery time, including replies in a known thread.

## Move a conversation

Only the selected folder's copies participate. Offer named regular mail
folders, Inbox, Archive and Deleted Items as destinations. Recheck source,
target, role and names before dispatch. Confirm the move in the native UI.
Deleting moves mail to Deleted Items. Restore offers Inbox or another
selected destination. There is no inference of the previous parent.
Discard the cached thread and destination cursor on dispatch. Rebuild
the source prefix, named counts and first destination page. An ambiguous
outcome or a missing destination row is never grounds for replay.
If reconciliation fails, show that the change is unconfirmed, invalidate
obsolete item and destination checkpoints and keep the last source list
until a new server response settles the view.

## Synthetic persistence and synchronization

The worker stages the requested folder, page and optional selected thread on
a private candidate. A monotonically increasing request serial invalidates
queued work and late replies. A new worker also changes the session generation.
Folder switches cancel pending work. Escape cancels publication and retries.
Closing a worker interrupts the Chromium pipe. A running browser call may
finish before the next command. Only transient reads are retried, up to two
times after 250 and 500 ms. A first HTTP 401 on an unverified optional read
disables that operation and requires a successful identity recheck. Explicit
denial, loss of verified access, expiry or failed identity check clears the
live view. A temporary offline
read keeps the previous view marked stale until the next identity check.
Manual refresh rebuilds the loaded prefix in at most eight pages and
refreshes an already opened conversation if still present. Selection follows
the conversation ID. Look up to one extra page within the eight-page cap
if new arrivals push it past the previous prefix. A shifted boundary during
refresh leaves the previous snapshot available for another F5. A saved
offset of zero beside populated rows means the view needs a fresh first page. Rows outside the replacement prefix need paging again.
Other live threads follow the [session retention policy](../adr/0014-live-content-retention.md). Failed, unsupported or truncated threads cannot
advance their sync state. Discard a rejected checkpoint even if its one
replacement read is partial. A metadata-only item reply keeps the preview
and leaves a retry available. Enter repairs one failed ID without replacing
the thread checkpoint or sibling warnings. Whitespace-only bodies and HTML
do not satisfy a missing text read. Rate limiting requires a later manual retry.
The [worker decision](../adr/0005-reader-refresh.md) records the tradeoffs.

The [store](../../crates/store/src/lib.rs) persists only synthetic snapshots.
A database error leaves the previous snapshot intact. Reopen in offline mode
without generating mail. The [restart tests](../../crates/store/src/tests.rs)
cover migration, cursor history, mixed bodies, scope isolation, logical removal
and aborted commits. [ADR 0002](../adr/0002-mailbox-cache-and-sync.md)
limits this design to synthetic mail.

## Remaining cases

| Case | Input | Expected result |
|---|---|---|
| Inline reuse | Two body references point to the same inline resource. | Share the fetch within the same mailbox and message context. |
| Untrusted body | HTML includes scripts, an external image and an inline image. | Block execution and remote loading. Resolve the known inline attachment locally. |
| Ambiguous send | The transport times out after a send starts. | Show an uncertain outcome and reconcile before any repeat attempt. |

## Compose a session draft

Keep one working draft in the connected session. Ctrl+N starts or resumes
it. Ctrl+R, Ctrl+Shift+R and Ctrl+Shift+F prepare a reply, reply all or
forward for the first displayed message. The action under a message targets
that specific item. Require readable body text. Keep the source item ID,
normalize the subject to one line and quote the available history as text.
Never select original files for upload. Show inherited server files for review.

Use explicit address fields only. Prefer ReplyTo when present. Reply all adds
original To and Cc addresses. Exclude the primary address and duplicates.
Never derive an address from a display name or infer a Bcc recipient.
Forward starts without recipients. Suggestions use addresses from loaded
messages. Review all fields, especially aliases and missing addresses.

Tab and Shift+Tab change fields. In offline demos Escape hides the draft. Edits and selected
paths remain in memory until discard or session end. App-initiated close
asks before discarding. Session loss or process exit can lose the draft.
A late picker result cannot populate another draft. In the demo, selecting files keeps only local paths.

### Mailbox-backed editor

In a verified live mailbox with independent list access and a distinguished
Drafts folder, editing schedules a save after 1.5 seconds of inactivity.
Ctrl+S saves immediately. Accept only complete, distinct SMTP addresses.
Editing during a save retains the newer text. Closing a saved editor leaves
the draft in Drafts. Edit draft opens that specific message with a fresh
change key. Attach queues files for upload to that draft. Verify the
updated list after each upload or removal. Failure blocks pending files
from submission. Cancelling stops queued work and prevents publication
of a pending download. An upload already dispatched can finish and require
explicit removal. A pending or uncertain delivery cannot be resubmitted.
Check Sent Items only reads. The live session refuses native sending until
label policy is supported. Finish labeling and delivery in Outlook.
