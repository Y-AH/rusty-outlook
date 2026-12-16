---
status: Proposed
date: 2026-12-16
---

# Mailbox cache and incremental synchronization

## Context

Observed conversation pages overlap. A single thread can contain items from
several folders, and incremental responses sometimes omit bodies already held
by the client. Replacing complete rows on each fetch risks losing information.

## Decision

Use an account-scoped SQLite cache with separate records for folders,
folder-specific conversation summaries, items, body representations and
synchronization state. Prefer WAL for concurrent reads while the sync worker
writes. Evaluate full-text indexing after deciding which content may persist.

1. Read the selected mailbox and view from the cache.
2. Request a page or refresh without holding a database transaction.
3. Check the response belongs to the active account and view. Parse individual
   results and merge only the fields supplied.
4. Commit changes and their matching checkpoint together. Publish the updated
   view after the transaction succeeds.

A rejected checkpoint triggers a bounded refresh for the affected scope.
Preserve the last readable data until the replacement is complete.

## Consequences

The design needs explicit handling of missing fields, removals, stale results,
migrations, retention and sign-out. Validate the
[mailbox examples](../contracts/mailbox.md) with synthetic fixtures and a
restart test before accepting this proposal. Persistent storage of real mail
depends on the [privacy decisions](../open-questions.md).
