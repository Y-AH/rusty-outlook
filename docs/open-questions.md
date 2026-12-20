# Open questions and local decisions

These questions identify evidence needed for a decision. Close an item by
linking its test, observation or accepted ADR and updating the [tracker](tracker.md).

## Session and account

- Can the dedicated profile resume an authorized Outlook session after a
  restart and after expiry? Exercise interactive sign-in, refusal and sign-out
  on an approved test account.
- Which independent reads can the browser authorize? The
  [verified Inbox](tracker.md#connection-check-on-2026-12-20) used the
  [bundled page](adr/0006-browser-inbox-previews.md). Independent
  [thread and item reads](contracts/outlook-web.md#comparison-with-successful-outlook-web-reads)
  returned HTTP 401 with the original identity still verified. Check each remaining
  [independent read](adr/0007-independent-read-checks.md) separately on a
  controlled account. A possible alternative is
  [delegated Microsoft Graph access](https://learn.microsoft.com/en-us/graph/auth-v2-user)
  with [Mail.Read](https://learn.microsoft.com/en-us/graph/permissions-reference#mailread).
  This requires an approved app registration, consent and review of ADR 0001.
  It would use a different mail adapter. No such integration is enabled.
- Do the directory and mailbox GUIDs in the [adapter](contracts/outlook-web.md)
  remain stable for cache purposes? Synthetic account and mailbox changes
  already invalidate the in-memory view. Aliases and delegated logons remain
  outside the supported primary-mailbox case.
- Does the managed web session itself update read state, receipts or settings?
  Compare the mailbox before and after a controlled read-only session.

## Persistence and content

- Which metadata, bodies, attachments and search terms may persist locally?
  Decide storage protection, retention, offline access and sign-out cleanup
  before enabling real mailbox storage.
- Which HTML renderer supports safe isolation, mixed-direction text, tables,
  inline content and accessible selection on Linux? Compare synthetic messages
  with scripts, remote resources and broken markup.
- Can a partial response distinguish an omitted field from explicit removal?
  Confirm for each body representation and deletion signal.

## Server behavior

- How do list cursors and thread checkpoints expire? Verify recovery without
  losing rows or advancing a failed checkpoint.
- Which search and notification branches are actually used for the target
  account? The [capture plan](research/capture-plan.md) names the missing evidence.
- How should the client reconcile a draft or send after an uncertain response?
  Establish an observable result before considering automatic retry.

## Local decisions

- The first delivery targets one primary mailbox and read-only mail on Linux.
- Sign-in must work without a new Entra application registration. See
  [ADR 0001](adr/0001-native-client-and-browser-session.md).
- Synthetic SQLite snapshots are accepted in
  [ADR 0002](adr/0002-mailbox-cache-and-sync.md).
