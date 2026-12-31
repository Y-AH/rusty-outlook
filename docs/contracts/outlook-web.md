# Outlook Web observations

Reviewed on 2026-12-16 using the [capture inventory](../context.md) and
selected JavaScript bundles. This describes observed upstream behavior.
The [browser adapter](../../crates/web/src/lib.rs) implements a subset.
The observed operations below do not establish live authorization.

## Current read adapter

Under [ADR 0016](../adr/0016-native-rust-http-and-token-vault.md), runtime
service requests run directly from Rust on Tokio (`crates/web/src/http.rs`)
using tokens and cookies persisted in the keyring-encrypted vault
(`crates/web/src/vault.rs`) and renewed by `crates/web/src/auth.rs`.
Chromium (`crates/web/src/browser.rs`) is spawned only for interactive
Microsoft sign-in/MFA and exits immediately after capturing the PKCE callback
and Entra cookies. Earlier browser-transport notes below remain dated
historical evidence.

The [request builder](../../crates/web/src/wire.rs) admits five reads.
The origin must be HTTPS on `outlook.office.com` or `outlook.cloud.microsoft`.
Paths, actions, shapes and POST settings are fixed. Folder and conversation
identifiers travel as data. The HTTP client never follows service redirects.

| Read | Evidence and local behavior |
|---|---|
| `StartupData` at `/owa/startupdata.ashx` | October build `20261002003.15` included `owaUserConfig.SessionSettings` and `findFolders.Body.ResponseMessages.Items[].RootFolder.Folders`. Use the named hierarchy for listing. Require a single distinguished `inbox` independent of its label. Refresh the named hierarchy before applying counts. |
| `FindConversation` at `/owa/service.svc` | December build `20261207005.06` returned direct `Body` results with `FolderId`, `IndexedOffset` and `TotalConversationsInView`. Request 50 rows in descending delivery order. Continue with the last InstanceKey when present, otherwise IndexedOffset. Preserve folder and global counts separately. |
| `GetConversationItems` at `/owa/service.svc` | Same December build returned one response message per requested conversation. Request one group, up to 100 items, with optional opaque SyncState. Prefer text and extract inert text from bounded HTML. Report unsupported types and known truncation. |
| `FindFolder` | December count refresh used a deep indexed page under one folder ID with TotalCount and UnreadCount. Use the Inbox parent when available and merge only known mail folder counts. |
| `GetItem` | December ItemNormalizedBody requests used ItemIds and individual response messages. Request missing bodies in groups of ten, at most 100 per thread. Check IDs, preserve successful siblings and flag missing results for retry. |

The December condition was a SeekToConditionPageView with an IsEqualTo
restriction on ConversationInstanceKey. A missing or mismatched inclusive
boundary invalidates that continuation. Load more can retry from page one. The [fixtures](../../crates/web/src/tests.rs)
exercise that shape, hierarchy and sparse counts, nodes, missing bodies,
mixed statuses and an invalid thread sync state. Limits are local choices.
A rejected sync state can trigger one full thread read. Deletion signals,
condition expiry codes, reduced text shapes, the Inbox parent as count root
and live limits still need evidence. The projection limits HTML before transfer for local text extraction. Truncated text may supply an excerpt. It cannot
replace an existing body or prevent a bounded GetItem read. A metadata-only
success keeps a preview and a retry for that ID.
A superseded selection stops before the next batch. Accept the optional
DateTimeReceived timestamp when parseable. Keep it distinct from the list's
LastDeliveryTime. Count previously known nodes in a delta only when Internet message IDs allow correlation.

The isolated projection conservatively withholds items flagged as rights
managed, encrypted, restricted or carrying license data. Remove any matching
earlier text and skip body repair. The [fixtures](../../crates/web/src/tests.rs)
exercise this exclusion, a one-item retry and sparse node updates. These
signals are defensive checks. Coverage of actual protection formats is open.

