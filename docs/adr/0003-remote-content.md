---
status: Accepted
date: 2026-12-16
---

# Block remote content by default

## Context

A sender can give each recipient a different image URL. Fetching it when a
message appears can identify the recipient and reveal when they opened it.
Stylesheets, fonts and automatic link previews can do the same.

## Decision

Opening, previewing or refreshing mail must never automatically resolve or
fetch a URL supplied by a message. This applies to every host, including
URLs that resemble mailbox service endpoints. Keep mailbox requests under
the control of the service adapter and outside the renderer.

The current reader takes only inert text from the [item model](../../crates/core/src/thread.rs).
It skips HTML bodies, displays links as text and uses compiled-in interface
icons. It has no remote-content override. Any future support for loading
external content must require explicit user action and keep the default off.

## Consequences

HTML-only messages may show only an excerpt or an unavailable state. Inline
attachments remain unavailable until a mailbox-scoped local resolver exists.
Test with a synthetic tracking pixel and check for outbound requests using
the [runbook](../operations/runbook.md#check-the-desktop-reader).
