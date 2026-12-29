# Rusty Outlook

A native Outlook mail client for Linux built with Rust and GPUI, inspired by
[Rusty Teams](https://github.com/danieldaeschle/rusty-teams).

## Open your mailbox

Run from this checkout in a GNOME Wayland or X11 session with stable Rust
and Google Chrome or Chromium installed.

```sh
cargo run --locked
```

To install the current build for your user, run `./scripts/install-desktop.sh`.
Open **Rusty Outlook** from the application menu or run `rusty-outlook`.
Repeat the install after rebuilding to update the menu copy.

The app loads encrypted credentials from `$XDG_DATA_HOME/rusty-outlook/session.vault`
(keyed by the Linux Secret Service keyring) and sends all Outlook requests
directly from Rust over Tokio/HTTPS ([ADR 0016](docs/adr/0016-native-rust-http-and-token-vault.md)).
If sign-in is required, choose **Sign in** and complete Microsoft's prompts in
the temporary browser window, which closes immediately after capturing the
OAuth2 PKCE callback and Entra session cookies. **Sign out locally** deletes
the encrypted vault and mailbox cache, removes their keyring keys and cleans
up any legacy profile.
It does not revoke other Microsoft sessions.

Select folders and conversations to read mail. Scroll to load older messages.
Use **Ctrl+F** to search loaded mail in the active folder. Drag pane dividers
to resize them. Use **Refresh** or **F5** for an immediate update. **Account** shows the
signed-in address and session settings. Mark a single message read or unread
in its header. The conversation toolbar applies to the current folder.
Ctrl+click up to 50 conversations in one folder to mark them together.
Use **Move…** to archive, move to Deleted Items or restore to a chosen
folder. Confirm the source and destination before applying the move.
Automatic marking is off by default. Read receipts are suppressed. These
actions have partial live coverage on disposable mail. See the tracker for details.

Use **New mail** or **Ctrl+N**, or reply, reply all or forward from a
message. Enter full email addresses separated by commas or semicolons.
When mailbox drafts are available, edits save after a pause. **Ctrl+S**
saves immediately. Close a saved editor and choose **Edit draft** in
Drafts to resume. **Attach file** uploads to the mailbox draft (up to
10 MiB per file). Review all attachments, including files added by Outlook
on replies. Use **Save as…** for incoming files up to 25 MiB via
`attachments.office.net`. Live download verification is pending.

When a mailbox sensitivity-label policy loads at sign-in
([ADR 0017](docs/adr/0017-sensitivity-labels-and-compliant-send.md)), choose an
enabled unencrypted sensitivity label in the compose bar to unlock **Send**.
RMS-encrypted labels and accounts without a verified policy remain blocked for
native submission and should be sent in Outlook Web.
Offline demos keep the working draft in memory.

The app checks the primary mailbox identity before showing mail. Message text
is rendered locally with [remote content blocked](docs/adr/0003-remote-content.md).
Click a visible HTTPS link to review its destination before opening it in
your default browser. The bounded, read-only offline cache uses SQLCipher with
a separate key in Linux Secret Service ([ADR 0020](docs/adr/0020-sqlcipher-mailbox-cache.md)).
Your account policy determines whether sign-in survives a restart.
See the [tracker](docs/tracker.md) for verified features.

## Try without an account

```sh
cargo run --locked -- --demo showcase
```

Open the bilingual facilities thread for a table, folded signature, file cards
and a Safe Links review. The demo Calendar includes a meeting and an all-day
event; responses and new events stay local.

## Connect OpenCode

Try `cargo run --locked -- --demo mcp` and choose **Account → Enable MCP**.
While the desktop is running, OpenCode can read mail, subscribe to
`mail.received` for Inbox arrivals including replies, and explicitly
[save attachments](docs/operations/mcp.md#download-an-attachment) up to
25 MiB each. Downloads stay on this computer after the app closes.
A live watch can [resume after restart or sign-in](docs/operations/mcp.md#resume-a-watch)
using encrypted delivery metadata. The demo simulates one arrival and
keeps its events in memory. Access is off by default.

The [setup guide](docs/operations/mcp.md) covers the token, OpenCode
configuration and a one-shot automation. Review the [read and event
limits](docs/contracts/mcp.md) before granting access to a real mailbox.
Clients can retain mail or pass it to their model.

## Verify

```sh
git diff --check
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo clippy --workspace --all-targets --no-default-features --locked -- -D warnings
cargo test --workspace --locked
cargo test --locked -p outlook-web -- --ignored
cargo run --locked --no-default-features --quiet -- --demo
cargo run --locked -- --demo
```

The [runbook](docs/operations/runbook.md) covers offline UI checks, desktop
dependencies and live verification. Browser tests use disposable profiles.
See [AGENTS.md](AGENTS.md) for contribution boundaries, [CONTEXT.md](CONTEXT.md)
for mailbox vocabulary and the [documentation index](docs/README.md) for
architecture, contracts and plans.

## Attribution

Rusty Outlook is inspired by [Rusty Teams](https://github.com/danieldaeschle/rusty-teams)
by [@danieldaeschle](https://github.com/danieldaeschle), whose native Rust +
GPUI desktop architecture, isolated sign-in patterns and offline sync model
informed the early design (see [docs/context.md](docs/context.md)). Rusty
Outlook is an independent codebase and is not affiliated with or endorsed by
Rusty Teams or Microsoft.

## License

Licensed under the [MIT License](LICENSE).
