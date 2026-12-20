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
| C01 | Dedicated Chromium profile and process | Tested locally | `025e66c`, `69efa6f` and `69f787f`. Private pipe, ownership, directory replacement, interrupted targets, restart and local removal have offline checks. |
| C02 | Interactive sign-in | Revised, pending retest | [2026-12-20 check](#connection-check-on-2026-12-20). The cookie probe reported HTTP 401. Initial request validation subsequently rejected the browser handoff. |
| C03 | Primary mailbox and read operations | Tested offline | `d274456` and `d658ca4`. [Adapter fixtures](../crates/web/src/tests.rs) cover identity rejection, hierarchy and counts, both page shapes, nodes, sync state and item batches. |
| C04 | Native provider and session lifecycle | Tested offline | `ec386e8` and `5d9f45f`. [Worker tests](../crates/app/src/live.rs) cover superseded replies, cancellation, stale results, expiry and denial. Authenticated restart and sign-out remain pending. |
| S01 | Synthetic persistence | Tested offline | `7f62745` and `d658ca4`. [Store tests](../crates/store/src/tests.rs) cover migrations from v1 and v2, rollback, invalid checkpoints, replay, body representations and isolation. |
| D03 | Reader navigation and recovery | Tested offline | `42c93ab` and `eff8873`. Both continuation styles, restart, responsive layouts, themes, Arabic and English, selection and scroll retention exercised under nested Xwayland. |

## Connection check on 2026-12-20

On Linux with Chrome 158.0.8127.88, the managed sign-in flow returned to
Outlook. After the origin-preserving handoff the reader reported HTTP 401
at `StartupData` and closed its browser. The live Outlook build was unknown.
No verified identity, folder list, Inbox page or thread was obtained. No
authenticated acceptance check passed. See the [static evidence and limits](contracts/outlook-web.md#startup-authorization).

A later attempt used [ADR 0006](adr/0006-browser-inbox-previews.md). Its
first request validator stopped before dispatch. It required two saved
settings and 25 rows. The revised validator handles missing settings and
window-dependent counts. The specific rejected field remains unknown.
Test the revised browser startup with the account owner present. No live
mailbox acceptance is claimed.

Offline, formatting, both Clippy configurations, 44 default and 50 desktop
workspace tests passed. The separate installed-Chrome check passed with
the synthetic bootstrap, blocked startup POST, inert page, 401, successful
reads, restart and cleanup. The terminal and GPUI demos ran. In nested
Xwayland, inspected the simulated 401 screen, clicked **Retry demo** and
verified the synthetic Inbox reopened. The trace showed no IPv4 or IPv6
sockets or child launches by that demo. A second installed-browser test
used loopback with fresh and saved settings. The adapter parsed the startup
rows while the page script saw a rejected fetch. The same test checked a
redirect, HTTP 401 and HTTP 403. In the GPUI preview demo, selection
survived refresh and the trace showed no IPv4 or IPv6 sockets or child
launches. Synthetic storage migration, interruption, restart and account
isolation passed separately.

## Offline verification on 2026-12-16

At `69f787f`, diff checks, formatting, both warning-denying Clippy runs,
37 default and 42 desktop workspace tests passed. The optional installed
Chrome 158.0.8127.88 test passed separately. It used two temporary-profile
launches, intercepted navigation, synthetic replies for all five reads,
an unexpected extra target and cleanup. A nested session had previously
triggered a desktop keyring prompt. The disposable test now avoids that
dependency and disables host resolution. No live session was started.

The terminal and desktop launch commands ran. A native Wayland launch
submitted frames to headless Mutter 51.1. Inspected synthetic screenshots
on nested Xwayland, including narrow dark and wide light layouts, mixed
Arabic and English, preview-only HTML, a slow refresh cancelled by changing
folders, simulated errors and retry. The terminal demo and twelve desktop
scenario traces showed no IPv4 or IPv6 sockets. The desktop traces showed
no additional program launches. This evidence covers the demo processes
only. It cannot establish the browser's or service's effects.

After repairing a partial reply, both messages survived offline restart.
The other demo account displayed its own thread despite matching IDs. A
second process could not clear an open demo. Archive restarted at 80 rows
with a condition checkpoint, continued to 101 unique rows and reopened
offline with 101. A SQL abort during body insertion restored the previous
snapshot and offset. See the [runbook](operations/runbook.md#exercise-synthetic-storage).

## Milestones

| Phase | Status | Next evidence required |
|---|---|---|
| 0. Foundation | In progress | Complete remaining static review and list any narrowly scoped live checks. |
| 1. Connectivity | Preview mode pending live check | Verify startup under ADR 0006 before real reads, server state checks, authenticated restart, expiry, denial and local sign-out. |
| 2. Sync and storage | Synthetic checks passed | Real storage is gated. Confirm deletion semantics and live checkpoint behavior before extending the cache. |
| 3. Native reader | Offline reader tested | Physical GNOME scaling, accessibility and live content remain to be checked. |
| 4. Reading and attachments | In progress | Plain text and preview fallback work offline. Verify isolated rendering, inline resources, downloads and search. |
| Read-only release | Pending | Pass all Phase 1–4 checks against the intended Linux environment. |
| 5. Mailbox actions | Planned | Confirm scope and reconciliation for each operation. |
| 6. Compose | Planned | Verify draft recovery and controlled delivery. |
| 7. Calendar | Planned | Verify range reads, recurring events and authorized responses separately. |
| 8. Desktop and packaging | Planned | Measure a clean install, restart, resource use and notifications. |

## Next verification

1. With the owner present, repeat [the authorized account check](operations/runbook.md#check-the-experimental-connection).
   Verify the primary identity, Inbox previews, manual refresh and the
   two-minute identity recheck. Confirm unread state, receipt suppression
   and tracking protection independently. Test thread loading only when
   the session supports authorized standalone reads.
2. Check browser resume, expiry, policy refusal and cleanup with a signed-in
   account. Continue to use synthetic mail for cache recovery tests.
3. Request targeted evidence only where the remaining uncertainty affects a
   specific implementation decision. No full mailbox capture is required.
