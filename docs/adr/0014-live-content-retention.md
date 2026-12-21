---
status: Accepted
date: 2026-12-20
---

# Bound live content to a verified session

[ADR 0016](0016-native-rust-http-and-token-vault.md) amends authentication
persistence below: OAuth tokens and session cookies are stored in a separate
AEAD-encrypted vault whose key lives in the Linux OS keyring.
[ADR 0018](0018-protected-mailbox-cache.md) adds an AEAD-encrypted,
keyring-keyed offline mailbox cache within the same 32-thread / 32 MiB
retention bounds.

## Context

Full conversation reads can return two body representations per message.
Keeping every opened thread for the lifetime of a desktop app grows memory
usage. The existing SQLite implementation is for synthetic identities.
It has no protection for private content, journals or search indexes.

## Decision

Keep the live mailbox in the verified worker and immutable UI snapshots.
At publication retain the 32 most recently fetched or refreshed threads,
subject to a 32 MiB budget across unique and normalized body strings.
Keep a single current thread readable even when it exceeds the budget.
Evict a thread together with its item references and synchronization state.
Reopening an evicted thread requests a fresh copy. Limit local body search
and recipient suggestions to data still available when requested.

Keep live mail, drafts and search terms out of SQLite. Only the dedicated
browser profile owns authentication persistence. A future offline cache
requires a separate decision covering protection of the database, WAL,
temporary files, recovery, retention, account binding and sign-out cleanup.
Never put credentials or browser session state into that cache.

## Consequences

The budget covers retained conversation bodies. Folder lists and previews,
the working draft, temporary results and older snapshots still in use count
separately. Session loss drops the live view. This does not guarantee
physical erasure from memory or support offline reading after a restart.
The synthetic database and its migration tests remain independent.
