---
status: Accepted
date: 2026-12-21
---

# Render structured synthetic mail with native controls

## Context

The plain reader does not represent data tables, linked labels or folded
signatures. The showcase needs to exercise those controls without an account.

## Decision

Extend [ADR 0003](0003-remote-content.md) and
[ADR 0009](0009-inert-message-text.md) for `--demo showcase`. Convert bounded
synthetic HTML to text blocks, headings, table cells and links. Draw with
native GPUI controls. Collapse signatures and quotations. Represent inline
images with a count and omit remote URLs from the document. Review validated
HTTPS destinations, including decoded Outlook Safe Links, without an external
opener in the demo. Plain live links retain their existing confirmation.

## Consequences

Existing live mail still uses the verified plain-text path. Live structured
bodies, authenticated inline image loading and Exchange meeting-item decoding
need separate verification. The showcase meeting and responses are synthetic.
