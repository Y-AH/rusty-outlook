---
status: Accepted
date: 2026-12-20
---

# Launch a single native mail application

[ADR 0016](0016-native-rust-http-and-token-vault.md) supersedes keeping a
minimized or headless Chromium child running after sign-in: native Rust owns
the runtime HTTP transport and encrypted credential vault, spawning Chromium
only when interactive authentication is required.

## Context

The initial read milestone demonstrated live primary mailbox access and body
delivery. Everyday use requires session recovery, folder navigation, mailbox
actions, composition, delivery and eventually calendar operations. Rusty Teams
at `c375a5e` separates normal launch from fixtures, forwards activation and
supervises an isolated browser. Outlook has different navigation and session
requirements. In particular, closing an interactive browser immediately after
success can lose a session before the Inbox appears.

## Decision

Make GPUI and the real primary mailbox the default. Claim a per-user activation
socket before starting any worker. Explicit offline fixtures bypass that claim.
Match the Linux app ID, desktop file and icon. Try the dedicated profile
headlessly. A persistent Microsoft login page offers interactive sign-in.
Keep a successful interactive browser running, minimize its inert document,
and close the owned process on exit. Respect browser session lifetime and MFA.
Never silently remove the profile on a failed connection.

Replace the initial product limits in ADRs 0001 and 0004–0008. Discover
independent reads automatically within the verified account. Keep per-operation
refusal and identity checks. Introduce writes separately with fixed typed
requests, explicit targets, server reconciliation and tests. Keep receipt
sending and delivery under user control. ADRs 0002, 0003, 0009 and 0010
continue to govern storage, rendering and session isolation.

## Consequences

A session-only account can require interaction after restart. Focus requests
remain subject to the compositor. A profile lock is independent of activation.
Real content remains memory-only pending a protected storage policy. Synthetic
tests cannot establish service permissions or actual server effects.
