---
status: Proposed
date: 2026-12-28
---

# Resume Inbox events across desktop and session restarts

## Context

[ADR 0021](0021-embedded-mail-mcp.md) kept replay in memory. Closing the
listener reported revoked access to every subscriber. OpenCode could
pause a watch even when the user intended to keep it enabled. Outlook
session expiry also clears the offline mailbox cache.

## Decision

Reserve the terminal access-revoked event for explicit disable. A shutdown
or an expired session disconnects the transport. Restore the same cursor
space when the mailbox, address and enabled grant match.

Keep the bounded delivery journal separate from the mailbox database.
Protect it with an independent key in the MCP Secret Service record.
Atomically save event IDs, item references, delivery times and the last
complete scan before making each change visible to subscribers. Fetch
the Inbox again on verified startup. Deduplicate by item ID across the
overlap. A partial scan can yield events before it establishes coverage.

## Consequences

The worker pays for local writes and an extra Inbox check when restoring
a watch. No process runs while the desktop is closed. A missing cursor,
an expired window or a partial Inbox scan can require reconciliation.
Disabling MCP, changing the binding, rotating the token or signing out
discards replay. The [contract](../contracts/mcp.md#restart-and-recovery)
defines retention and failure behavior. See the [tracker](../tracker.md)
for verification.
