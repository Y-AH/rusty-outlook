---
status: Accepted
date: 2026-12-20
---

# Save and submit versioned drafts separately

[ADR 0017](0017-sensitivity-labels-and-compliant-send.md) amends the
submission block below once a verified sensitivity-label policy is loaded for
unencrypted email labels.

## Context

ADR 0013 kept the editor local until draft and delivery semantics could
be separated. The October Mail client distinguishes draft creation, update
and submission. A lost response can hide a committed change.

## Decision

Extend ADRs 0012 and 0013 with fixed commands in the same serial worker.
Use distinguished Drafts and Sent Items in the verified primary mailbox.
Create with SaveOnly. Read the draft back before accepting it. Require a
matching item, current change key, draft flag and parent before edits,
discard or delivery. Reject unsupported protected content and ambiguous
recipients. Use explicit SMTP addresses and plain text only.

Only Send may submit an already saved message. Do not enable a fallback
send on a missing item. A successful submission and a verified Sent Items
copy are separate outcomes. Match an immutable item ID or the draft's
Internet message ID in the same conversation. Never infer success from
subject, recipients, time or disappearance alone. A later status check
can only read. No write enters the retry loop.

### Sensitivity labels and files

A service submission can succeed without displaying the mandatory label
prompt normally seen in Outlook. An accepted request does not establish
which label or protection was applied. Until the native app can determine
and enforce the effective policy, block Send at the public session boundary
and direct users to label and send their saved drafts in Outlook. Do not
substitute ordinary message sensitivity for a published label.

Scope attachment operations to a verified item. A smart response can
inherit server attachments. Offer explicit removal. Keep attachment
contents out of the store. Never follow message-supplied URLs.

## Consequences

A concurrent edit requires reopening. An uncertain creation may need
manual inspection of Drafts. A Sent Items copy cannot prove arrival.
No outbox, replay queue or private content persists on this device under
ADR 0014. After session loss inspect the mailbox before composing again.
