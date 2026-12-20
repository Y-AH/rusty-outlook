---
status: Accepted
date: 2026-12-20
---

# Extract inert text from authorized HTML bodies

## Context

The [Firefox comparison](../contracts/outlook-web.md#firefox-comparison-on-2026-12-20)
found HTML in every supplied UniqueBody and NormalizedBody. Requesting
plain text is still preferable, but discarding every HTML response can
leave a readable message stuck on its preview even after authorization.
The separate HTTP 401s occur before any body parsing.

## Decision

Keep the existing browser-only authorization model. There is no approved
Graph registration for this client. Never transfer Outlook's credentials,
enable the web reading pane or repeat a refused operation to obtain text.

Extend the [remote-content rule](0003-remote-content.md) with a text-only
fallback. Keep requesting text. Permit bounded HTML in the two body fields
of unprotected message results on the private pipe. Parse it in memory in
the Rust web adapter with a local HTML parser. Copy only readable text and
structural breaks to the mailbox model. Discard attributes, resource
references, scripts, styles and embedded content. Never construct a browser
document from a message. The view still accepts inert text only.

## Consequences

The adapter briefly handles raw HTML and takes on a parser dependency.
Resource limits can leave an excerpt or an unavailable message. Layout,
images, link destinations and CSS visibility are not reproduced. The
converter cannot grant mailbox access. Real mail stays out of SQLite.
