---
status: Accepted
date: 2026-12-16
---

# Native client with browser-managed sign-in

[ADR 0011](0011-desktop-mail.md) supersedes the initial product and launch restrictions.
[ADR 0016](0016-native-rust-http-and-token-vault.md) supersedes ongoing
browser-session transport and profile persistence: Chromium is used only for
interactive Microsoft sign-in and MFA, while native Rust owns encrypted
token/cookie persistence and Outlook HTTP traffic.

## Context

The client should follow the Rusty Teams desktop model and work without a new
Microsoft Entra application registration. Existing captures show mailbox
requests from an established Outlook Web session. They leave interactive
sign-in and renewal unverified.

## Decision

- Build an independent Rust application. Keep the mailbox model usable from
  both a native view and an offline test.
- Use a dedicated browser profile for interactive Microsoft sign-in. Leave
  authentication prompts and account policy enforcement to the browser.
- Keep Outlook Web behavior behind a separate adapter. A HAR, copied
  authorization header or personal browser profile is never a runtime input.
- Treat even a read-state update as a mailbox write under [ADR 0012](0012-mailbox-actions.md).

## Consequences

The first live milestone must demonstrate account selection, restart, expiry
and sign-out. A policy denial must be visible to the user. If the client
cannot operate with an authorized session, record the limitation and revisit
the integration decision. The offline demo remains usable independently.

[ADR 0004](0004-chromium-read-session.md) records the Chromium transport and
read boundary. See the [tracker](../tracker.md) for GPUI integration and
live feasibility evidence.
