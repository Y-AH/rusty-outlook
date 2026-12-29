---
status: Proposed
date: 2026-12-27
---

# Save an explicitly requested MCP attachment in Downloads

## Context

[ADR 0021](0021-embedded-mail-mcp.md) limits MCP to a local client with
read-only mailbox access. OpenCode needs the actual file for selected
attachments. The desktop already verifies membership and enforces a size
limit before publishing a file.

## Decision

Expose one separate tool that accepts message and attachment IDs. Use
the worker's fresh thread and the desktop's download checks. Keep the
destination under the user's Downloads directory and create a private
subdirectory for every save. Return the absolute path and file metadata.
Keep the bytes out of JSON-RPC results, events and the mailbox cache.
Advertise the local file creation as a side effect.

## Consequences

Clients using the existing token gain the ability to save attachments.
The client cannot select an arbitrary path or replace a file. Each retry
can leave another copy. Users manage saved copies independently of the
mailbox, including after sign-out. See the [contract](../contracts/mcp.md#attachment-downloads).
