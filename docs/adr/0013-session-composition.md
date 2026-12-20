---
status: Accepted
date: 2026-12-20
---

# Separate local composition from mailbox delivery

## Context

The available CreateItem evidence shows SaveOnly for a reply. It does
not establish a successful send, an unambiguous Sent Items correlation
key or recovery after a lost response. A local working copy can contain
sensitive addresses, attachments and quoted history.

## Decision

Build native text composition on the verified mailbox session. Hold the
draft, source item reference, local address suggestions and selected paths
in that session only. Make the lifetime and delivery limitation visible.
Keep the editor independent of browser operations. Never attempt delivery
from a shortcut, refresh, reconnect or draft save.

Before enabling server drafts, verify lifecycle, reference and change-key
behavior. Before delivery, require an explicit send action and a way to
reconcile an ambiguous response without repeating the request. Define
protection and retention before saving private drafts locally.

## Consequences

A session draft can be hidden and resumed. Signing out or losing the
session clears it. It cannot yet be opened in Outlook Web or recovered
after exit. The synthetic store never receives the draft.
