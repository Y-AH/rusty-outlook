# Rusty Outlook runbook

## Check the offline demo

1. Run `cargo run --offline --quiet --locked -- --demo` at the repository root.
2. Compare the result with the expected synthetic output below.
3. Run `cargo test --locked -p outlook-core unread` if the second row changes.
   Its two unread messages are outside the selected folder.

```text
Rusty Outlook | Demo inbox
Unread  Design review
Read    Lunch plans
```

## Diagnose a local verification failure

1. Check `git status --short --branch`, `rustc --version` and `cargo --version`.
   Compare them with the [development environment](development-and-config.md).
2. For an unavailable component, inspect `rustup component list --installed`.
   The verification commands use rustfmt and Clippy.
3. If `--locked` fails, inspect `git diff -- Cargo.toml Cargo.lock crates/`
   for an intentional dependency change. The initial build uses no external
   crates.
4. Reproduce a mailbox rule failure with `cargo test --locked -p outlook-core`.
   Keep the failing input synthetic and rerun the [workspace checks](../../README.md#verify).

## Investigate a protocol mismatch

1. Identify the expected behavior in the [operation matrix](../contracts/outlook-web.md)
   and compare the capture date with the script build.
2. Determine whether the mismatch concerns a request, an individual response,
   cached state or presentation. A successful HTTP status alone is insufficient.
3. Reproduce the smallest relevant difference in a synthetic test. Use the
   [capture plan](../research/capture-plan.md) only if a specific gap remains.
4. Update the contract, the affected tests and the [tracker](../tracker.md)
   together. Record remaining uncertainty in [open questions](../open-questions.md).

## Check a proposed commit

Run `git diff --cached --check` and `git diff --cached --stat`, then review the
staged patch for credentials, mailbox data and unrelated changes. If a private
capture is staged, remove that path from the index with `git rm --cached -- <path>`
and confirm the local file still exists outside version control.
