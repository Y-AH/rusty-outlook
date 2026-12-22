---
status: Accepted
date: 2026-12-21
---

# Encrypt live mailbox snapshots for offline access

The file format and key lifecycle are amended by
[ADR 0020](0020-sqlcipher-mailbox-cache.md).

Amends [ADR 0002](0002-mailbox-cache-and-sync.md) and
[ADR 0014](0014-live-content-retention.md).

## Context

ADR 0014 kept live mailbox content strictly in memory until a protected local
storage design existed covering confidentiality at rest, WAL/journal residue,
retention bounds, account binding and sign-out cleanup. Ordinary SQLite files
leave plaintext metadata and WAL frames on disk.

## Decision

1. **AEAD-encrypted atomic cache.** Persist the bounded live `Mailbox`
   snapshot (folders, rows, flags, categories, checkpoints and retained
   threads within ADR 0014's 32-thread / 32 MiB budget) to
   `$XDG_STATE_HOME/rusty-outlook/mailbox.cache` (`0600` file inside a `0700`
   directory, refusing symlinks) using ChaCha20-Poly1305 with a `ROCH\x01`
   versioned AAD header and random 96-bit nonce.
2. **Separate OS-keyring key.** Store the random 32-byte encryption key in
   Linux Secret Service (`oo7`) under `("application", "rusty-outlook"),
   ("cache", "v1")`, distinct from the credential vault key in ADR 0016, and
   cache it in memory (`Zeroizing`) for the lifetime of the cache handle.
   Never store credentials inside `mailbox.cache`.
3. **Offline fallback and account isolation.** When live connection fails with
   `Error::Offline`, load and publish the verified encrypted cache in
   read-only offline mode (`Offline · Cached mailbox`). Keep synthetic demo
   SQLite storage separate.
4. **Cleanup on sign-out or revocation.** Delete `mailbox.cache` and its
   keyring key on local sign-out (`--sign-out` or **Sign out locally**) and on
   terminal `Expired`, `AccessDenied` or `Identity` failures.

## Consequences

- Previously synced folders, conversation rows and opened threads remain
  readable when offline without leaving plaintext mail or SQLite WAL files on
  disk.
- Tampered ciphertext or a missing keyring key fails closed.
- Local full-text search across offline cached threads still operates purely
  in memory over the decrypted bounded snapshot.
