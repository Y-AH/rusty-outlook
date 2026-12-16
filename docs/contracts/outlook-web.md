# Outlook Web observations

Reviewed on 2026-12-16 using the [capture inventory](../context.md) and
selected JavaScript bundles. This describes observed upstream behavior.
The local client currently has no network adapter.

## Reading the evidence

**Observed** means a complete request or response was present in a capture.
**Static** means a branch was found in JavaScript. **Open** marks missing
evidence. An HTTP success alone does not establish that every item succeeded.

| Workflow | Evidence | What remains to verify |
|---|---|---|
| Startup | Observed `StartupData` with `findFolders` and `findConversation`. A later `FindFolder` list carried counts without names. | Recovery on a fresh profile and when startup is incomplete. |
| Folders | Observed `FindFolder` and `GetFolder`. | Rename, move, removal and hierarchy changes after startup. |
| Lists | Observed `FindConversation` with indexed and condition-based pages, plus `FindItem`. | Concurrent arrivals during paging, sort changes and Focused Inbox. |
| Thread | Observed `GetConversationItems` with conversation nodes, parent relationships and `SyncState`. | Long or truncated threads and invalid checkpoints. |
| Item | Observed `GetItem` returning individual and batched results. Some responses included `NormalizedBody`, others only metadata. | Per-item errors and protected content. |
| Images and attachments | Observed `GetAttachment` for inline images and `GetFileAttachment` in October. | Upload, cancellation, size limits and expired downloads. |
| Read state | Observed `ApplyConversationAction` with `SetReadState` and `UpdateItem` for individual items. | Marking unread, partial failure and exact folder scope. |
| Compose | Observed `CreateItem` requests with `SaveOnly`. Static code distinguishes `SaveOnly` and `SendAndSaveCopy` and maps reply, reply all and forward separately. | Draft updates, successful delivery, ambiguous outcomes and attachment ordering. |
| Move and delete | Static conversation move uses `ApplyConversationAction` with `Move`. Item deletion has a separate `DeleteItem` path. | Archive destination, item versus thread scope, undo and restore. |
| Search | Static initialization and suggestion paths. | Full mailbox query, result ranking, filters and continuation. |
| Notifications | Observed `SubscribeToNotification` requests and an October notification channel response with no event data. Static code contains multiple transports. | Active transport, event payloads, renewal and missed events. |
| Calendar | Observed `GetCalendarView`, `GetCalendarEvent`, `ExpandCalendarEvent` and `RespondToCalendarEvent`. | Recurring exceptions, new events, updates, cancellation and response delivery. |

## Parsing and consistency

- Captures show OWA actions under `/owa/service.svc`. A read can use HTTP
  POST. Classify operations by their effects before enabling read-only access.
- Both JSON request bodies and encoded request metadata were observed.
  Responses can put results directly in `Body` or inside a collection of
  response messages. Preserve each result's status.
- A list row can contain both `ItemIds` and `GlobalItemIds`. Keep the selected
  folder's counts separate from thread-wide counts.
- The December sample contained 56 `GetItem` requests and 86 successful
  individual results. Test batching without assuming one result per request.
- Preserve unknown item kinds, including meeting messages, as explicit
  unsupported cases until the UI can represent them safely.

## Regression cases from the December capture

| Observation | Implication for the client |
|---|---|
| All four condition-based pages began with the requested conversation instance key. | Deduplicate the page boundary when appending rows. |
| 16 of 22 thread responses contained items from more than one folder. | Use folder-specific counts for list rows and retain the parent folder on each item. |
| Eight thread requests carried sync state. All 128 item occurrences without a unique body in those responses had a body in an earlier response. | Merge metadata into the previous item and preserve existing body text on omission. |
| 885 successful image reads referenced 149 distinct inline attachment identifiers. | Coalesce duplicate requests and load images when their message becomes visible. |

These counts describe one capture. Use the behaviors in synthetic tests
without treating the observed sizes or frequencies as server limits.

## Static source references

The [December runtime manifest](https://res.public.onecdn.static.microsoft/owamail/hashed-v1/scripts/owa.mail.runtime.ba02132a.js)
identified the [list](https://res.public.onecdn.static.microsoft/owamail/hashed-v1/scripts/owa.OutlookListViewWeb.m.59491748.js),
[conversation move](https://res.public.onecdn.static.microsoft/owamail/hashed-v1/scripts/owa.MoveConversationMutationWeb.m.0200b28c.js),
[item deletion](https://res.public.onecdn.static.microsoft/owamail/hashed-v1/scripts/owa.DeleteItemMutationWeb.m.d2ef595e.js)
and [notification](https://res.public.onecdn.static.microsoft/owamail/hashed-v1/scripts/owa.Notification.m.b252a459.js)
bundles. The October compose trace referenced `owa.12812.m.02dff26a.js`, whose
body was available in the older capture. These are build-specific references.
Recheck the active build before relying on a branch for a live operation.
