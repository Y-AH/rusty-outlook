---
status: Accepted
date: 2026-12-27
---

# Serve read-only mail and Inbox events in the desktop process

## Context

OpenCode needs to read the active primary mailbox and react to incoming
messages, including replies. A second client opening the vault would create
another token lifecycle. The activation socket accepts only window activation.
UI navigation cancels older selections and refreshes only the active folder.

## Decision

Run one opt-in Streamable HTTP endpoint on IPv4 loopback inside the existing
desktop binary. Keep the activation socket unchanged. Use a dedicated secret
and bind the saved preference to the verified account and mailbox. Revoke
access on sign-out and identity loss. Give the HTTP server a bounded read
queue into the [serial worker](0005-reader-refresh.md), independent of
selection and automatic marking. Use the same typed reads, content restrictions
and [cache identity](0020-sqlcipher-mailbox-cache.md) as the desktop.

Publish item arrivals through the MCP Events extension. Poll the Inbox while
watched because the upstream notification transport remains unverified.
Retain a bounded replay window in memory. Exclude mail text from events.

## Consequences

Closing the app stops all service. Polling adds latency and can miss mail
removed between checks. Report gaps and partial reads. An authorized AI
client can retain returned data outside the app. Access is off by default.
See the [contract](../contracts/mcp.md) and [tracker](../tracker.md).
