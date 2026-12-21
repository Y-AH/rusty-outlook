---
status: Accepted
date: 2026-12-20
---

# Reuse the browser's own application authorization for typed reads

[ADR 0012](0012-mailbox-actions.md) extends this transport to typed mailbox actions.
[ADR 0016](0016-native-rust-http-and-token-vault.md) supersedes startup-header
scraping and browser-bound dispatch with native Rust OAuth2 token exchange,
keyring-encrypted persistence and direct Rust HTTP transport.

## Context

The [Firefox comparison](../contracts/outlook-web.md#firefox-comparison-on-2026-12-20)
recorded `Authorization` and `Cookie` header names on all 46 Outlook service
requests, including `StartupData`, `FindConversation`, `FindFolder`,
`GetConversationItems` and `GetItem`. The typed reads sent only browser
cookies and received HTTP 401 while the same profile's browser-originated
startup succeeded. Outlook's shared request builder attaches application
authorization before fetch. The missing header explains the refusals.

## Decision

Amend [ADR 0004](0004-chromium-read-session.md) and
[ADR 0006](0006-browser-inbox-previews.md). When the verified first-party
startup POST is paused in Chromium before dispatch, capture in memory the
browser's own `Authorization`, `X-AnchorMailbox`, `X-OWA-SessionId` and
`X-Client-Version` headers. Validate the origin, method, action, duplicate
names and printable values before capture. Keep the captured values only in
the session worker for that same Outlook origin.

Attach those captured values and Outlook's observed service `Prefer`,
`X-Req-Source` and a fresh per-request `X-OWA-CorrelationId` to the existing
typed reads. Browser-managed `Cookie` and `Origin` remain under Chromium's
normal same-origin fetch behavior. The isolated reader rejects a mismatched
origin. Every new navigation or identity check clears the captured headers
and captures only from its newly validated startup response.

Never read the HAR at runtime, import credentials, log or persist headers,
expose them to page script, invoke Outlook's private authentication provider
or add mailbox writes. The typed operation set, response projection,
identity checks, refusal handling and read-only boundary remain unchanged.

## Consequences

Independent lists, counts, threads and item reads can use the same
application authorization as Outlook Web without a new Entra registration
or copied capture material. The token is session-scoped and stays in memory.
A failed or absent capture falls back to the previous cookie-only behavior
and its HTTP 401 handling. Live authorization and server-side effects still
require an approved account check.
