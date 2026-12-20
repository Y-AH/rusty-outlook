---
status: Accepted for synthetic mail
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
migrations, retention and sign-out. The [store tests](../../crates/store/src/tests.rs)
exercise snapshot boundaries. Persistent storage of real mail
depends on the [privacy decisions](../open-questions.md).

## Synthetic implementation

Use the dedicated outlook-store crate. Migrate from v1 (scoped folders,
summaries, items and bodies) through v2 (thread state and failed item IDs) to
v3 (conversation nodes, parents and mailbox item membership) and v4
(optional item delivery times) in a transaction. Existing items retain null
times until supplied. Refuse unknown newer versions. Save the complete small synthetic
view after merging in memory. Replace that scope under one immediate SQLite
transaction in WAL mode. Read it back in one consistent transaction.
A scope includes case-sensitive demo account and mailbox IDs, filter and
delivery order. Insertion order preserves provider order. Corrupt or cyclic
continuations retain the visible rows but invalidate freshness and restart
from the beginning. A failed commit rolls back the whole replacement.

This trades write amplification for simple recovery in the fixture-sized
demo. Revisit per-row updates, concurrent writers, protected storage,
retention and erasure before considering a real cache. The store admits
only enumerated synthetic identities. Live code never opens it. Forgetting
a demo removes its logical records across views and does not promise secure
erasure of SQLite pages. Browser sign-out has a separate owner.
