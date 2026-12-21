# UI/UX redesign roadmap

Redesign Rusty Outlook's desktop interface before adding new mailbox features.
The native Rust backend ([ADR 0016](adr/0016-native-rust-http-and-token-vault.md)),
sensitivity-label enforcement ([ADR 0017](adr/0017-sensitivity-labels-and-compliant-send.md))
and encrypted offline cache ([ADR 0018](adr/0018-protected-mailbox-cache.md))
remain the foundation. The [tracker](tracker.md) owns progress and the
[implementation plan](plan.md) records the original functional milestones.

## Design principles and boundaries

- **Preserve remote-content safety.** Rich email rendering builds a bounded,
  inert Rust AST rendered with native GPUI elements under
  [ADR 0003](adr/0003-remote-content.md). Never embed a WebView, execute
  scripts or automatically fetch external resources.
- **Keep links and writes explicit.** Every link click still opens the
  destination review prompt, showing the unwrapped destination when Safe Links
  was stripped. Mailbox writes and meeting responses stay explicit and
  reconciled.
- **Verify against realistic synthetic fixtures.** Exercise corporate HTML
  tables, Safe Links, signatures, 20+ inline `cid:` images, long multi-folder
  threads, Arabic RTL text and meeting invitations in `--demo` without real
  account data.

## Priority gaps

| Area | Current issue | Target milestone | Priority |
|---|---|---|---|
| Email rendering | Server plain text exposes raw `cid:` tokens, 400-char Safe Links, broken tables and wall-of-text signatures. | Milestone 3 | Critical |
| Attachments | Inline `cid:` images render as individual `Save as…` rows before the message body. | Milestone 3 | Critical |
| Reading pane | Repeated addresses, noisy headers, weak message card separation and cramped actions. | Milestone 3 | Critical |
| Meeting invitations | `MeetingRequest` / `Response` / `Cancellation` items appear as unsupported with no recovery action. | Milestone 3 | High |
| Visual design | Flat dark surfaces (`sidebar` vs `surface`), small type scale, excessive borders and weak hierarchy. | Milestone 1 | High |
| Compose | Full-screen empty form, inline sensitivity chips, scattered formatting buttons, local-only recipient autocomplete (cannot find colleagues in company directory) and a hidden Send button when prerequisites are unmet. | Milestone 4 | High |
| Calendar | Raw UTC timestamps, dense ungrouped rows, one list mode and unused right-pane space. | Milestone 5 | High |
| Navigation & search | Flat folder list giving equal weight to technical folders, inconsistent action placement, local-only folder search and a permanent status bar. | Milestone 2 | Medium |

## Architecture boundaries

| Area | New or updated modules | Responsibility |
|---|---|---|
| Theme & primitives | `crates/app/src/desktop/{theme,icons,ui}.rs` | Layered Light/Dark tokens, typography scale, centralized SVG paths, reusable Button/Badge/Avatar/Card/Dropdown builders. |
| Shell & list | `crates/app/src/desktop/{shell,sidebar,list}.rs` | Left Mail/Calendar/Account rail, collapsible Favorites & Folders, unified toolbar, date-grouped virtualized list with hover quick-actions. |
| Rich email & meetings | `crates/core/src/document.rs`, `crates/web/src/{html,wire}.rs`, `crates/app/src/desktop/{reading,files}.rs` | Inert structured HTML AST, Safe Links unwrapping, collapsed quotes/signatures, attachment cards, on-demand `attachments.office.net` inline images and meeting invite cards. |
| Compose & directory | `crates/web/src/people.rs`, `crates/app/src/desktop/compose.rs`, `compose/mailbox.rs` | Focused compose card, full company directory + mailbox people search (`/search/api/v1/suggestions`), persistent Send button with clear disabled reason, sensitivity dropdown and integrated formatting bar. |
| Calendar | `crates/app/src/desktop/calendar.rs` | Local timezone display (`jiff::Zoned`), day-grouped Agenda and 7-day Week views, RSVP card and local-time personal event form. |
| Settings & polish | `crates/app/src/desktop/settings.rs`, `panes.rs` | Settings/Account popover, shortcut sheet, responsive 680–2560 px breakpoints and RTL/contrast verification. |

Recommended order: `1 → 3 → 2 → 4 → 5 → 6` (putting Milestone 3 right after the
design system fixes the three critical reading-pane issues first), or
sequentially `1 → 2 → 3 → 4 → 5 → 6`. Commit and verify after each milestone.

