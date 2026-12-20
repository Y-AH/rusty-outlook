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
sender, folder and UTC item delivery time. A metadata-only reply preserves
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
| Read-only mode | A user opens an unread conversation. | Issue no mailbox mutation or receipt. Preserve the unread state. |
| Remote content | HTML contains tracking images, scripts or styles. | Skip HTML, keep plain URLs inert and fetch nothing from the message. |

## Live reader boundary

Only the explicit desktop `--connect` mode creates a browser worker. Publish
the primary mailbox and signed-in address together after a successful first
page and identity check. Start with no selected live conversation. On the
guarded initial Inbox, clicking a row or navigating by keyboard displays
only its local preview. Enter on a selected row requests one conversation.
On an eligible preview, [F7](../adr/0008-one-inbox-message.md) requests
one Inbox message. Prefer its normalized plain text when available.
Show the result as a single message with no thread checkpoint, inferred
parents or other replies. The startup snapshot owns these references and
bodies in memory. A successful refresh replaces them with fresh references.
F8 replaces the initial page only after an independent Inbox read from
offset zero and an identity recheck. Each operation has [separate evidence](../adr/0007-independent-read-checks.md).
In the independent list, selection can request a thread. Coalesce repeated selections,
show unsupported or truncated content, and leave unread counts untouched.
Opening a different folder starts its first page on demand. Load more uses
the instance key when available or the server offset with the same stale-page rules as the demo.

A terminal session failure, sign-out or reconnect drops the in-memory mailbox. Ignore
replies from a superseded worker, including a pending Inbox. The
[reader model tests](../../crates/app/src/live.rs) exercise late results,
partial retry and unread preservation with synthetic data. Live effects
are still unverified.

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
Other cached threads stay in memory. Failed, unsupported or truncated threads cannot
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
