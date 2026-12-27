# Read-only mail over MCP

The endpoint implements [Streamable HTTP 2026-07-28](https://modelcontextprotocol.io/specification/2026-07-28/basic/transports/streamable-http)
and [MCP Events](https://modelcontextprotocol.io/extensions/events/overview).
Use the server's `tools/list` and `events/list` schemas for exact parameters.
The [tracker](../tracker.md) records verification separately.

## Access

Only `POST http://127.0.0.1:43127/mcp` is served. Require a dedicated bearer
token on discovery, reads and event streams. Validate Host, Origin and
protocol headers. Reject malformed and oversized requests. Never log tokens,
queries, identifiers or mail. Closing the app, disabling access or replacing
the identity invalidates queued responses and streams. Rotating the key
revokes existing connections. Account changes require fresh consent.

The default is off. Secret Service stores a dedicated random 256-bit token
and the enabled flag bound to the account, mailbox and address. Restore
requires a match against the verified session or the identity-checked
offline cache. Disabling keeps this binding for a later re-enable.
Signing out removes it. Demos use a fresh in-memory token on each enable.

Send JSON-RPC requests with `Content-Type: application/json` and accept
both JSON and `text/event-stream`. Mirror the method, protocol version
and tool or event name in MCP headers. Use one POST per call or stream.
There is no separate event URL. A bad authority or origin returns 403,
invalid credentials return 401 and requests over 64 KiB return 413.
Protocol errors use JSON-RPC errors. A failed tool returns `isError`.
Limit each listener to 32 connections, 16 streams and 16 queued reads.
After 45 seconds drop a waiting tool call. Disconnecting also cancels
the wait. A web read already in progress may finish before the worker
observes cancellation.

## Mail tools

| Tool | Read contract |
|---|---|
| `mail_status` | Availability, freshness, capabilities and watcher health |
| `mail_list_folders` | Folder identities, names, roles and available counts |
| `mail_list` | Paged conversation summaries by folder with unread and attachment filters |
| `mail_search` | Search loaded rows and retained content by text, sender, subject, date and folder. Expose coverage |
| `mail_thread` | Resolve a conversation to bounded individual messages, including cross-folder copies |
| `mail_read` | Resolve one item to inert text, participants, time, read state and attachment metadata |

Use case-sensitive IDs from results. Follow [mailbox rules](mailbox.md) for
overlap, incomplete data and text priority. Distinguish unavailable, protected,
truncated, preview and stale data. Respect the verified session's read
capabilities. Never navigate the UI, trigger automatic marking, send receipts,
download files, fetch external content or dispatch writes. Treat content as
untrusted. Requests run with bounded work and support cancellation.

### Parameters and coverage

- `mail_status` and `mail_list_folders` take an empty object. Check
  `connection`, `capabilities`, `watcher`, `subscriptions` and `event_gaps`
  before relying on a watch. Results include `stale` and `synced_at`.
- `mail_list` defaults to `folder: "inbox"`. Use an exact folder ID if
  the role is unavailable offline. Optional filters are `unread_only`
  and `has_attachments`. Pass `next_cursor` back as `cursor` with the
  same folder and filters, even after an empty page. Each call fetches
  at most one web page. Cursors are single-use, with eight retained. A
  stalled continuation or roughly 1,000 scanned rows can truncate a scan.
- `mail_search` accepts the same filters and an optional `folder`. By
  default it searches all loaded folders. Combine `query`, `from` and
  `subject` with UTC last-delivery dates in `YYYY-MM-DD` format. The
  `since` bound is inclusive and `before` is exclusive. Check `coverage`.
  This search uses loaded rows and retained text only.
- `mail_thread` takes a known `conversation_id`. It returns individual
  messages and counts of failed or withheld items. Search and thread
  reads use `offset` and `next_offset`. All paged tools default to
  `limit: 20` and allow 1 through 50.
- `mail_read` takes an `item_id` learned from a thread, an explicit
  single-item mapping or a recent event. Resolve an expired reference
  again through the folder and thread. Message text has a shared 128 KiB
  budget per response, cut at UTF-8 boundaries. Inspect `body_kind`,
  `partial` and `truncated` before treating the content as complete.

## Inbox events

Discover `io.modelcontextprotocol/events` through `server/discover`.
Subscribe to `mail.received` with push delivery via `events/stream`. Each
stream carries the request ID in subscription metadata. Send active,
heartbeat and event notifications, signaling errors or termination when
needed. Keep a stable event ID for replay. Data identifies the item and
conversation, Inbox and delivery time. Include attachment presence when known.
Read content separately with `mail_read`. Example synthetic event data
contains only delivery metadata.

```json
{
  "item_id": "d1",
  "conversation_id": "design",
  "folder": "inbox",
  "received_at": "2026-12-27T12:00:00Z",
  "has_attachments": false
}
```

Seed a baseline silently. Check the Inbox about every 30 seconds while watched
even if another folder is selected. Resolve individual items, including
already-read deliveries and simultaneous replies. Ignore page overlap,
read changes, old moves and Sent copies. Overlap scans by 30 seconds and
stop after eight pages. An Inbox refresh up to five seconds old can supply
the first page. Retry temporary errors after 30 to 240 seconds. Polling
continues for a 60-second reconnect grace period after the last subscriber
leaves. The default stream heartbeat is 30 seconds.

A bounded in-memory window holds up to 1,000 events for at most an hour.
Resume after the supplied cursor, honoring stricter age limits. Signal a
gap with `active.truncated` on incomplete scans, missed history or invalid
resume cursors. Reconcile through the Inbox listing and deduplicate by
`eventId`. No history survives shutdown, disabling or rotation.

This is a best-effort poll of Outlook. Clock skew, late indexing and removal
between polls can hide arrivals. A recent move into the Inbox during the
same interval can resemble a delivery. Offline and preview-only sessions
cannot watch. Protected messages, drafts and unsupported item types are
excluded. See the [adapter evidence](outlook-web.md#current-read-adapter).
