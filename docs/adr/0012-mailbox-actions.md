---
status: Accepted
date: 2026-12-20
---

# Scope and reconcile mailbox actions

## Context

A conversation spans folders. An item ID can survive moving to another
folder. Retrying a timed-out mutation can repeat a server effect. The
initial connectivity boundary restricted the browser to five reads.

## Decision

Extend ADRs 0004 and 0010 only for explicit typed actions in the verified
primary mailbox. Use the same isolated document and origin checks. Validate
the account, active folder and selected objects before dispatch. Use fixed
payloads for each operation. Suppress read receipts. Keep automatic read
marking off unless enabled in Account for the current session. Never
interpret a background sync as a user opening a message.

Serialize writes with reads. A dispatched write never enters the transient
read retry loop. Require a correlated result and refresh server state.
On ambiguous completion reconcile without replay. Disable competing
commands until reconciliation finishes. Clear the view on identity or
authorization loss. Test with a synthetic transport or approved disposable
mail. Delivery requires a separate explicit command and reconciliation design.

## Consequences

Reconciliation costs more requests than locally adjusting a badge. A failed
refresh can leave the previous view stale. Only the server can settle the
outcome. This decision does not grant service permissions or enable delivery.
