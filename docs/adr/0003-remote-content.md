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

[ADR 0009](0009-inert-message-text.md) permits local conversion of HTML
to text. The native client never creates a browser document from a message.
Keep embedded resources and HTML attributes out of the reading pane.

## Amendment on 2026-12-20

Allow a visible absolute HTTPS address in a message to open in the desktop's
default browser only after the user clicks the text and confirms the parsed
destination. Show the domain, full address and tracking warning first.
Do not use the managed authentication browser. Previewing a link does no
network work. Keep links inert in offline fixtures.

## Consequences

Rich HTML, inline resources and links whose destinations are hidden behind
labels remain unavailable. Verify the tracking boundary with a synthetic
pixel and a socket trace in the [runbook](../operations/runbook.md#check-the-desktop-reader).
