# Outlook investigation and capture plan

No new full capture is needed for the current investigation. Begin with the
[existing evidence](../context.md) and [operation matrix](../contracts/outlook-web.md).
The goal is to answer one remaining question at a time without collecting
unrelated mailbox content.

## Offline review first

1. Identify the Outlook build and the action under review. A script named
   in a request's initiator stack may have no response body in that HAR.
2. Check existing local script bodies, then the matching public runtime
   manifest for the relevant bundle. Compare its integrity value when present.
   Treat downloaded code as text. Record the build and the action observed.
3. Trace the view action through request creation, response handling and
   cache updates. Check whether a feature flag or account type selects a
   different branch.
4. Compare with complete requests and responses already captured. Record
   conflicting evidence in [open questions](../open-questions.md). Model
   payload shapes with invented values for regression tests.
5. If a specific question remains, use the smallest authorized observation
   below that can resolve it. A missing send trace does not block a reader.

## Targeted evidence if needed

Priority reflects uncertainty within a workflow. Each row is conditional on
the feature being investigated.

| Priority | Workflow | Question to resolve | Minimum useful observation |
|---|---|---|---|
| High | Compose and send | Which operation completes delivery for a fresh message and an existing draft? | Compare draft save, the send result and the Sent Items entry in a controlled test. |
| High | Reply, reply all and forward | How are the source message, recipients and quoted body represented? | Compare the three draft shapes using one synthetic thread. |
| High | Attachment upload | When is the attachment linked to the draft, and how is failure reported? | Add a tiny synthetic file, observe completion, then remove it. |
| High | Server search | Which call returns a page of matching mail? | Search a synthetic term, add a folder or date filter and request another page. |
| Medium | Move, archive and delete | Do identifiers or folder counts change for a message and its thread? | Follow one disposable item through a move and restore. Check both folders. |
| Medium | Flag, categorize and pin | Does the change affect the item, the conversation or the view? | Toggle one property at a time and check its state after refresh. |
| Medium | Incoming mail | Which subscription produces the row and unread updates? | Observe one expected test delivery while idle, then reconnect and count duplicates. |
| Medium | Calendar | How do occurrence and series updates differ? | Compare a private test event with one edited occurrence. Check time zones. |
| Low | Inbox rules | How are conditions, ordering and enabled state represented? | Inspect the rule list and editor if rule support enters scope. |

## Handling evidence

Use a disposable mailbox and synthetic content for any new observation.
Confirm the intended account and action before changing state or contacting
recipients. Do not record login, MFA, passwords or authorization headers.
Inspect only the relevant traffic and keep any raw export outside the checkout.
A capture can still contain sensitive body text, addresses, identifiers,
cookies or signed download URLs after routine filtering.

Record the date, build, operation, outcome, field names and remaining uncertainty.
Never commit raw traces, script bundles or real mailbox records. Link the
resulting synthetic test from the [tracker](../tracker.md).
