---
status: Accepted
date: 2026-12-16
---

# Publish mailbox snapshots from a serial reader worker

[ADR 0011](0011-desktop-mail.md) supersedes the initial product and launch restrictions.

## Context

A slow thread or page can arrive after navigation, account changes or sign-out.
A network request can outlive a UI selection. Blocking GPUI on SQLite or
a browser read would prevent navigation and cancellation.

## Decision

Use one worker per active reader. It owns either the synthetic provider and
optional [demo database](0002-mailbox-cache-and-sync.md), or the managed
[web session](0004-chromium-read-session.md). Both stage changes through
the same mailbox, page and thread rules. Share immutable threads and folder views
across snapshots. Copy a changed view on append and build replacements
separately. Keep the rows, ID index and cursor together. Construct the next snapshot
without holding a database transaction. Publish after any local commit.

Tie commands to a request serial. Changing folders or cancelling invalidates
old work. A session generation rejects queued results after replacing a worker.
Close and forget the managed profile off the UI thread. Authentication,
identity and policy failures invalidate the entire live view. Only temporary
read failures can retain a visibly stale snapshot within that session.

## Consequences

Manual refresh and retry keep the schedule predictable. Backoff is bounded
and cancellable. The next command may wait for an outstanding service call
to finish. Check the request serial again before each item batch. Never discard a partially consumed pipe
frame and resume parsing it as another response. A cancelled UI update cannot
undo an already committed transaction. Periodic mailbox polling, large-cache
performance and multi-writer reconciliation remain outside this design.
