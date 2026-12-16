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
| R04 | Synthetic page and thread fixtures | Planned | Cover overlap, missing fields and mixed batches from the [mailbox cases](contracts/mailbox.md). |
| R05 | Account and cache policy | Open | Resolve [session and persistence questions](open-questions.md) before storing real mailbox data. |

## Milestones

| Phase | Status | Next evidence required |
|---|---|---|
| 0. Foundation | In progress | Complete remaining static review and list any narrowly scoped live checks. |
| 1. Connectivity | Unverified | Demonstrate authorized sign-in, a read-only fetch, restart, expiry and sign-out. |
| 2. Sync and storage | Planned | Verify an interrupted refresh, replay and isolation with synthetic accounts. |
| 3. Native reader | Planned | Exercise the three panes with keyboard navigation and delayed data. |
| 4. Reading and attachments | Planned | Verify safe rendering, attachment handling and offline search. |
| Read-only release | Pending | Pass all Phase 1–4 checks against the intended Linux environment. |
| 5. Mailbox actions | Planned | Confirm scope and reconciliation for each operation. |
| 6. Compose | Planned | Verify draft recovery and controlled delivery. |
| 7. Calendar | Planned | Verify range reads, recurring events and authorized responses separately. |
| 8. Desktop and packaging | Planned | Measure a clean install, restart, resource use and notifications. |

## Next verification

1. Test the synthetic page overlap and partial-body examples offline.
2. Establish the browser session feasibility check described in Phase 1.
3. Request targeted evidence only where the remaining uncertainty affects a
   specific implementation decision. No full mailbox capture is required.
