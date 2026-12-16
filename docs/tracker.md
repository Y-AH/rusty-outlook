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

## Milestones

| Phase | Status | Next evidence required |
|---|---|---|
| 0. Foundation | In progress | Complete remaining static review and list any narrowly scoped live checks. |
| 1. Connectivity | Unverified | Demonstrate authorized sign-in, a read-only fetch, restart, expiry and sign-out. |
| 2. Sync and storage | In progress | In-memory merge tests pass. Verify interrupted refresh, checkpoint recovery and account isolation across restart. |
| 3. Native reader | In progress | Test delayed refresh, selection retention, scaling, themes and bidirectional text on GNOME. |
| 4. Reading and attachments | In progress | Plain text and preview fallback work offline. Verify isolated rendering, inline resources, downloads and search. |
| Read-only release | Pending | Pass all Phase 1–4 checks against the intended Linux environment. |
| 5. Mailbox actions | Planned | Confirm scope and reconciliation for each operation. |
| 6. Compose | Planned | Verify draft recovery and controlled delivery. |
| 7. Calendar | Planned | Verify range reads, recurring events and authorized responses separately. |
| 8. Desktop and packaging | Planned | Measure a clean install, restart, resource use and notifications. |

## Next verification

1. Establish the isolated browser session feasibility check described in Phase 1.
2. Exercise a delayed response while switching folders in the reader and
   prototype restart recovery with synthetic mail.
3. Request targeted evidence only where the remaining uncertainty affects a
   specific implementation decision. No full mailbox capture is required.
