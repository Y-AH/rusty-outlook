---
status: Accepted
date: 2026-12-16
---

# Isolate Chromium and admit only typed mailbox reads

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
request startup, an indexed conversation page or a conversation. Send cookies
through Chromium's normal same-origin fetch behavior. Hand only parsed mailbox
values to the native UI. Keep [ADR 0003](0003-remote-content.md) in effect.

## Consequences

This is an experimental integration. A page reaching Microsoft login proves
neither cookie-based service authorization nor a policy grant. If an account
requires a different host, client-specific authorization, a worker or another
blocked capability, fail closed. Do not recover by importing authentication
material. Recheck changed upstream flows independently.

Browser state can persist across normal exit under the account's own browser
policy. Rusty Outlook has no database, credential file or persistence of service
responses. Sign-out does not revoke other Microsoft sessions. An ambiguous
profile or a surviving Chromium lock requires investigation before cleanup.
