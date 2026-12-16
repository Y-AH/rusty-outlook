# Delivery tracker

Baseline on 2026-12-16. [The plan](plan.md) defines milestone acceptance.
Update the relevant row with the check, revision or dated observation that
supports a status change. Keep live verification separate from local tests.

## Current work

| ID | Work | Status | Evidence or next check |
|---|---|---|---|
| F01 | Rust workspace and offline launch | Tested offline | [App entry point](../crates/app/src/main.rs) and [demo procedure](operations/runbook.md#check-the-offline-demo). |
| F02 | Selected-folder unread rule | Tested offline | [Two unit tests](../crates/core/src/lib.rs) cover messages unread in this folder and elsewhere. |
| R01 | Reference client review and capture inventory | Reviewed | [Investigation context](context.md) records dates, revisions and limitations. |
| R02 | Mail and calendar operation map | Partial | [Operation matrix](contracts/outlook-web.md) identifies remaining gaps. |
| R03 | Static analysis of unconfirmed workflows | Partial | Follow the [capture plan](research/capture-plan.md) for send, upload, search and notifications. |
| R04 | Synthetic page and thread fixtures | Tested offline | [Page replay and isolation](../crates/core/tests/mailbox.rs), [partial bodies and mixed batches](../crates/core/tests/thread.rs) and the [synthetic provider](../crates/app/src/demo.rs). |
| R05 | Account and cache policy | Open | Resolve [session and persistence questions](open-questions.md) before storing real mailbox data. |
| D01 | Native read-only demo | Tested offline | On 2026-12-16 the [GPUI reader](../crates/app/src/desktop.rs) launched under headless Mutter on Wayland. Checked keyboard navigation, scrolling, resize, retry and empty folders in a nested X11 display. |
| D02 | Remote content blocked by default | Tested offline | On 2026-12-16 the gallery fixture showed a plain preview. The [desktop trace](operations/runbook.md#check-the-desktop-reader) showed no IPv4 or IPv6 sockets in the demo process. See [ADR 0003](adr/0003-remote-content.md). |
| C01 | Dedicated Chromium profile and process | Tested locally | `d0b3af8` and `b8fa123`. The [browser test](../crates/web/src/browser.rs) launched Chrome 158 twice with intercepted synthetic responses. Exclusive ownership, linked and occupied profiles, clean exit and local removal have checks. |
| C02 | Interactive sign-in | Live prompt reached | On 2026-12-16 a new profile returned HTTP 401 before the [restricted bootstrap](adr/0004-chromium-read-session.md) reached Microsoft sign-in. No credentials were supplied. No policy grant or denial was observed. |
| C03 | Primary mailbox and read operations | Tested offline | [Adapter fixtures](../crates/web/src/tests.rs) and the installed-browser test cover startup folders, indexed pages, threads, wrong identities, failures and unread counts. Service authorization after MFA is open. |
| C04 | Native provider and session lifecycle | Partial | `0ef65a1` adds [worker and reader tests](../crates/app/src/live.rs). During unauthenticated sign-in the reader closed and released Chrome's lock. Relaunch retained the profile and **Sign out locally** removed it. Authenticated restart and expiry are open. |

## Phase 1 verification on 2026-12-16

At `b8fa123` formatting, both Clippy configurations and workspace tests passed
(23 default, 26 desktop). The optional installed-Chrome test passed separately.
Both demos ran. Nested Xwayland under headless Mutter showed a plain preview
for the tracking fixture and a folder-specific unread row in Studio. The
desktop demo trace had no IPv4 or IPv6 sockets. This trace excludes Chrome
and live mail. The [runbook](operations/runbook.md#check-the-experimental-connection)
lists the remaining live checks.

## Milestones

| Phase | Status | Next evidence required |
|---|---|---|
| 0. Foundation | In progress | Complete remaining static review and list any narrowly scoped live checks. |
| 1. Connectivity | Implemented, awaiting live acceptance | Complete interactive sign-in, verify real reads and unchanged server state, then check authenticated restart, expiry, denial and local sign-out. |
| 2. Sync and storage | In progress | In-memory merge tests pass. Verify interrupted refresh, checkpoint recovery and account isolation across restart. |
| 3. Native reader | In progress | Test delayed refresh, selection retention, scaling, themes and bidirectional text on GNOME. |
| 4. Reading and attachments | In progress | Plain text and preview fallback work offline. Verify isolated rendering, inline resources, downloads and search. |
| Read-only release | Pending | Pass all Phase 1–4 checks against the intended Linux environment. |
| 5. Mailbox actions | Planned | Confirm scope and reconciliation for each operation. |
| 6. Compose | Planned | Verify draft recovery and controlled delivery. |
| 7. Calendar | Planned | Verify range reads, recurring events and authorized responses separately. |
| 8. Desktop and packaging | Planned | Measure a clean install, restart, resource use and notifications. |

## Next verification

1. Complete [the authorized account check](operations/runbook.md#check-the-experimental-connection).
   Verify same-origin authorization, the primary Inbox, a thread, receipt
   suppression, remote-content blocking and server unread state.
2. Check browser resume, expiry, policy refusal and cleanup with a signed-in
   account. Continue to use synthetic mail for cache recovery tests.
3. Request targeted evidence only where the remaining uncertainty affects a
   specific implementation decision. No full mailbox capture is required.
