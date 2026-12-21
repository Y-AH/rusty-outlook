---
status: Accepted
date: 2026-12-21
---

# Move Outlook HTTP transport and token lifecycle into native Rust

Supersedes the browser-as-transport and browser-owned-persistence rules in
[ADR 0001](0001-native-client-and-browser-session.md),
[ADR 0004](0004-chromium-read-session.md),
[ADR 0006](0006-browser-inbox-previews.md),
[ADR 0010](0010-browser-application-authorization.md),
[ADR 0011](0011-desktop-mail.md) and
[ADR 0014](0014-live-content-retention.md).

## Context

The managed Chromium transport demonstrated live mailbox reads, folder counts,
read-state writes, drafts and attachments, but kept a full browser child
running for the entire session and still fell back to Microsoft sign-in on
restart. The [2026-12-21 observation](../contracts/outlook-web.md#oauth2-pkce-and-token-lifecycle-on-2026-12-21)
confirmed how Outlook Web itself maintains authorization:

- Interactive sign-in runs OAuth2 authorization code + PKCE (`S256`) on
  `login.microsoftonline.com` for Outlook's first-party web client ID
  (`9199bf20-a13f-4107-85dc-02114787ef48`) and sets a 90-day
  `ESTSAUTHPERSISTENT` session cookie on `.login.microsoftonline.com`.
- Token exchange and refresh POST directly to
  `login.microsoftonline.com/{common|organizations|<tenant>}/oauth2/v2.0/token`
  with `Origin: https://outlook.cloud.microsoft` and no `Cookie` header,
  returning an `access_token` (~25 hours) and a SPA `refresh_token` (~24-hour
  fixed window from the authorization code grant).
- `POST /owa/startupdata.ashx` accepts that Bearer token and sets the OWA
  routing/session cookies (`OWAAppIdType`, `luat`, `SuiteServiceProxyKey`,
  `UC`) via `Set-Cookie`.
- All examined `service.svc` reads and writes carry `Authorization: Bearer`
  without `X-OWA-CANARY`.

Keeping Chromium running merely to issue same-origin `fetch()` calls adds
process overhead, brittle CDP lifecycle management and unnecessary restart
prompts.

## Decision

1. **Native Rust HTTP transport.** Implement `Transport` directly in Rust
   using an HTTPS/HTTP2 client with system certificate verification, explicit
   timeouts, cooperative cancellation, no automatic redirect following on API
   calls, and an exact host allowlist (`outlook.cloud.microsoft`,
   `outlook.office.com`, `login.microsoftonline.com`, and when needed
   `attachments.office.net`). Replicate the observed browser headers
   (`Authorization`, `Origin`, `Referer`, `User-Agent`, `Sec-Fetch-*`,
   `Prefer`, `X-Req-Source`, `X-AnchorMailbox`, `X-OWA-SessionId`,
   `X-OWA-CorrelationId`, `X-Client-Version`) and maintain a scoped cookie jar
   updated from `Set-Cookie` responses.

2. **Rust-side response projection and bounds.** Enforce response byte limits,
   HTML budgets, attachment streaming caps (`Content-Disposition` check, 8 MiB
   ceiling), and protected/IRM item stripping directly in Rust. Retire the
   injected `read.js` script.

3. **Keyring-encrypted credential vault.** Persist the active session's OAuth
   tokens (`access_token`, `refresh_token`, expiries, tenant/origin/routing
   metadata) and scoped session cookies (`.login.microsoftonline.com` and
   Outlook host cookies) in an AEAD-encrypted file (`0600` inside a `0700`
   directory under `$XDG_DATA_HOME/rusty-outlook/`), written atomically and
   refusing symlinks. Store the random 32-byte encryption key only in the
   Linux OS keyring (Secret Service). Zeroize decrypted credentials on drop.
   Never log credentials or place them in SQLite. Real mailbox content remains
   memory-only under ADR 0014.

4. **Two-tier native token renewal.**
   - *Within 24 hours:* Refresh `access_token` via `grant_type=refresh_token`
     directly from Rust and atomically save the rotated token pair. On a
     single HTTP `401` for a read operation, refresh once and retry; never
     auto-retry a write.
   - *Past 24 hours (up to the `ESTSAUTHPERSISTENT` lifetime):* Attempt silent
     PKCE `authorize?prompt=none` from Rust using the stored Entra session
     cookies to obtain a fresh authorization code and new 24-hour refresh
     token. Fall back to interactive sign-in on `interaction_required`, claims
     challenges, revocation or non-redirect responses.

5. **Disposable sign-in-only Chromium.** Spawn Chromium only when the vault is
   absent or native renewal returns `InteractionRequired`. Rust owns the PKCE
   `code_verifier`/`state` parameters, opens Microsoft's `/authorize` flow in
   an ephemeral private Chromium directory, intercepts the final callback URL
   (`#code=...`) before Outlook Web scripts execute, reads the Entra cookies
   over CDP, and immediately terminates Chromium and deletes the temporary
   profile. Rust then performs the `authorization_code` exchange itself.

6. **Sign-out.** Local sign-out deletes the encrypted vault file, removes the
   OS keyring master key, and removes any legacy managed Chromium profile
   directory.

## Consequences

- Normal startups, background refreshes, reads, writes and transfers run
  entirely in Rust with zero idle browser process and prompt-free restarts
  while tokens or Entra session cookies remain valid.
- Credentials now cross into native Rust memory and an encrypted local file
  protected by the OS keyring. This trades Chromium profile isolation for
  native lifecycle control; malware running as the same user with keyring
  access could read either store.
- Interactive MFA, passkeys, Conditional Access step-up and token-protection
  policies can still require interactive sign-in; the client handles them by
  falling back cleanly to the disposable browser flow.
- TLS/HTTP2 acceptance by Exchange Online and Entra, silent `prompt=none`
  cookie renewal past 24 hours, and `GetFileAttachment` from Rust require live
  verification on an authorized account.