## Milestone 1 — Design system, components and realistic fixtures

1. Introduce layered Light and Dark palettes in `desktop/theme.rs` (`bg_rail`,
   `bg_sidebar`, `bg_canvas`, `bg_elevated`, `bg_subtle`, `bg_hover`,
   `bg_selected`, `border_subtle`, `border_strong`, semantic `accent`,
   `danger`, `warning`, `success`), a readable type scale (`20 / 15 / 14.5 /
   12.5 / 11 px`, 760 px reading measure) and consistent radii (`6 / 8 / 12 px`).
2. Centralize icon SVG paths in `desktop/icons.rs` and reusable GPUI builders
   in `desktop/ui.rs` (`Primary`/`Secondary`/`Ghost`/`Danger` buttons with
   explicit disabled states, icon buttons, avatars with Unicode/Arabic
   initials, badges, cards, collapsible section headers and dropdown popovers).
3. Expand `crates/app/src/demo.rs` with `--demo showcase` covering a corporate
   HTML email (table, Safe Links, disclaimer/signature), an 18-inline-image +
   2-file-attachment thread, a meeting invitation conversation, a 6-message
   multi-folder thread, Arabic RTL mail, technical Exchange folders and
   multi-day demo calendar events. Keep the terminal `--demo` output intact.

**Exit check.** All workspace tests, both Clippy builds and `--demo` pass.
Unit tests cover theme tokens, Unicode/Arabic avatar initials and realistic
fixture invariants.

## Milestone 2 — Application shell, navigation, folders and conversation list

1. Parse `IsHidden` and distinguish primary Favorites (`Inbox`, `Drafts`,
   `Sent Items`, `Archive`, `Deleted Items`), user folders (with parent
   collapse/expand) and technical/hidden Exchange folders (`Conversation
   History`, `Sync Issues`, `RSS Feeds`, `Junk`, `Outbox`) tucked into a
   collapsed `"More folders"` section.
2. Add a `52 px` left navigation rail with Mail, Calendar, Theme, Settings and
   Account avatar buttons. Move idle sync status into the Account popover and
   show only transient toasts/errors in the header.
3. Unify the top toolbar with a prominent primary **New mail** (or **New
   event**) CTA, Refresh button and centered pill Search bar (`Ctrl+F`) with
   clear distinction between instant local search and full server-side
   mailbox/people search.
4. Redesign the virtualized conversation list with local date groups (`Today`,
   `Yesterday`, `This Week`, `Earlier`), local filter pills (`All` / `Unread` /
   `Flagged`), `32 px` sender avatars, unread accent dots, flag/category chips
   and hover quick-actions (Read/Unread, Flag, Archive/Delete).

**Exit check.** Keyboard navigation (`↑`/`↓` skips date headers, `←`/`→`,
`Ctrl+F`, `Ctrl+click` batch select) and auto-paging work cleanly. Unit tests
cover date grouping, folder classification and local row filters.

## Milestone 3 — Safe rich email rendering, attachments and meeting invitations

Record the rich-document boundary in **ADR 0019** amending ADRs 0003 and 0009.

1. Define an inert, cache-serializable `RichDocument` AST in
   `crates/core/src/document.rs` (`Heading`, `Paragraph`, `List`, `Quote`,
   `CodeBlock`, bounded `Table`, `Divider`, `InlineImagePlaceholder`, styled
   `Span::Text` and `Span::Link`, plus separated `quoted` and `signature`
   sections and `blocked_remote_images` count).
2. Request HTML bodies in `crates/web/src/wire.rs` and parse them in
   `crates/web/src/html.rs` (`scraper`, bounded 256 KiB / 4,096 tags),
   flattening single-column layout tables, unwrapping
   `*.safelinks.protection.outlook.com` URLs into clean links (still routed
   through the link-review prompt), separating quoted reply history and
   corporate signatures/disclaimers behind collapsible toggles, and stripping
   remote images without fetching.
3. Separate non-inline attachments (`!file.inline`) into compact file cards
   (type badge, truncated name, human size, **Save as…**). Remove individual
   inline-image rows above the body; collapse `cid:` images behind an explicit
   on-demand `"Load inline images"` action backed by authenticated
   `attachments.office.net` `GetAttachment` fetches (bounded in memory).
