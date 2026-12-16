# Open questions and local decisions

These questions identify evidence needed for a decision. Close an item by
linking its test, observation or accepted ADR and updating the [tracker](tracker.md).

## Session and account

- Can the dedicated profile resume an authorized Outlook session after a
  restart and after expiry? Exercise interactive sign-in, refusal and sign-out
  on an approved test account.
- Which account and mailbox identifiers can safely separate cached data across
  account changes? Prove separation with two synthetic accounts first.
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
- SQLite and the sync model remain proposed in
  [ADR 0002](adr/0002-mailbox-cache-and-sync.md).
