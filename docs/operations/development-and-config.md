# Development and configuration

## Local environment

Use current stable Rust, Cargo, rustfmt and Clippy. Run commands from the
repository root. Neither demo needs credentials or a browser. The default
build uses only the standard library and the local core crate. Cargo can need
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

The optional `desktop` feature builds GPUI with Wayland and X11 support.
Use a Linux graphical session with graphics drivers, system fonts and the
development libraries for Fontconfig, XKB Common and XKB Common X11.
For a smaller debug build, prefix desktop commands with
`CARGO_PROFILE_DEV_DEBUG=0`. After the initial build, use `--offline` before
the argument separator to prevent Cargo from contacting the registry.

An unknown option or extra argument prints usage to standard error and exits
unsuccessfully. The program does not create an application profile, access a
mailbox or persist messages. Cargo writes build artifacts under its target
directory.

## Workspace

| Package | Responsibility | Focused command |
|---|---|---|
| [rusty-outlook](../../crates/app/) | Launch, synthetic provider, terminal output and optional desktop reader | `cargo test --locked -p rusty-outlook` |
| [outlook-core](../../crates/core/) | Pure mailbox rules and tests | `cargo test --locked -p outlook-core` |

Commit `Cargo.lock` with intentional dependency changes. Use the
[repository checks](../../README.md#verify) before handoff. The
[CI definition](../../.github/workflows/ci.yaml) runs formatting, Clippy,
tests and the demo on pull requests or manual dispatch. It has no release job.

## Future runtime

The planned browser and cache components are described in the
[plan](../plan.md). Add configuration here when a setting exists, including
its default, scope, storage location and sign-out behavior.
