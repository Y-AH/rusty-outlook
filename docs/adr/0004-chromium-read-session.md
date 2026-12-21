---
status: Accepted
date: 2026-12-16
---

# Isolate Chromium and admit only typed mailbox reads

[ADR 0006](0006-browser-inbox-previews.md) amends the startup POST rule below.
[ADR 0010](0010-browser-application-authorization.md) permits the verified
startup POST's in-memory application authorization headers to accompany the
typed same-origin reads. [ADR 0016](0016-native-rust-http-and-token-vault.md)
supersedes the ongoing Chromium transport and `read.js` fetch layer with a
native Rust HTTP client and keyring-encrypted credential vault, keeping
Chromium solely for interactive sign-in.

[ADR 0011](0011-desktop-mail.md) supersedes the initial product and launch restrictions.

## Context

[ADR 0001](0001-native-client-and-browser-session.md) leaves browser ownership
and the transport open. Rusty Teams at `67103ece` uses a managed profile,
interactive login, browser lifecycle checks and an owned shutdown path. Its
tab management and service integration are specific to Teams. Running a normal
Outlook reading pane could select mail, send updates or resolve message URLs.

## Decision

On Linux spawn a visible Chromium child with an exclusive private profile and
an inherited [debugging pipe](https://developer.chrome.com/blog/remote-debugging-port).
Never search for a listener, connect to another profile, copy browser tokens
into a separate HTTP client or override certificate or account policy checks.
Keep the browser sandbox. Stop the child through its pipe before releasing
the profile lock. Local sign-out forgets only this profile.

Use an inert same-origin document and an isolated execution world for service
reads. On expiry allow the Microsoft sign-in bootstrap with an additional
content policy. Block its mailbox traffic, including its startup request,
before returning to the inert document. Only the typed service adapter can
request the [five typed reads](../contracts/outlook-web.md). Send cookies
through Chromium's normal same-origin fetch behavior. Hand only parsed mailbox
values to the native UI. Keep [ADR 0003](0003-remote-content.md) in effect.

## Consequences

This is an experimental integration. A page reaching Microsoft login proves
neither cookie-based service authorization nor a policy grant. If an account
requires a different host, client-specific authorization, a worker or another
blocked capability, fail closed. Do not recover by importing authentication
material. Recheck changed upstream flows independently.

Browser state can persist across normal exit under the account's own browser
policy. The live reader has no database, credential file or persistence of
service responses. Sign-out does not revoke other Microsoft sessions. An ambiguous
profile or a surviving Chromium lock requires investigation before cleanup.

## Request interception review, 2026-12-16

A response-stage interception alone is too late to stop a navigation from
submitting a request. Check document destinations before dispatch, permit
only the supported login and Outlook entry paths, and block other requests
to both Outlook hosts during bootstrap. Inspect the final Outlook response
before allowing script execution. Reject unexpected reloads and paused
popup targets. A deployment needing a different identity provider or an
additional window can fail here. Use this dedicated browser solely for sign-in.
These controls cover the managed target. They do not certify a third-party
login page, policy-installed extension or independently opened tab.

[Fetch credentials](https://developer.mozilla.org/en-US/docs/Web/API/Request/credentials)
govern whether eligible credentials accompany same-origin requests. They do
not establish that OWA accepts them, or supply application-specific headers.
The [Graph list API](https://learn.microsoft.com/en-us/graph/api/user-list-messages?view=graph-rest-1.0)
requires its own authorization. It does not document OWA JSON. Absence of
sensitive headers in exported observations is inconclusive. After interactive
login check the inert document, then StartupData and each typed operation
separately. Stop on refusal. Never copy authorization from another client.

## Interactive handoff review, 2026-12-20

Leave passwords, MFA and cross-device passkeys to the browser. Use the same
[exact HTTPS sign-in origins](../../crates/web/src/navigation.rs) for login
documents and the Outlook bootstrap policy. See Microsoft's
[identity endpoints](https://learn.microsoft.com/en-us/microsoft-365/networking/urls-and-ip-address-ranges?view=o365-worldwide).
Block unsupported embedded documents individually. An explicit denial,
unsupported top-level destination or second page stops the session.

Block the bootstrap's startup POST before dispatch. Only a fetch or XHR
from the main frame to the startup path on its own verified Outlook origin
can trigger handoff. Fulfill the next navigation to that origin's fixed
`/owa/` path locally. This avoids another server redirect and discards
the sign-in query and fragment. The independent typed request still has
to establish service authorization and primary mailbox identity.

Allow one interactive handoff per connection attempt. If startup still
fails, close the child and report the stage. Keep the [authorization
evidence](../contracts/outlook-web.md#startup-authorization) separate from
claims about which client branch ran. Any different authorization model
requires review against [ADR 0001](0001-native-client-and-browser-session.md).
