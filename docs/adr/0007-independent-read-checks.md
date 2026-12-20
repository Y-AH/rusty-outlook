---
status: Accepted with automatic navigation under ADR 0011
date: 2026-12-20
---

# Check each independent read under the original session

[ADR 0011](0011-desktop-mail.md) supersedes the initial manual triggers.
The app now checks independent reads automatically. A selected startup
conversation with unavailable thread access may fall back to its one
verified message. All identity and response checks below still apply.

## Context

The [live Inbox](../tracker.md#connection-check-on-2026-12-20) proves access
to one browser-originated response. The previous independent 401 concerned
startup. It did not test a specific conversation or list. The December
[entry and list scripts](../contracts/outlook-web.md#startup-authorization)
contain separate service calls and conditional application authorization.
No supported way to transfer that authorization to this reader was found.

[Microsoft Graph](https://learn.microsoft.com/en-us/graph/auth-v2-user)
requires a registered client and delegated consent. Reading bodies needs
[Mail.Read](https://learn.microsoft.com/en-us/graph/permissions-reference#mailread)
beyond basic metadata. An existing registration approved for this client
could avoid creating one, but would still require a new adapter, account
binding and authorization design. [IMAP OAuth](https://learn.microsoft.com/en-us/exchange/client-developer/legacy-protocols/how-to-authenticate-an-imap-pop-smtp-application-by-using-oauth)
also requires a registered application. Neither option is enabled.
Rusty Teams at `67103ece` provides useful lifecycle and watchdog patterns.
Its service integration establishes no Outlook mail permissions.

## Decision

Keep [ADR 0006](0006-browser-inbox-previews.md) for every guarded startup,
including refresh and identity checks. Selection on its initial page stays
local. Offer two explicit experiments on the parked document. Request one
selected conversation, or request the independent All Inbox from offset
zero. Both use the existing isolated [typed reads](0004-chromium-read-session.md).
Neither runs at preview startup. Never run the web reading pane, invoke a
private client authorization helper or change a browser-originated request.

[ADR 0010](0010-browser-application-authorization.md) adds the verified
startup POST's own application authorization to these typed reads and
replaces the cookie-only restriction where it applies.

[ADR 0008](0008-one-inbox-message.md) adds a separate explicit GetItem
check for an unambiguous Inbox message under these same restrictions.

Record untested, verified or unavailable separately for lists, counts,
threads and missing items for this session only. Validate every result and
recheck the original primary identity before publication. A session that
needed browser startup must use guarded startup again for this check, even
after an independent read succeeds. A first HTTP 401 for an unproven
optional operation disables that operation for this session. Retain the
previous view only after successful identity verification. Never retry a
refused operation. A 401 after success, explicit denial, expiry, redirect,
failed identity check or browser loss clears the session.

## Consequences

A thread can work without paging. A list can work without item access.
Keep readable siblings and use startup counts if optional reads are unavailable.
Guarded rechecks cost an additional navigation and can fail closed. These
experiments may establish that only previews work. They give no assurance
of API support, server effects or access on another build or account.
