---
status: Accepted with automatic navigation under ADR 0011
date: 2026-12-20
---

# Read one Inbox message by explicit request

[ADR 0011](0011-desktop-mail.md) supersedes the initial manual triggers.
The app now checks independent reads automatically. A selected startup
conversation with unavailable thread access may fall back to its one
verified message. All identity and response checks below still apply.

## Context

At `3602f00` a [live GetConversationItems](../contracts/outlook-web.md#independent-read-checks-on-2026-12-20)
returned HTTP 401 while guarded startup and identity verification worked.
The reader previously reached GetItem only through a successful thread.
Observed list rows can supply folder-local ItemIds. Their presence in
this live startup view and authorization for GetItem remain unknown.

## Decision

Extend [ADR 0007](0007-independent-read-checks.md) with one explicit action
on a [guarded preview](0006-browser-inbox-previews.md). Offer it only for
a single unambiguous local item. Never infer a target from GlobalItemIds,
the sender, the subject or the order of a multi-item list. Selection,
refresh and refusal of another operation never trigger this action.

Reconfirm the primary mailbox, Inbox and conversation-to-item mapping
before and after the existing one-ID GetItem read. Require matching item,
conversation and parent folder IDs in the response and complete, unprotected
plain text. Keep the result separate from the thread. Discard the message
when the startup page is replaced. Share the existing GetItem access state
with body repairs. Never repeat a refused operation in the session.

## Consequences

An eligible message can be readable without a conversation or page grant.
Two guarded navigations add latency. A shifted page can invalidate the read.
Missing identifiers, unsupported content or incomplete text leave a preview.
No new browser permissions, credential handling, service operations, message
rendering privileges or storage are introduced. Fixtures cannot demonstrate
live authorization or server-side effects.
