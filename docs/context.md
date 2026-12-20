# Project context

## Goal

Build a fast native desktop client for Outlook mail and calendar. Start on Fedora
Linux with GNOME and Wayland. The first useful release should open an Inbox,
show a conversation and reopen previously cached mail offline. It should work
without a new Microsoft Entra application registration.

The project began on 2026-12-16. The [tracker](tracker.md) distinguishes working
code from upstream observations and the [plan](plan.md) describes the path to
the desktop client.

## Reference applications

[Rusty Teams](https://github.com/danieldaeschle/rusty-teams/tree/v0.10.1) is the
reference for a Rust desktop application with a native interface, an isolated
browser profile and a local cache. The reviewed checkout was `67103ece` on
`main`. The installed application pointed to v0.10.1, so the corresponding
upstream source was also checked. On 2026-12-20 the updated checkout at
`c375a5e` informed [normal launch](adr/0011-desktop-mail.md) and window
activation. Outlook retains browser-managed cookie lifetime and its own
private pipe. It never adopts Teams profile or authentication state.

| Area | What the review found | Approach here |
|---|---|---|
| Browser | The [session ADR](https://github.com/danieldaeschle/rusty-teams/blob/v0.10.1/docs/decisions/0003-sign-in-through-a-browser-session.md) describes interactive sign-in in a separate profile. The [browser targets](https://github.com/danieldaeschle/rusty-teams/blob/v0.10.1/crates/browser/src/targets.rs) retire old Outlook tabs. | Give Outlook its own lifecycle and verify it independently. |
| Desktop | The [UI kit](https://github.com/danieldaeschle/rusty-teams/blob/v0.10.1/crates/app-ui-kit/Cargo.toml) depends on Teams domain code. | Start with GPUI and evaluate individual components as needed. |
| Storage | The [sync engine](https://github.com/danieldaeschle/rusty-teams/blob/v0.10.1/crates/core/src/engine.rs) can show cached data while fetching changes. | Apply this pattern to folder views and conversation items. |
| Calendar | The [Teams calendar adapter](https://github.com/danieldaeschle/rusty-teams/blob/v0.10.1/crates/chatsvc/src/calendar.rs) includes Teams-specific services. | Evaluate the calendar layout separately from its data source. |

[Commit 380b9297](https://github.com/danieldaeschle/rusty-teams/commit/380b9297)
removed the former Outlook tab. The version before that change is useful history
for tab management. It does not establish that a mailbox session works today.

An earlier local Python reader supplied examples of offline HAR parsing,
indexed conversation paging, Inbox-only unread filtering and item retrieval.
Its live mode depends on captured authorization. The desktop design keeps
captures out of the runtime.

## Evidence reviewed on 2026-12-16

| Source | Useful evidence | Limits |
|---|---|---|
| October 25 startup capture | 5,357 complete entries recovered from a truncated file. Startup included 72 named folders and 25 conversations. | Counts describe the readable prefix. The last entry is incomplete. |
| October 25 compose capture | 318 requests, including two draft creation requests with `SaveOnly`. | The two draft response bodies were unavailable. No delivery was established. |
| December 16 capture | 1,262 requests covering folder refresh, conversation lists, item bodies, inline images, calendar and notification subscriptions. | An existing session was active. A fresh sign-in and session renewal remain untested. |
| Static Outlook JavaScript | 1,117 distinct Outlook scripts recovered from the older capture. The December capture referenced 75 Outlook scripts and included one distinct script body. Selected public bundles were read using the matching runtime manifest. | Multiple builds and feature branches exist. A bundled function alone cannot establish which path an account uses. |

Only aggregate findings and public implementation references belong here.
The original captures contain private mailbox material. See the
[operation matrix](contracts/outlook-web.md) for individual claims.

## Browser feasibility check on 2026-12-16

Reviewed Rusty Teams `67103ece` again, including `launch.rs`, `browser.rs`,
`process.rs`, `targets.rs` and its browser ADR. Adopted dedicated profile
ownership, a visible Microsoft flow, liveness checks and graceful shutdown.
[ADR 0004](adr/0004-chromium-read-session.md) describes the independent pipe
and restricted bootstrap. Chrome 158.0.8127.88 redirected the Outlook entry
point to `outlook.cloud.microsoft`. The first same-origin startup request
returned HTTP 401 on an empty profile. An inert page alone could not start
authentication. Running the restricted sign-in bootstrap reached
`login.microsoftonline.com`. No account was authenticated in this check.

## Scope

The first release targets one primary mailbox. A native three-pane reader,
normal startup and reliable mailbox actions come first. Compose, mailbox
changes and meeting responses have separate verification steps. Cross-platform
packaging and shared mailboxes remain open until their requirements are known.
