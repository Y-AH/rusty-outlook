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

## Planned test cases

| Case | Input | Expected result |
|---|---|---|
| Partial folder refresh | A named folder later receives only a count. | Keep the name and parent, update the count. |
| Page overlap | `[A, B]` followed by `[B, C]` in the same view. | Show `A, B, C` once each. Stop if the cursor stops advancing. |
| Cross-folder thread | One thread has Inbox and Sent items. | Show both when reading the thread and retain the folder-specific list summaries. |
| Partial body | A message with a cached body receives a metadata-only update. | Preserve the body. Handle explicit removal separately. |
| Mixed batch | One item succeeds and another fails. | Keep the successful item and offer a retry for the failed item. |
| Stale view | A slow Inbox response arrives after moving to Sent. | Keep the active Sent view selected and its contents intact. |
| Restart | The process stops during a refresh. | Resume from the last committed checkpoint with matching data. |
| Read-only mode | A user opens an unread conversation. | Issue no mailbox mutation or receipt. Preserve the unread state. |
| Inline reuse | Two body references point to the same inline resource. | Share the fetch within the same mailbox and message context. |
| Untrusted body | HTML includes scripts, an external image and an inline image. | Block execution and remote loading. Resolve the known inline attachment locally. |
| Ambiguous send | The transport times out after a send starts. | Show an uncertain outcome and reconcile before any repeat attempt. |
