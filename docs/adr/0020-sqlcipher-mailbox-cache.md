---
status: Accepted
date: 2026-12-21
---

# Store the active mailbox cache in SQLCipher

## Context

[ADR 0018](0018-protected-mailbox-cache.md) protects cached mail using a single
encrypted snapshot file. SQLCipher protects SQLite pages and permits updating
changed records without re-encrypting a whole serialized snapshot.

## Decision

- Store the bounded primary mailbox cache in `mailbox.sqlite3` in the existing
  private state directory. Generate a random 256-bit SQLCipher key in Secret
  Service, separate from both the session vault and the old snapshot key.
  Never open the live cache as ordinary SQLite or create a replacement key
  for an existing database.
- Commit mailbox metadata, ordered folder records and thread records together.
  Keep temporary tables in memory and use SQLCipher's encrypted rollback
  journal. Persist the same text and metadata as ADR 0018; do not add attachment
  bytes or raw HTML to live retention.
- Keep a single active primary mailbox, as in the existing account model.
  Replacing it removes the previous contents in the same transaction. Publish
  only a cache whose account ID, mailbox ID and address match the verified
  binding in the current sign-in vault.
- The legacy snapshot remains readable at the store boundary until a successful
  SQLCipher write, then is retired with its key. Existing sign-in vaults get an
  offline identity binding on their next successful online connection. Sign-out
  removes both formats, sidecars and their keyring entries.

## Consequences

The build needs OpenSSL development headers and libraries for bundled SQLCipher.
Search continues to cover loaded mail in the active folder; this change does
not introduce an all-mail index. Live tenant policy and retention acceptance
are separate from synthetic format verification.
