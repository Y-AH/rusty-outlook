# Open questions and local decisions

These questions identify evidence needed for a decision. Close an item by
linking its test, observation or accepted ADR and updating the [tracker](tracker.md).

## Session and account

- Can the native Rust transport ([ADR 0016](adr/0016-native-rust-http-and-token-vault.md))
  resume across restarts using the keyring-encrypted vault within 24 hours via
  `grant_type=refresh_token` and past 24 hours via silent `authorize?prompt=none`
  using `ESTSAUTHPERSISTENT`? Exercise interactive sign-in, cold restart,
  refresh, refusal and sign-out on an approved test account.
- Normal launch verified the [independent Inbox, conversations and folder
  counts](tracker.md#normal-application-on-2026-12-20). Confirm live
  continuation, automatic single-item fallback and other folder views.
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

- What sensitivity label, inheritance, justification and protection rules
  apply to the verified mailbox? Native delivery needs a supported policy
  source, label selection, enforcement and effective label verification.
  See [ADR 0015](adr/0015-mailbox-composition.md).

- How do list cursors and thread checkpoints expire? Verify recovery without
  losing rows or advancing a failed checkpoint.
- Which search and notification branches are actually used for the target
  account? The [capture plan](research/capture-plan.md) names the missing evidence.
- How should the client reconcile a draft or send after an uncertain response?
  Establish an observable result before considering automatic retry.

## Local decisions

- The Linux client targets one primary mailbox with explicit actions and
  native composition under [ADR 0011](adr/0011-desktop-mail.md).
- Sign-in must work without a new Entra application registration. See
  [ADR 0001](adr/0001-native-client-and-browser-session.md).
- Synthetic SQLite snapshots are accepted in
  [ADR 0002](adr/0002-mailbox-cache-and-sync.md).