4. Parse `MeetingRequest:#Exchange`, `MeetingResponse:#Exchange` and
   `MeetingCancellation:#Exchange` into typed `MeetingInfo` (start, end,
   location, organizer, response status, `AssociatedCalendarItemId`) and render
   an interactive Meeting Card with **Accept / Tentative / Decline** inside the
   reading pane. Give genuinely unsupported/IRM-protected items a clear card
   with an Outlook Web fallback.
5. Upgrade reading-pane hierarchy: elevated message cards with comfortable
   `760 px` measure, compact single-line recipient summary with expandable
   `"Details"`, collapsed older read messages in long threads and subtle
   per-message actions.

**Exit check.** Unit tests cover Safe Links unwrapping, layout vs. data tables,
quote/signature splitting, XSS/preheader stripping, `MeetingRequest` parsing,
and `ProtectedCache` round-trip. An `strace` trace of `--demo showcase`
confirms zero IPv4/IPv6 sockets when rendering HTML mail.

## Milestone 4 — Compose, reply and forward experience

1. Frame the composer in a focused elevated card (`max_w 860 px`, or docked in
   the reading pane on wide screens) with live draft-save status, **Minimize**
   and **Discard…** confirmation.
2. Make the primary **Send** button persistent and always visible, with clear
   disabled styling and a single prioritized inline reason when unavailable
   (uploading, unsaved, missing recipients, unreviewed inherited attachments,
   missing policy, unselected mandatory label or RMS-protected label).
3. Replace the six inline sensitivity chips with a compact **Sensitivity**
   dropdown button showing selectable labels, default badge and disabled
   `Outlook only` tags for RMS-encrypted labels.
4. Add collapsible `Cc`/`Bcc` rows, **full company directory & mailbox people
   search** backed by `POST /search/api/v1/suggestions` (`EntityType: "People"`,
   `Provenances: ["Mailbox", "Directory"]`, debounced and cancellable, showing
   display name, email address and job title alongside local recent contacts),
   an integrated formatting and attachment toolbar directly beside the body
   editor, and compact attachment cards.

**Exit check.** Existing draft, reply, attachment and ADR 0017 label-policy
tests pass alongside unit tests for the Send-readiness reason state machine and
directory people search parsing, debouncing and offline fallback.

## Milestone 5 — Calendar redesign

1. Convert all Exchange event timestamps to the user's local timezone via
   `jiff::Zoned` (eliminating raw UTC strings) and convert local form inputs to
   UTC cleanly when creating personal events.
2. Add a Calendar header with **Today**, range navigation and an **Agenda** |
   **Week** view switcher (collapsing to Agenda on narrow windows).
3. Group Agenda events by local day (`Today`, `Tomorrow`, formatted dates) with
   color-coded status bars, location icons and response badges. Build a 7-day
   Week column grid with an all-day strip and clickable event blocks.
4. Redesign the event detail pane as a structured card with explicit **Accept /
   Tentative / Decline** controls (clearly stating organizer notification) and
   upgrade the New Event form with local date/time inputs and quick `30m / 1h /
   2h` duration chips.

**Exit check.** Unit tests cover offset/UTC timestamp parsing, local-to-UTC
conversion, duration labels and day grouping across timezones.

## Milestone 6 — Settings, responsive layouts, accessibility and verification

1. Add a Settings & Account popover from the left rail covering account/sync
   status, encrypted vault/cache status, Light/Dark theme, Auto-read toggle,
   remote-content policy summary, local sign-out confirmation and a keyboard
   shortcuts reference (`?`).
2. Audit and tune responsive layouts across `680 px`, `1440 px` and `2560 px`,
   WCAG AA contrast in Light and Dark themes, visible keyboard focus rings and
   Arabic RTL rendering across lists, rich email blocks, compose and calendar.
3. Run the full verification commands (`git diff --check`, `cargo fmt`, both
   Clippy builds, all workspace tests, `--ignored` Chrome check, `--demo` and
   `strace` offline check), reinstall with `./scripts/install-desktop.sh`, and
   update `README.md`, `docs/tracker.md` and `docs/operations/runbook.md`.

**Exit check.** Every synthetic showcase scenario passes visual and offline
network verification, and live smoke checks confirm readable HTML mail,
compact attachments, meeting invite cards, compliant Send and localized
Calendar.
