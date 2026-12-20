# Development and configuration

## Local environment

Use current stable Rust, Cargo, rustfmt and Clippy. Run commands from the
repository root. Neither demo needs credentials or a browser. The store
builds bundled SQLite with a C compiler. Cargo can need
registry access for a fresh dependency cache.

```bash
rustc --version
cargo --version
cargo run --locked --offline -- --demo
```

## Executable

| Invocation | Behavior |
|---|---|
| `cargo run --quiet --locked` | Print usage. |
| `cargo run --quiet --locked -- --help` | List supported options. |
| `cargo run --quiet --locked -- --version` | Print the workspace package version. |
| `cargo run --quiet --locked -- --demo` | Print two synthetic conversation rows and exit. |
| `cargo run --locked --features desktop -- --demo` | Open the GPUI reader with the same synthetic mailbox. |
| `cargo run --locked -- --demo-persistent` | Create or reopen the first SQLite demo and print the Inbox. |
| `cargo run --locked --features desktop -- --demo-persistent offline` | Read a previously saved synthetic mailbox. |
| `cargo run --locked -- --forget-demo` | Remove the first demo account. Append `switch` for the second. |
| `cargo run --locked --features desktop -- --connect` | Start the experimental primary-mailbox reader and managed sign-in. |
| `cargo run --locked --features desktop -- --sign-out` | Remove the locally managed profile when the reader is closed. |

The optional `desktop` feature builds GPUI with Wayland and X11 support.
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

## Workspace

| Package | Responsibility | Focused command |
|---|---|---|
| [rusty-outlook](../../crates/app/) | Launch, synthetic provider, terminal output, live worker and optional desktop reader | `cargo test --locked -p rusty-outlook` |
| [outlook-core](../../crates/core/) | Pure mailbox rules and tests | `cargo test --locked -p outlook-core` |
| [outlook-store](../../crates/store/) | Synthetic SQLite migrations and scoped snapshots | `cargo test --locked -p outlook-store` |
| [outlook-web](../../crates/web/) | Managed Chromium and read-only Outlook Web requests | `cargo test --locked -p outlook-web` |

Commit `Cargo.lock` with intentional dependency changes. Use the
[repository checks](../../README.md#verify) before handoff. The
[CI definition](../../.github/workflows/ci.yaml) runs formatting, Clippy,
tests and the demo on pull requests or manual dispatch. It has no release job.

## Managed browser

On Linux the live feature selects the first installed executable from
`/usr/bin/google-chrome`, `/usr/bin/chromium` and `/usr/bin/chromium-browser`.
It uses a visible sandboxed child and private pipe. GPU acceleration is off
for that browser after a renderer failure on the development machine.
No external debug endpoint, existing browser profile or authentication input
can be supplied. Managed browser or account policies may prevent this flow.

The browser owns sign-in state under `$XDG_DATA_HOME/rusty-outlook/chromium`
or `$HOME/.local/share/rusty-outlook/chromium` when the data home is unset
or relative. Keep the data home outside the checkout. The parent and profile
directories are private. The parent is locked while in use. Unmarked existing
profiles, symlinks, broad permissions and surviving Chromium singleton locks
are rejected. Revalidate the lock directory and the profile against both
open handles and private permissions before launch or removal. A lost target
or interrupted pipe is terminal. Leave surviving locks in place.
Closing retains the browser's own state. Local sign-out removes
the marked profile after shutdown. No real mail is intentionally cached.

The isolated service uses a 20-second fetch timeout. The browser startup
response wait is bounded at 30 seconds. Interactive navigation can wait
up to 15 minutes. When idle the worker checks browser liveness every three
seconds and rechecks the account after two minutes. A failed identity or liveness check clears
the view. A failed guarded recheck closes the session because navigation
invalidates the previous browser context. Independent manual reads can retry
twice on transient failure and show stale data. A browser command timeout
closes the pipe because the operation could still be outstanding. An
unavailable optional read stays disabled until a new session.
Throttling does not trigger automatic retry. See the
[runbook](runbook.md#check-the-experimental-connection) before connecting.
