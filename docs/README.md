# Rusty Outlook documentation

Start with the [repository README](../README.md) to open your mailbox.
[CONTEXT.md](../CONTEXT.md) defines mailbox terms and [AGENTS.md](../AGENTS.md)
describes contribution and verification boundaries.

## Source-of-truth order

1. [Application code](../crates/app/src/main.rs), [mailbox rules and tests](../crates/core/src/lib.rs)
   and [locked dependencies](../Cargo.lock) establish what runs locally.
2. Accepted architecture decisions record design intent.
3. Dated [Outlook Web observations](contracts/outlook-web.md) describe the
   upstream client. The [mailbox contract](contracts/mailbox.md) identifies
   which behaviors Rusty Outlook currently exercises.
4. [Open questions](open-questions.md) identify assumptions that need a decision
   or more evidence.

## Project

- [Context and investigation](context.md) covers goals, evidence and reuse.
- [Implementation plan](plan.md) defines the milestones and acceptance checks.
- [Roadmap](ROADMAP.md) defines the active milestones for the UI/UX redesign, cross-platform support and automated releases.
- [Tracker](tracker.md) records status, evidence and outstanding work.
- [Desktop and MCP architecture](architecture.md) shows how local clients reach the mailbox.
- [Capture plan](research/capture-plan.md) describes what can still be learned
  offline and when a targeted capture would help.

## Architecture decisions

- [ADR 0001 — Native client and browser-managed sign-in](adr/0001-native-client-and-browser-session.md)
- [ADR 0002 — Mailbox cache and synchronization](adr/0002-mailbox-cache-and-sync.md)
- [ADR 0003 — Block remote content by default](adr/0003-remote-content.md)
- [ADR 0004 — Isolate Chromium and admit only typed mailbox reads](adr/0004-chromium-read-session.md)
- [ADR 0005 — Publish mailbox snapshots from a serial reader worker](adr/0005-reader-refresh.md)
- [ADR 0006 — Browser-originated Inbox previews](adr/0006-browser-inbox-previews.md)
- [ADR 0007 — Check each independent read under the original session](adr/0007-independent-read-checks.md)
- [ADR 0008 — Read one Inbox message by explicit request](adr/0008-one-inbox-message.md)
- [ADR 0009 — Extract inert text from authorized HTML bodies](adr/0009-inert-message-text.md)
- [ADR 0010 — Reuse the browser's own application authorization for typed reads](adr/0010-browser-application-authorization.md)
- [ADR 0011 — Launch a single native mail application](adr/0011-desktop-mail.md)
- [ADR 0012 — Scope and reconcile mailbox actions](adr/0012-mailbox-actions.md)
- [ADR 0013 — Separate local composition from mailbox delivery](adr/0013-session-composition.md)
- [ADR 0014 — Bound live content to a verified session](adr/0014-live-content-retention.md)
- [ADR 0015 — Save and submit versioned drafts separately](adr/0015-mailbox-composition.md)
- [ADR 0016 — Move Outlook HTTP transport and token lifecycle into native Rust](adr/0016-native-rust-http-and-token-vault.md)
- [ADR 0017 — Load sensitivity-label policy and enforce labels on native send](adr/0017-sensitivity-labels-and-compliant-send.md)
- [ADR 0018 — Encrypt live mailbox snapshots for offline access](adr/0018-protected-mailbox-cache.md)
- [ADR 0019 — Render structured synthetic mail with native controls](adr/0019-inert-rich-mail-showcase.md)
- [ADR 0020 — Store the active mailbox cache in SQLCipher](adr/0020-sqlcipher-mailbox-cache.md)
- [ADR 0021 — Embedded read-only MCP](adr/0021-embedded-mail-mcp.md)
- [ADR 0022 — Local attachment downloads through MCP](adr/0022-mcp-attachment-downloads.md)
- [ADR 0023 — Resume Inbox events across restarts](adr/0023-mcp-event-recovery.md)

## Contracts

- [Outlook Web operations and evidence](contracts/outlook-web.md)
- [Mailbox behavior and test cases](contracts/mailbox.md)
- [MCP tools and Inbox events](contracts/mcp.md)

## Operations

- [Local development and configuration](operations/development-and-config.md)
- [Runbook](operations/runbook.md)
- [Connect OpenCode and troubleshoot](operations/mcp.md)
