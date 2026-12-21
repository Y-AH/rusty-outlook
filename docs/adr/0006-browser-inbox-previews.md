---
status: Accepted
date: 2026-12-20
---

# Accept one browser-originated startup read for Inbox previews

[ADR 0010](0010-browser-application-authorization.md) adds the verified
startup POST's in-memory application authorization headers to the typed
same-origin reads.

[ADR 0011](0011-desktop-mail.md) supersedes the initial product and launch restrictions.
[ADR 0016](0016-native-rust-http-and-token-vault.md) supersedes browser-originated
`StartupData` interception with native Rust PKCE sign-in and direct Rust HTTP calls.

## Context

The [cookie-only handoff](0004-chromium-read-session.md) reported HTTP 401
after interactive sign-in. Two [observed responses](../contracts/outlook-web.md#startup-authorization)
contain primary identity, the named hierarchy and the initial Inbox page
together. The browser can make this read under its own session. Copying
authorization from a capture or from an active browser request is excluded
by [ADR 0001](0001-native-client-and-browser-session.md).

## Decision

Amend the startup blocking rule in ADR 0004. If the inert session probe
requires login, allow the first-party bootstrap to issue one validated
`StartupData` read. Apply the same check on preview refresh. Require the
top frame, verified HTTPS origin, exact operation and observed read shape
before dispatch. Keep the original request unchanged. Deny competing
mailbox operations, redirects of this read and unsupported request shapes.

Pause the reply in Chromium before page script receives it. Read the
bounded response over the private pipe, terminate the page's fetch and
park on the local inert document. Parse JSON only in the web adapter.
Discard the raw response after projection. No application files, logs,
snapshots on disk or web views receive it. Authentication and browser
policy remain under Chromium's control.

Bind the returned Inbox page to the distinguished folder in the same
response. Check the primary identity and each individual result before
publication. Present the initial page as previews, with folder counts.
Treat the sort, filter and continuation as specific to startup. Do not
combine this page with the All view or infer thread access from it.

[ADR 0007](0007-independent-read-checks.md) defines the separate checks
after an explicit user request. It keeps selection local on this page.

## Consequences

The adapter transiently handles a larger response than the isolated-world
projection. Keep the private pipe bounded, never trace it, and fail closed
on changes in shape. [ADR 0003](0003-remote-content.md) applies to all
message text. Preview selection is local. Manual refresh and the two-minute
identity check use the same guarded operation. A login requirement on
recheck or a changed account clears the view.

Sessions supporting independent same-origin reads retain the full reader.
The preview path needs separate evidence before enabling body retrieval,
folder navigation or paging. The installed-browser test exercises a
loopback fixture and verifies that the page cannot consume the response.
