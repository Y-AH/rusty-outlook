# Development and configuration

## Local environment

Use stable Rust with edition 2024 support, Cargo, rustfmt and Clippy.
The initial workspace uses the standard library and one path dependency.
Run commands from the repository root. No credentials or environment
configuration are required for the demo.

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

An unknown option or extra argument prints usage to standard error and exits
unsuccessfully. The program does not create an application profile, access a
mailbox or persist messages. Cargo writes build artifacts under its target
directory.

## Workspace

| Package | Responsibility | Focused command |
|---|---|---|
| [rusty-outlook](../../crates/app/) | Command-line entry point and synthetic demo | `cargo run --locked -p rusty-outlook -- --demo` |
| [outlook-core](../../crates/core/) | Pure mailbox rules and tests | `cargo test --locked -p outlook-core` |

Commit `Cargo.lock` with intentional dependency changes. Use the
[repository checks](../../README.md#verify) before handoff. The
[CI definition](../../.github/workflows/ci.yaml) runs formatting, Clippy,
tests and the demo on pull requests or manual dispatch. It has no release job.

## Future runtime

The proposed desktop, browser and cache components are described in the
[plan](../plan.md). Add configuration here when a setting exists, including
its default, scope, storage location and sign-out behavior.
