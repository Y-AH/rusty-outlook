# Development and configuration

## Local environment

Use current stable Rust, Cargo, rustfmt and Clippy. Run commands from the
repository root. Neither demo needs credentials or a browser. The store
builds bundled SQLCipher with a C compiler and OpenSSL development headers and
libraries (`libssl-dev` on Debian/Ubuntu). Cargo can need
registry access for a fresh dependency cache.

```bash
rustc --version
cargo --version
cargo run --locked --offline -- --demo
```

## Executable

| Invocation | Behavior |
|---|---|
| `cargo run --quiet --locked` | Open the primary mailbox. |
| `cargo run --quiet --locked -- --help` | List supported options. |
| `cargo run --quiet --locked -- --version` | Print the workspace package version. |
| `cargo run --quiet --locked -- --demo` | Open an in-memory desktop fixture. |
| `cargo run --quiet --locked -- --demo showcase` | Open synthetic corporate mail and calendar without account access. |
| `cargo run --locked -- --demo mcp` | Simulate one Inbox arrival after a client subscribes. Follow the [OpenCode guide](mcp.md). |
| `cargo run --locked --no-default-features -- --demo` | Print two synthetic rows and exit. |
| `cargo run --locked -- --demo-persistent` | Create or reopen the first SQLite demo and display the Inbox. |
| `cargo run --locked -- --demo-persistent offline` | Read a previously saved synthetic mailbox. |
| `cargo run --locked -- --forget-demo` | Remove the first demo account. Append `switch` for the second. |
| `cargo run --locked -- --connect` | Compatibility alias for normal launch. |
| `cargo run --locked -- --sign-out` | Remove the locally managed profile when the reader is closed. |

The default `desktop` feature builds GPUI with Wayland and X11 support.
Use a Linux graphical session with graphics drivers, system fonts and the
development libraries for Fontconfig, XKB Common and XKB Common X11.
For a smaller debug build, prefix desktop commands with
`CARGO_PROFILE_DEV_DEBUG=0`. After the initial build, use `--offline` before
the argument separator to prevent Cargo from contacting the registry.

An unknown option or extra argument prints usage to standard error and exits
unsuccessfully. Only the [persistent demo](runbook.md#exercise-synthetic-storage)
stores synthetic mail. Its database is
`$XDG_STATE_HOME/rusty-outlook-demo/synthetic.sqlite3` or
`$HOME/.local/state/rusty-outlook-demo/synthetic.sqlite3`. The directory lock
prevents a second persistent launch or removal during use. Keep the directory
outside the checkout. The in-memory demo uses neither the database nor a
browser. Cargo writes build artifacts under its target directory.

The desktop feature includes the MCP listener. It binds only when enabled.
In normal operation Secret Service stores consent, identity, the access
token and a distinct event encryption key in a separate item. The worker
atomically replaces `$XDG_STATE_HOME/rusty-outlook/mcp-events-v1.cache`
under a private directory, falling back to `$HOME/.local/state` for the
state root. See [replay and retention](../contracts/mcp.md#restart-and-recovery).
Demos keep MCP credentials and events in memory. The OpenCode process reads `RUSTY_OUTLOOK_MCP_TOKEN` from its own environment.

## Workspace

| Package | Responsibility | Focused command |
|---|---|---|
| [rusty-outlook](../../crates/app/) | Launch, synthetic provider, terminal output, live worker and desktop application | `cargo test --locked -p rusty-outlook` |
| [outlook-core](../../crates/core/) | Pure mailbox rules and tests | `cargo test --locked -p outlook-core` |
| [outlook-store](../../crates/store/) | Synthetic SQLite migrations, protected mailbox cache and encrypted event journal | `cargo test --locked -p outlook-store` |
| [outlook-web](../../crates/web/) | Managed Chromium and typed Outlook Web operations | `cargo test --locked -p outlook-web` |

Commit `Cargo.lock` with intentional dependency changes. Use the
[repository checks](../../README.md#verify) before handoff. The
[CI definition](../../.github/workflows/ci.yaml) runs formatting, Clippy,
tests and the demo on pull requests or manual dispatch. It has no release job.

## Native Rust HTTP transport and sign-in browser

Under [ADR 0016](../adr/0016-native-rust-http-and-token-vault.md), all runtime
Outlook API calls and OAuth2 token refreshes run directly in Rust on Tokio
(`reqwest` + `rustls` with system and webpki roots, HTTP/2, system proxy,
no automatic redirects).

Credentials and scoped session cookies are stored in
`$XDG_DATA_HOME/rusty-outlook/session.vault` (or
`$HOME/.local/share/rusty-outlook/session.vault`), encrypted with
ChaCha20-Poly1305 using a 32-byte key held in the Linux Secret Service keyring
(`oo7`). The bounded live mailbox cache uses its own keyring key and a separate
SQLCipher database in `$XDG_STATE_HOME/rusty-outlook/mailbox.sqlite3` (or
`$HOME/.local/state/rusty-outlook/mailbox.sqlite3`). The synthetic demo uses a
different state directory and never opens the live cache.

Chromium (`/usr/bin/google-chrome`, `/usr/bin/chromium` or
`/usr/bin/chromium-browser`) is launched **only** for interactive Microsoft
sign-in/MFA inside an ephemeral private directory, captures the PKCE callback
URL and Entra cookies over a private CDP pipe, and exits immediately while
deleting the temporary profile. Local sign-out (`--sign-out`) deletes the
vault file, removes the keyring key and removes any legacy managed profile.

The native transport checks the [earlier token deadline](../contracts/outlook-web.md#native-token-renewal)
at startup and before sending requests, including the idle identity check.
HTTP 401 or 440 on a read can trigger forced renewal and one retry. Writes
never auto-retry. Request timeouts are 20 seconds for
ordinary operations, 30 seconds for `StartupData` and 120 seconds for
attachment transfers, with cooperative cancellation.
GPUI requests a refresh every 90 seconds when idle. See the
[runbook](runbook.md#check-normal-startup) before connecting.