The [MCP watcher](mcp.md#inbox-events) reuses `FindConversation` and a full
`GetConversationItems` read. It inspects delivery metadata without body
repair and rechecks the mailbox and distinguished Inbox before publishing.
Require the Inbox as parent, an item ID and a parseable `DateTimeReceived`.
Skip drafts, protected items and other message types. Missing parent or
time and incomplete node counts signal a possible gap. Synthetic fixtures
exercise this projection. Live field availability, timestamps and polling
limits remain unverified.

Use the external directory tenant and user GUIDs as the account key and
`MailboxGuid` as the mailbox key. Reject missing, shadow or explicit logons and
different logon and mailbox email addresses. Recheck startup identity before
publishing each page and thread. Require the requested folder or conversation
ID and successful response class and code. Treat unexpected envelopes as
errors. Request shapes are deliberately smaller than the captures. The
plaintext options, browser cookie authorization and server effects still need
live checks. See [synthetic tests](../../crates/web/src/tests.rs).

There is no generic request, receipt or meeting response operation. Sign-in and rendering boundaries
are defined in [ADR 0004](../adr/0004-chromium-read-session.md).

## Typed mailbox actions

Reviewed existing offline evidence on 2026-12-20. The October compose capture
showed an `UpdateItem` response with one successful item matching the target
ID. The archived worker `owa.worker.8213.945cdbb7.js` passes a boolean into
the IsRead field. Use version V2018_01_08, one SetItemField and one message
ID, AlwaysOverwrite, SaveOnly and SuppressReadReceipts. Require a fresh
GetItem matching the message, conversation and folder with the opposite
read state. Reject drafts, protection flags and ambiguous responses.

Two December `ApplyConversationAction` requests used SetReadState with
ContextFolderId and receipt suppression. The archived
`owa.worker.229.d3a7681d.js` passes an isRead boolean and omits
ConversationLastSyncTime when messagesAsOf is absent. The same worker maps a
list of IDs to ConversationActions. Include the current folder on every
action and omit that unavailable timestamp. Limit each command locally to
50 distinct loaded IDs.
The action covers the conversation in that folder at dispatch time.
Require one successful response per action and reconcile with the list. Both captures
show marking read. The inverse is supported by the static boolean paths.
Live mutation acceptance remains open. See [ADR 0012](../adr/0012-mailbox-actions.md).

### Folder-scoped move

On 2026-12-20 reviewed the archived October worker
`owa.worker.MoveConversationMutationWeb.8069e18b.js`. Its same-mailbox
branch uses ApplyConversationAction with Move, a ConversationId, a
ContextFolderId, a DestinationFolderId and ReturnMovedItemIds. Both
folders use TargetFolderId wrapping a FolderId. This is static evidence.
The startup data identifies inbox, archive, sentitems and deleteditems by
distinguished names. Never infer a destination from a translated label.
There is no hard-delete operation. Do not implement ordinary categories
using the observed UpdateAlwaysCategorizeRule path, which can affect
future messages. Flag and category writes need separate contracts.

## Startup authorization

**Static review on 2026-12-20.** The public mail entry scripts from
[October, 20261002003.15](https://res.public.onecdn.static.microsoft/owamail/hashed-v1/scripts/owa.mailindex.82cbbeb9.js)
and [December, 20261207005.06](https://res.public.onecdn.static.microsoft/owamail/hashed-v1/scripts/owa.mailindex.008329d6.js)
can add application authorization to `StartupData`. The December service
code also contains a feature-gated rejection of missing authorization
and startup handling for that case. These are conditional client paths.
The active build, feature settings and reason for a live 401 are unknown.

**Observed on 2026-12-20.** The restricted browser returned from interactive
login to Outlook. The reader reported HTTP 401 on its own same-origin
startup request even after preserving the bootstrap origin. This failed
before identity verification or `FindConversation`. Browser cookies alone
did not establish mailbox access in this test. The bootstrap's original
request remained blocked, so its result is unknown.

**Observed response structure.** An in-memory allowlist of protocol
fields from the 2026-12-20 capture (build `20261207005.06`) confirmed the
October shape. Both returned primary identity fields, 72 hierarchy entries
and 25 conversations in `findConversation.Body`. The result folder ID
matched the distinguished Inbox. Both used a bodyless Mail POST with a
numeric `n` query parameter and included folder and message settings.
The JSON response was labeled `application/x-javascript`. Parse it as data
only. Neither the HAR nor a derived file is an application input.

**First-run differences.** The December entry script reads saved
`folderParams` and `messageParams` independently. It can omit either.
It computes `X-Message-Count` from window height, clamped to 10 through
25 on the Mail path, and can omit it without a height. The first guard
required both settings and exactly 25. It rejected a live startup request
before dispatch. The precise field that differed was not recorded.

**Current behavior.** On a failed cookie probe that requires interaction,
open the Mail entry page. Validate the main-frame request in place. Keep
the action, method, origin, query, empty body and supplied preferences
restricted. Never forward a redirect or a second startup read. Intercept
the response before the page can consume it. Require a verified primary
identity, successful hierarchy and matching Inbox result together.
Do not treat the first page as a complete folder or reuse its cursor for
a different view. The independent service path uses the application
authorization captured in memory from that same browser startup POST under
[ADR 0010](../adr/0010-browser-application-authorization.md); the HAR is
never an input.

**Live retest.** On 2026-12-20, `0f992f4` reached a verified primary
identity, folder hierarchy and Inbox page. The owner confirmed the expected
account and Inbox. The native **Folder counts** heading identified the
bundled `StartupData` page. In that mode the adapter returns before issuing
a standalone `FindConversation`. That test did not exercise independent
list or item reads. See the [tracker](../tracker.md#connection-check-on-2026-12-20).

The adapter distinguishes startup HTTP 401, HTTP 440, a manual redirect,
access denial and unsupported data. An untrusted local origin stops the
request before fetch. An established session that loses authorization clears
the mailbox. Never diagnose a passkey failure from a service status or copy
the web client's credentials to implement a read.

## Independent read checks on 2026-12-20

Rechecked the December entry and [list](https://res.public.onecdn.static.microsoft/owamail/hashed-v1/scripts/owa.OutlookListViewWeb.m.59491748.js)
scripts as text. The list wrapper dispatches a distinct FindConversation
request. The entry bundle contains service URL construction, conditional
application authorization and a check for missing authorization. The entry
script alone does not show a GetConversationItems call. These observations
give no live result for any service operation. Browser [same-origin
credentials](https://developer.mozilla.org/en-US/docs/Web/API/Request/credentials)
do not supply the web application's own authorization.

[ADR 0007](../adr/0007-independent-read-checks.md) keeps the typed POSTs
unchanged. On the first 401 of an optional read, verify the original account
again without prompting. A successful check disables just that operation.
A refused GetItem keeps the other text and a refused FindFolder leaves startup
counts. A failed recheck, explicit denial or loss of an established operation
is terminal. Guarded sessions check the distinguished Inbox ID as well as
the primary account and mailbox on every recheck. The [adapter tests](../../crates/web/src/tests.rs)
simulate independent successes, refusals and account changes.

**Current behavior after ADR 0010.** On 2026-12-20 the typed reader was
changed to retain the verified browser startup POST's own `Authorization`,
`X-AnchorMailbox`, `X-OWA-SessionId` and `X-Client-Version` in memory for the
same origin, then send them with the existing typed `service.svc` reads.
`Prefer`, `X-Req-Source` and a generated per-request `X-OWA-CorrelationId`
match the observed Outlook service calls. Cookie and Origin stay under
Chromium's same-origin fetch. Offline tests cover validation, header
attachment and origin rejection.

**Live confirmation after ADR 0010.** At `1f38ad7` on 2026-12-20 the managed
reader connected with `Connected · Read only · Inbox previews only`, then
logged `Conversation read verified` and `Plain text body received` after
opening a conversation. This confirms live `GetConversationItems` and body
retrieval under the reused browser authorization. The independent All Inbox
list/paging check and the standalone one-item F7 check were not logged
separately. The earlier HTTP 401 observations below remain dated historical
evidence.

**Live restart at `3602f00`.** The same managed profile reached the bundled
Inbox again. The first explicit GetConversationItems returned HTTP 401.
The [service](../../crates/web/src/lib.rs) marks this operation unavailable
only on that status and verified the original identity before retaining
previews. The automatic identity check also passed. The response does
not identify the missing authorization or establish any GetItem or
FindConversation result. Do not repeat the refused request.

**Standalone GetItem.** [ADR 0008](../adr/0008-one-inbox-message.md)
uses the existing ItemNormalizedBody request for one folder-local ID.
The adapter accepts a single `ItemIds` object with a nonblank `Id` on
an unambiguous startup row. It ignores global IDs and skips rows flagged
as protected. A changed mapping invalidates the result. The reply must
also identify the item, conversation and parent Inbox. The synthetic
[adapter tests](../../crates/web/src/tests.rs) cover mismatched identities,
missing or truncated text, protection, refusal and expiry.

**Live result at `012b6a4`.** The managed profile reached the initial Inbox.
The fixed diagnostics reported both conversation and item reads unavailable,
then a successful automatic identity check. In this build those first
refusals require HTTP 401 and successful identity verification. The separate
item action also requires a matching local ID before dispatch. This confirms
an eligible startup row. The service did not return a readable message.
The live build and the reason for the 401s are unknown.

## Comparison with successful Outlook Web reads

On 2026-12-20 reviewed the first four exports locally. The [Firefox
comparison](#firefox-comparison-on-2026-12-20) below covers a fifth
export from a different Outlook origin and build. Count complete
entries only, including the readable prefix of the first October export.
Use the request action, header names, initiator stack, response status and
selected result fields. Include base64-encoded response bodies in the counts.
No derived HAR or credential values are needed.

| Capture | GetConversationItems HTTP 200 | With NoError and nodes | GetItem HTTP 200 | With NoError and NormalizedBody |
|---|---:|---:|---:|---:|
| October 25 startup | 190 | 190 | 214 | 99 |
| October 25 compose | 11 | 9 | 30 | 7 |
| December 16 | 22 | 22 | 56 | 33 |
| December 20 | 15 | 15 | 17 | 8 |

Counts refer to requests, including batched requests. Two October thread
responses were unavailable. In December 31 of 37 thread responses included
the UniqueBody field. Field presence alone says nothing about completeness
or safe plain text.

### Request fields with values omitted

All 110 December thread and item reads used POST on the Outlook Office
origin. Their service URLs used the query names `action`, `app` and `n`.
The following is a field map, with invented placeholders only.

| Location | Field | Interpretation and limits |
|---|---|---|
| Request header | `Authorization` | Absent from the exports. The public worker can supply application authorization here. The actual scheme and value cannot be inferred. |
| Request header | `Cookie` | Absent from the exports. Browser-managed session state. |
| Request header | `X-AnchorMailbox: <mailbox>` | Mailbox routing context. Its presence does not prove access. |
| Request headers | `X-OWA-SessionId: <session>`, `X-OWA-CorrelationId: <request>` | Session and request context. The worker sets these separately from authorization. |
| Request header or query | `X-OWA-CANARY` | Absent on the examined reads. The name occurs on other traffic. No value was inspected or transferred. |
| Request payload | `ConversationId: <conversation>`, `ItemIds: <items>`, `SyncState: <checkpoint>` | Mailbox objects and incremental synchronization. Eight December GetItem requests used the encoded request header instead of an ordinary JSON body. |

[Chrome DevTools](https://developer.chrome.com/docs/devtools/network/reference#save-as-har)
omits Authorization, Cookie and Set-Cookie from sanitized HAR exports.
None of those names appeared across the four exports. A missing field in
an export cannot show what went over the network. Other fields can still
contain sensitive data. Never use these captures as request templates.

### Worker evidence

All 37 December thread requests and 73 item requests share the same
request dispatch and fetch sites in the [shared request builder](https://res.public.onecdn.static.microsoft/owamail/hashed-v1/scripts/owa.worker.5877.7f7c04e9.js).
The initiators include the [conversation resolver](https://res.public.onecdn.static.microsoft/owamail/hashed-v1/scripts/owa.worker.ConversationNodesWebResolverWeb.a7a42b5a.js)
or [item resolver](https://res.public.onecdn.static.microsoft/owamail/hashed-v1/scripts/owa.worker.QueryItemWeb.da1cc186.js).
All 110 HAR entries report `_fetchedViaServiceWorker: false`. A data worker
running application code is distinct from a service worker intercepting
network requests. Keep service worker bypass in the managed browser.

The [data worker](https://res.public.onecdn.static.microsoft/owamail/hashed-v1/scripts/owa.worker.DataWorker.3ce7954e.js)
configures an authentication provider. The shared request builder can
obtain application authorization before fetch and has a conditional check
for missing authorization. Verified the filenames and SHA-256 digests of
the nine examined chunks against the [worker manifest](https://res.public.onecdn.static.microsoft/owamail/hashed-v1/scripts/owa.worker.data.5f91e4d0.js)
for the December build. Reviewed scripts as text only.

The [isolated reader](../../crates/web/src/read.js) originally used only
browser-managed same-origin credentials without the Outlook application
provider. That difference was the leading explanation for the refusals.
[ADR 0010](../adr/0010-browser-application-authorization.md) now captures
the verified startup POST's own application authorization headers in memory
and attaches them to the typed same-origin reads. The captures still do not
establish which branch ran before that change. Do not copy session headers
from a capture, enable Outlook's worker or invoke its private authentication
provider. An approved alternative requires
[authorization review](../adr/0007-independent-read-checks.md).

### Firefox comparison on 2026-12-20

The separate Firefox export used `outlook.cloud.microsoft`, client build
`20261211008.07`. All 46 requests to the Outlook service endpoint and
the one startup request recorded both `Authorization` and `Cookie` header
names. All returned HTTP 200. Only header presence was needed for this
comparison. Keep the export private and outside the repository.

| Operation | Requests | Result |
|---|---:|---|
| StartupData | 1 | 25 previews. No conversation nodes, UniqueBody or NormalizedBody fields. |
| GetConversationItems | 5 | Five successful groups with 17 nodes and 11 HTML UniqueBody values. One request supplied a nonempty SyncState. All five responses supplied one. |
| GetItem | 17 | 20 successful item results. Seven requests returned ten HTML NormalizedBody values. Each such item included its item, conversation and parent folder IDs. |
| FindConversation and FindFolder | 3 each | Both header names were also present on these requests. |

All five thread requests used one conversation, ItemPart, descending
date order, ReturnRootNode and a 100-item limit. These match the
[request builder](../../crates/web/src/wire.rs). The captured thread
and ItemNormalizedBody shapes omitted the explicit text options requested
by the reader. Whether the service honors those options is still open.
The reader drops HTML before transfer to the native view.

The captured data worker configures an authentication provider. Its shared
request builder can add application authorization before fetch. Checked
the SHA-256 digests of the data worker, request builder, dispatch and two
resolver chunks against the captured worker manifest. The export has no
initiator stacks tying individual requests to these code branches.

The [guarded startup](../adr/0006-browser-inbox-previews.md) preserves
Outlook's original request. The [independent reads](../../crates/web/src/read.js)
allow same-origin browser credentials and supply no application authorization.
The Firefox evidence strengthens the authorization explanation for the
live 401s. There is no otherwise identical request without the header
in this export to isolate its effect. Do not derive credentials from the
capture or assume that changing the host would establish access.

## OAuth2 PKCE and token lifecycle on 2026-12-21

Reviewed a fresh 2026-12-21 Firefox capture on `outlook.cloud.microsoft`
(1,862 entries; kept private and outside the repository). Only protocol
structure, header names, cookie names/attributes and numeric lifetimes were
inspected.

- **Interactive authorization.** `GET login.microsoftonline.com/common/oauth2/v2.0/authorize`
  used `client_id=9199bf20-a13f-4107-85dc-02114787ef48`, `response_type=code`,
  `response_mode=fragment`, `code_challenge_method=S256`,
  `redirect_uri=https://outlook.cloud.microsoft/mail/` and
  `scope=https://outlook.office.com/.default openid profile offline_access`.
  The login sequence set `ESTSAUTHPERSISTENT` on `.login.microsoftonline.com`
  with a 90-day expiry (`HttpOnly`, `Secure`, `SameSite=None`) alongside
  `ESTSAUTH` and `ESTSAUTHLIGHT`.
- **Token exchange and refresh.** `POST login.microsoftonline.com/common/oauth2/v2.0/token`
  (`grant_type=authorization_code`) and ten subsequent
  `POST login.microsoftonline.com/organizations/oauth2/v2.0/token`
  (`grant_type=refresh_token`) calls all carried
  `Origin: https://outlook.cloud.microsoft` and **no `Cookie` header**.
  The primary OWA `access_token` had `aud=https://outlook.office.com` and a
  ~25-hour lifetime (`expires_in` ≈ 90,071 s). Across rotated refresh calls,
  `refresh_token_expires_in` counted down monotonically from 86,400 s
  (86,399 → 86,369 s), confirming Entra's fixed 24-hour SPA refresh-token
  window.
- **OWA cookies and writes.** `POST /owa/startupdata.ashx` accepted the Bearer
  token and returned `Set-Cookie` for `OWAAppIdType`, `luat`,
  `SuiteServiceProxyKey` and `UC`. All 90+ examined `service.svc` calls —
  including `CreateItem`, `UpdateItem` (`IsRead` and `SendAndSaveCopy`) and
  `ApplyConversationAction` (`SetReadState`) — carried `Authorization: Bearer`
  and **no `X-OWA-CANARY` header**. Inline image fetches on
  `attachments.office.net` used `Authorization: Bearer` with no `Cookie`
  header.
- **Sensitivity labels.** `GET /compliancepolicy/api/v1.0/user/label`
  returned the tenant's label policy metadata (`PolicySetting_mandatory`,
  `PolicySetting_default`, label IDs and protection fields), and
  `UpdateItem` (`SendAndSaveCopy`) set extended properties
  `X-MS-Exchange-Organization-ModifySensitivityLabel`, `msip_labels` and
  `InformationProtectionLabelId`.
- **Directory and people search.** `POST /search/api/v1/suggestions` with
  `Scenario: {"Name": "owa.react.compose"}`, `EntityType: "People"` and
  `Provenances: ["Mailbox", "Directory"]` returned `Groups[].Suggestions[]`
  entries containing `DisplayName`, `EmailAddresses`, `JobTitle`, `PeopleType`
  and `Alias` from both the user's mailbox and the organization directory.
- **Remaining unknowns.** Silent `authorize?prompt=none` renewal past 24 hours
  from native Rust using `ESTSAUTHPERSISTENT`, regular `GetFileAttachment`
  downloads, and live acceptance of Rust's TLS/HTTP2 stack remain to be
  verified live under [ADR 0016](../adr/0016-native-rust-http-and-token-vault.md).

## Native token renewal

Normal startup tries the saved session. Choosing **Sign in** starts
interactive authorization even when the vault contains a usable token.

Use the remaining lifetimes of the current pair. Either token can expire
first. At startup and before requests, including the idle identity check,
the [OAuth client](../../crates/web/src/auth.rs) looks five minutes ahead.
It uses the refresh grant only with more than one minute left to redeem it.
When the refresh deadline comes first, renew once within that window even
while access is healthy. Save the rotated pair and the next eligible
attempt together in the encrypted vault.

Microsoft documents a [fixed SPA refresh window](https://learn.microsoft.com/en-us/entra/identity-platform/refresh-tokens).
A rotation can shorten the stored deadline or preserve it. A fresh code
grant starts a new window. When a code response omits the refresh lifetime,
assume 24 hours. A missing lifetime on rotation preserves the prior deadline.

An optional attempt that encounters a network outage, server failure or
rate limit backs off for two minutes. A rejected or expired refresh grant
does not by itself end usable access. Explicit access denial still stops
the operation. When access is due or Outlook returns HTTP 401 or 440 on
a read, ignore the optional cooldown. Retry the read at most once after
successful renewal. If renewal requires sign-in, preserve the original
status for the caller. Never replay a write.

If the refresh grant is unavailable or requires
interaction, try silent authorization under [ADR 0016](../adr/0016-native-rust-http-and-token-vault.md).
Microsoft can still require interactive sign-in.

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

## Mailbox composition on 2026-12-20

The October compose requests (build 20261002003.15) used CreateItem,
V2018_01_08, SaveOnly, newMail, ReplyAllToItem, ReferenceItemId with a
change key, NewBodyContent and explicit SMTP OneOff recipients.
The archived owa.12812.m.02dff26a.js supplies ReplyToItem, ReplyAllToItem,
ForwardItem and UpdateItem with ItemChanges keyed by Id and ChangeKey.
The update builder switches between SaveOnly and SendAndSaveCopy and
sets the recipient fields, subject and body. These are static branches.

[ADR 0015](../adr/0015-mailbox-composition.md) uses plain text, prevents
overwrites on conflict, disables missing-item fallback and suppresses
receipts. The [Exchange update semantics](https://learn.microsoft.com/en-us/exchange/client-developer/web-service-reference/updateitem-operation)
help interpret fields but do not establish Outlook Web support.
Inspect the actual saved item with GetItem, including Bcc, body, draft
status, parent and change key. Discard uses DeleteItem with MoveToDeletedItems.
A matching copy under sentitems confirms filing. A submission response on
its own does not confirm filing or receipt.

### Response and attachment checks

On 2026-12-20 a successful GetItem result used ItemInfoResponseMessage.
Use ItemParentId in the requested property list for ParentFolderId in the
item. Fresh readback confirmed the version, draft flag, explicit recipients,
plain text and parent for a disposable draft. A reply could include files
without any user-selected upload. Inspect Attachments on every readback.

CreateAttachment uses a versioned ParentItemId and one FileAttachment.
DeleteAttachment targets one ID checked on the current draft. Read back
the entire file list after either operation. GetAttachment as JSON returned
HTTP 400. Archived GetFileAttachment URLs used a separate attachment
host. The [native transport](../../crates/web/src/http.rs) builds a fixed
`GetFileAttachment` GET on `attachments.office.net` using the encoded
mailbox address. Without a usable address it falls back to the Outlook
origin. It does not follow redirects or take a URL from a message or client.

Desktop and [MCP downloads](mcp.md#attachment-downloads) share the transfer
adapter. Resolve only a file attachment with a usable ID. Inspect the fresh
item, verify conversation and parent folder, and reject absent, ambiguous
or protected files. Check the account again before publishing the bytes.
Synthetic tests cover these checks and the transport. Live download
acceptance remains unverified.

The October compose script distinguishes Sensitivity, MSIPLabelGuid
and conditional ComplianceId paths. The native request did not implement
the latter two. Microsoft's [Office label guidance](https://learn.microsoft.com/en-us/purview/sensitivity-labels-office-apps)
describes default labels and Outlook prompts on send. The effective policy
and final label on the test message remain unknown. See ADR 0015.
