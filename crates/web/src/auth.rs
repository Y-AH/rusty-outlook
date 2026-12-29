//! Native Rust OAuth2 PKCE + token refresh + silent cookie renewal on Tokio.
//! Implements ADR 0016's two-tier token lifecycle without keeping Chromium alive.

use base64::prelude::*;
use reqwest::{
    Client, StatusCode,
    header::{ACCEPT, CONTENT_TYPE, COOKIE, LOCATION, ORIGIN, SET_COOKIE, USER_AGENT},
};
use ring::{
    digest::{SHA256, digest},
    rand::{SecureRandom, SystemRandom},
};
use serde::Deserialize;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use url::Url;
use zeroize::Zeroize;

use crate::{Error, Result, vault::VaultState};

pub(crate) const CLIENT_ID: &str = "9199bf20-a13f-4107-85dc-02114787ef48";
pub(crate) const DEFAULT_OUTLOOK_ORIGIN: &str = "https://outlook.cloud.microsoft";
pub(crate) const DEFAULT_LOGIN_ORIGIN: &str = "https://login.microsoftonline.com";
pub(crate) const REDIRECT_URI: &str = "https://outlook.cloud.microsoft/mail/";
pub(crate) const REFRESH_REDIRECT_URI: &str =
    "https://outlook.cloud.microsoft/mail/oauthRedirect.html";
pub(crate) const OWA_SCOPE: &str =
    "https://outlook.office.com/.default openid profile offline_access";
pub(crate) const DEFAULT_USER_AGENT: &str = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

const RENEWAL_LEEWAY_SECS: i64 = 300;
const MIN_REFRESH_LIFE_SECS: i64 = 60;
const EARLY_RETRY_SECS: i64 = 120;
const DEFAULT_REFRESH_TTL_SECS: i64 = 86_400;
const AUTH_TIMEOUT: Duration = Duration::from_secs(20);
const MAX_SILENT_HOPS: usize = 5;

pub(crate) fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

pub(crate) struct Pkce {
    pub(crate) verifier: String,
    pub(crate) challenge: String,
    pub(crate) state: String,
    pub(crate) nonce: String,
}

impl Drop for Pkce {
    fn drop(&mut self) {
        self.verifier.zeroize();
        self.state.zeroize();
        self.nonce.zeroize();
    }
}

impl Pkce {
    pub(crate) fn generate() -> Result<Self> {
        let rng = SystemRandom::new();
        let mut verifier_raw = [0u8; 48];
        let mut state_raw = [0u8; 24];
        let mut nonce_raw = [0u8; 24];
        rng.fill(&mut verifier_raw).map_err(|_| Error::Protocol)?;
        rng.fill(&mut state_raw).map_err(|_| Error::Protocol)?;
        rng.fill(&mut nonce_raw).map_err(|_| Error::Protocol)?;
        let verifier = BASE64_URL_SAFE_NO_PAD.encode(verifier_raw);
        let challenge = BASE64_URL_SAFE_NO_PAD.encode(digest(&SHA256, verifier.as_bytes()));
        let state = BASE64_URL_SAFE_NO_PAD.encode(state_raw);
        let nonce = BASE64_URL_SAFE_NO_PAD.encode(nonce_raw);
        verifier_raw.zeroize();
        state_raw.zeroize();
        nonce_raw.zeroize();
        Ok(Self {
            verifier,
            challenge,
            state,
            nonce,
        })
    }

    pub(crate) fn authorize_url(
        &self,
        login_origin: &str,
        tenant: &str,
        redirect_uri: &str,
        prompt: Option<&str>,
        login_hint: Option<&str>,
    ) -> Result<Url> {
        let mut url = Url::parse(&format!("{login_origin}/{tenant}/oauth2/v2.0/authorize"))
            .map_err(|_| Error::Protocol)?;
        {
            let mut q = url.query_pairs_mut();
            q.append_pair("client_id", CLIENT_ID);
            q.append_pair("scope", OWA_SCOPE);
            q.append_pair("redirect_uri", redirect_uri);
            q.append_pair("response_type", "code");
            q.append_pair("response_mode", "fragment");
            q.append_pair("code_challenge", &self.challenge);
            q.append_pair("code_challenge_method", "S256");
            q.append_pair("state", &self.state);
            q.append_pair("nonce", &self.nonce);
            q.append_pair("client_info", "1");
            if let Some(prompt) = prompt {
                q.append_pair("prompt", prompt);
            }
            if let Some(hint) = login_hint
                && !hint.trim().is_empty()
            {
                q.append_pair("login_hint", hint.trim());
            }
        }
        Ok(url)
    }
}

pub(crate) fn parse_callback(url: &Url, expected_state: &str) -> Result<String> {
    let mut code = None;
    let mut state = None;
    let mut error = None;
    let params = url.query_pairs().chain(url::form_urlencoded::parse(
        url.fragment().unwrap_or_default().as_bytes(),
    ));
    for (k, v) in params {
        match k.as_ref() {
            "code" if !v.is_empty() => code = Some(v.into_owned()),
            "state" if !v.is_empty() => state = Some(v.into_owned()),
            "error" if !v.is_empty() => error = Some(v.into_owned()),
            _ => (),
        }
    }
    if let Some(err) = error {
        return Err(match err.as_str() {
            "access_denied" => Error::AccessDenied,
            "interaction_required" | "login_required" | "consent_required" => {
                Error::InteractionRequired
            }
            _ => Error::Expired,
        });
    }
    if state.as_deref() != Some(expected_state) {
        return Err(Error::Identity);
    }
    code.ok_or(Error::Protocol)
}

#[derive(Default)]
pub(crate) struct JwtHints {
    pub(crate) tenant_id: Option<String>,
    pub(crate) address: Option<String>,
}

/// Inspect unverified JWT payload claims strictly for routing hints (tenant GUID,
/// login hint). Primary mailbox identity is always verified via StartupData.
pub(crate) fn jwt_hints(token: &str) -> JwtHints {
    let Some(payload) = token.split('.').nth(1) else {
        return JwtHints::default();
    };
    let Ok(bytes) = BASE64_URL_SAFE_NO_PAD.decode(payload) else {
        return JwtHints::default();
    };
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
        return JwtHints::default();
    };
    let tenant_id = value["tid"]
        .as_str()
        .filter(|s| valid_guid(s))
        .map(String::from);
    let address = ["upn", "preferred_username", "unique_name"]
        .into_iter()
        .find_map(|key| value[key].as_str())
        .filter(|s| s.contains('@') && !s.chars().any(char::is_whitespace))
        .map(String::from);
    JwtHints { tenant_id, address }
}

fn valid_guid(value: &str) -> bool {
    value.len() == 36
        && value.bytes().enumerate().all(|(i, b)| match i {
            8 | 13 | 18 | 23 => b == b'-',
            _ => b.is_ascii_hexdigit(),
        })
        && value != "00000000-0000-0000-0000-000000000000"
}

#[derive(Deserialize)]
struct TokenReply {
    access_token: String,
    refresh_token: Option<String>,
    expires_in: i64,
    refresh_token_expires_in: Option<i64>,
}

#[derive(Deserialize)]
struct TokenErrorReply {
    error: Option<String>,
}

pub(crate) struct OAuthClient {
    pub(crate) login_origin: String,
    pub(crate) redirect_uri: String,
    pub(crate) refresh_redirect_uri: String,
}

impl Default for OAuthClient {
    fn default() -> Self {
        Self {
            login_origin: DEFAULT_LOGIN_ORIGIN.into(),
            redirect_uri: REDIRECT_URI.into(),
            refresh_redirect_uri: REFRESH_REDIRECT_URI.into(),
        }
    }
}

pub(crate) struct CodeGrant<'a> {
    pub(crate) tenant: &'a str,
    pub(crate) code: &'a str,
    pub(crate) verifier: &'a str,
    pub(crate) origin: &'a str,
    pub(crate) user_agent: &'a str,
}

impl OAuthClient {
    pub(crate) async fn exchange_code(
        &self,
        http: &Client,
        grant: CodeGrant<'_>,
        now: i64,
    ) -> Result<VaultState> {
        let url = format!("{}/{}/oauth2/v2.0/token", self.login_origin, grant.tenant);
        let form = [
            ("client_id", CLIENT_ID),
            ("scope", OWA_SCOPE),
            ("code", grant.code),
            ("redirect_uri", self.redirect_uri.as_str()),
            ("grant_type", "authorization_code"),
            ("code_verifier", grant.verifier),
            ("client_info", "1"),
        ];
        let reply = self
            .post_token(http, &url, grant.origin, grant.user_agent, &form)
            .await?;
        let refresh_token = reply.refresh_token.ok_or(Error::Protocol)?;
        let hints = jwt_hints(&reply.access_token);
        let anchor_mailbox = hints.address.as_ref().map(|addr| format!("smtp:{addr}"));
        Ok(VaultState {
            origin: grant.origin.to_owned(),
            tenant_id: hints.tenant_id,
            address: hints.address,
            primary_mailbox: None,
            access_token: reply.access_token,
            access_expires_at: now.saturating_add(reply.expires_in.max(0)),
            refresh_token,
            refresh_expires_at: now.saturating_add(
                reply
                    .refresh_token_expires_in
                    .unwrap_or(DEFAULT_REFRESH_TTL_SECS)
                    .max(0),
            ),
            early_refresh_after: 0,
            anchor_mailbox,
            owa_session_id: Some(uuid::Uuid::new_v4().to_string()),
            client_version: None,
            user_agent: Some(grant.user_agent.to_owned()),
            cookies: Vec::new(),
        })
    }

    pub(crate) async fn refresh(
        &self,
        http: &Client,
        state: &mut VaultState,
        now: i64,
    ) -> Result<()> {
        if state.refresh_token.is_empty() {
            return Err(Error::InteractionRequired);
        }
        let tenant = state.tenant_id.as_deref().unwrap_or("organizations");
        let url = format!("{}/{tenant}/oauth2/v2.0/token", self.login_origin);
        let ua = state.user_agent.as_deref().unwrap_or(DEFAULT_USER_AGENT);
        let form = [
            ("client_id", CLIENT_ID),
            ("scope", OWA_SCOPE),
            ("grant_type", "refresh_token"),
            ("refresh_token", state.refresh_token.as_str()),
            ("redirect_uri", self.refresh_redirect_uri.as_str()),
            ("client_info", "1"),
        ];
        let reply = self
            .post_token(http, &url, &state.origin, ua, &form)
            .await?;
        let hints = jwt_hints(&reply.access_token);
        if state.tenant_id.is_none() {
            state.tenant_id = hints.tenant_id;
        }
        if state.address.is_none() {
            state.address = hints.address;
        }
        state.access_token = reply.access_token;
        state.access_expires_at = now.saturating_add(reply.expires_in.max(0));
        if let Some(rt) = reply.refresh_token
            && !rt.is_empty()
        {
            state.refresh_token = rt;
        }
        if let Some(rt_exp) = reply.refresh_token_expires_in {
            // Rotation inherits the SPA grant's fixed deadline. Only a new
            // authorization code can start another window.
            state.refresh_expires_at = state
                .refresh_expires_at
                .min(now.saturating_add(rt_exp.max(0)));
        }
        if now.saturating_add(RENEWAL_LEEWAY_SECS) >= state.refresh_expires_at {
            state.early_refresh_after = state.refresh_expires_at;
        }
        Ok(())
    }

    /// Tier-2 renewal past the 24h SPA refresh-token cap using the stored 90-day
    /// Entra session cookies (`ESTSAUTHPERSISTENT` / `ESTSAUTH`).
    pub(crate) async fn silent_renew(
        &self,
        http: &Client,
        state: &mut VaultState,
        now: i64,
    ) -> Result<()> {
        let tenant = state
            .tenant_id
            .clone()
            .unwrap_or_else(|| "organizations".into());
        let pkce = Pkce::generate()?;
        let mut next_url = pkce.authorize_url(
            &self.login_origin,
            &tenant,
            &self.redirect_uri,
            Some("none"),
            state.address.as_deref(),
        )?;
        if state.cookie_header_for(&next_url, now).is_none() {
            return Err(Error::InteractionRequired);
        }
        let login_base = Url::parse(&self.login_origin).map_err(|_| Error::Protocol)?;
        let callback_base = Url::parse(&self.redirect_uri).map_err(|_| Error::Protocol)?;
        let ua = state
            .user_agent
            .as_deref()
            .unwrap_or(DEFAULT_USER_AGENT)
            .to_owned();

        let code = 'hops: {
            for _ in 0..MAX_SILENT_HOPS {
                let mut req = http
                    .get(next_url.clone())
                    .timeout(AUTH_TIMEOUT)
                    .header(USER_AGENT, &ua)
                    .header(
                        ACCEPT,
                        "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8",
                    );
                if let Some(cookie) = state.cookie_header_for(&next_url, now) {
                    req = req.header(COOKIE, cookie);
                }
                let resp = req.send().await.map_err(|_| Error::Offline)?;
                if let Some(host) = next_url.host_str() {
                    for header in resp.headers().get_all(SET_COOKIE) {
                        if let Ok(text) = header.to_str() {
                            state.apply_set_cookie(host, text, now);
                        }
                    }
                }
                if !resp.status().is_redirection() {
                    return Err(Error::InteractionRequired);
                }
                let Some(loc) = resp.headers().get(LOCATION).and_then(|v| v.to_str().ok()) else {
                    return Err(Error::InteractionRequired);
                };
                let target = next_url.join(loc).map_err(|_| Error::Protocol)?;
                if target.origin() == callback_base.origin()
                    && target.path() == callback_base.path()
                {
                    break 'hops parse_callback(&target, &pkce.state)?;
                }
                if target.origin() == login_base.origin() {
                    next_url = target;
                    continue;
                }
                return Err(Error::InteractionRequired);
            }
            return Err(Error::InteractionRequired);
        };

        let mut fresh = self
            .exchange_code(
                http,
                CodeGrant {
                    tenant: &tenant,
                    code: &code,
                    verifier: &pkce.verifier,
                    origin: &state.origin,
                    user_agent: &ua,
                },
                now,
            )
            .await?;
        state.access_token = std::mem::take(&mut fresh.access_token);
        state.access_expires_at = fresh.access_expires_at;
        state.refresh_token = std::mem::take(&mut fresh.refresh_token);
        state.refresh_expires_at = fresh.refresh_expires_at;
        state.early_refresh_after = fresh.early_refresh_after;
        if state.tenant_id.is_none() {
            state.tenant_id = fresh.tenant_id.take();
        }
        if state.address.is_none() {
            state.address = fresh.address.take();
        }
        Ok(())
    }

    /// Returns true when credentials or the renewal schedule need saving.
    pub(crate) async fn ensure_access_token(
        &self,
        http: &Client,
        state: &mut VaultState,
        force: bool,
        now: i64,
    ) -> Result<bool> {
        let horizon = now.saturating_add(RENEWAL_LEEWAY_SECS);
        let needs_access =
            force || state.access_token.is_empty() || horizon >= state.access_expires_at;
        let can_refresh = !state.refresh_token.is_empty()
            && now.saturating_add(MIN_REFRESH_LIFE_SECS) < state.refresh_expires_at;
        let refresh_due =
            can_refresh && horizon >= state.refresh_expires_at && now >= state.early_refresh_after;
        if !needs_access && !refresh_due {
            return Ok(false);
        }
        if can_refresh {
            match self.refresh(http, state, now).await {
                Ok(()) => return Ok(true),
                // A speculative refresh must not make a usable access token
                // depend on the token endpoint. Mandatory renewals and forced
                // retries after a service rejection always bypass this delay.
                Err(Error::Offline | Error::Http(429)) if !needs_access => {
                    state.early_refresh_after = now.saturating_add(EARLY_RETRY_SECS);
                    return Ok(true);
                }
                Err(Error::InteractionRequired | Error::Expired) if !needs_access => {
                    state.early_refresh_after = state.refresh_expires_at;
                    return Ok(true);
                }
                Err(Error::InteractionRequired) => (),
                Err(err) => return Err(err),
            }
        }
        self.silent_renew(http, state, now).await?;
        Ok(true)
    }

    async fn post_token(
        &self,
        http: &Client,
        url: &str,
        origin: &str,
        user_agent: &str,
        form: &[(&str, &str)],
    ) -> Result<TokenReply> {
        let mut body = url::form_urlencoded::Serializer::new(String::new());
        for (k, v) in form {
            body.append_pair(k, v);
        }
        let encoded = body.finish();
        let resp = http
            .post(url)
            .timeout(AUTH_TIMEOUT)
            .header(ORIGIN, origin)
            .header(USER_AGENT, user_agent)
            .header(ACCEPT, "application/json")
            .header(
                CONTENT_TYPE,
                "application/x-www-form-urlencoded;charset=utf-8",
            )
            .body(encoded)
            .send()
            .await
            .map_err(|_| Error::Offline)?;
        let code = resp.status();
        let bytes = resp.bytes().await.map_err(|_| Error::Offline)?;
        if code == StatusCode::OK {
            let parsed: TokenReply = serde_json::from_slice(&bytes).map_err(|_| Error::Protocol)?;
            if parsed.access_token.is_empty() || parsed.expires_in <= 0 {
                return Err(Error::Protocol);
            }
            return Ok(parsed);
        }
        if code.is_server_error() || code == StatusCode::REQUEST_TIMEOUT {
            return Err(Error::Offline);
        }
        if code == StatusCode::TOO_MANY_REQUESTS {
            return Err(Error::Http(429));
        }
        if let Ok(err) = serde_json::from_slice::<TokenErrorReply>(&bytes) {
            return Err(match err.error.as_deref() {
                Some("access_denied" | "unauthorized_client") => Error::AccessDenied,
                Some(
                    "invalid_grant"
                    | "interaction_required"
                    | "login_required"
                    | "consent_required",
                ) => Error::InteractionRequired,
                _ => Error::Expired,
            });
        }
        Err(Error::Expired)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vault::StoredCookie;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    fn fake_jwt(tid: &str, upn: &str) -> String {
        let h = BASE64_URL_SAFE_NO_PAD.encode(r#"{"alg":"none"}"#);
        let p = BASE64_URL_SAFE_NO_PAD.encode(format!(r#"{{"tid":"{tid}","upn":"{upn}"}}"#));
        format!("{h}.{p}.sig")
    }

    async fn spawn_mock(
        responses: Vec<(&'static str, String)>,
    ) -> (String, tokio::task::JoinHandle<Vec<String>>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let handle = tokio::spawn(async move {
            let mut recorded = Vec::new();
            for (status_line, extra_and_body) in responses {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut buf = vec![0u8; 8192];
                let n = stream.read(&mut buf).await.unwrap();
                recorded.push(String::from_utf8_lossy(&buf[..n]).into_owned());
                let reply =
                    format!("HTTP/1.1 {status_line}\r\nConnection: close\r\n{extra_and_body}");
                stream.write_all(reply.as_bytes()).await.unwrap();
            }
            recorded
        });
        (base, handle)
    }

    // A pre-upgrade vault from a grant where access outlives refresh.
    fn renewal_fixture(base: String, now: i64) -> (OAuthClient, Client, VaultState) {
        let oauth = OAuthClient {
            login_origin: base,
            ..OAuthClient::default()
        };
        let http = Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap();
        let state = serde_json::from_value(serde_json::json!({
            "origin": DEFAULT_OUTLOOK_ORIGIN,
            "access_token": "access",
            "access_expires_at": now + 90_071,
            "refresh_token": "refresh",
            "refresh_expires_at": now + 86_400,
        }))
        .unwrap();
        (oauth, http, state)
    }

    #[tokio::test]
    async fn refresh_first_rotates_once_and_keeps_the_original_spa_deadline_across_restart() {
        let now = 1_800_000_000;
        let body = r#"{"access_token":"new","refresh_token":"rotated","expires_in":3600,"refresh_token_expires_in":86400}"#;
        let (base, requests) = spawn_mock(vec![(
            "200 OK",
            format!("Content-Length: {}\r\n\r\n{body}", body.len()),
        )])
        .await;
        let (oauth, http, mut state) = renewal_fixture(base, now);
        let deadline = state.refresh_expires_at;
        let due = deadline - RENEWAL_LEEWAY_SECS;
        assert!(
            !oauth
                .ensure_access_token(&http, &mut state, false, due - 1)
                .await
                .unwrap()
        );
        assert!(
            oauth
                .ensure_access_token(&http, &mut state, false, due)
                .await
                .unwrap()
        );
        assert_eq!(state.access_token, "new");
        assert_eq!(state.refresh_token, "rotated");
        assert_eq!(state.access_expires_at, due + 3600);
        assert_eq!(state.refresh_expires_at, deadline);
        assert!(requests.await.unwrap()[0].contains("grant_type=refresh_token"));

        let mut restored: VaultState =
            serde_json::from_slice(&serde_json::to_vec(&state).unwrap()).unwrap();
        for t in [due + 1, due + 120, deadline, deadline + 1] {
            assert!(
                !oauth
                    .ensure_access_token(&http, &mut restored, false, t)
                    .await
                    .unwrap()
            );
        }
        assert_eq!(
            oauth
                .ensure_access_token(&http, &mut restored, false, due + 3600)
                .await,
            Err(Error::InteractionRequired)
        );
    }

    #[tokio::test]
    async fn early_refresh_backs_off_and_forced_renewal_still_uses_the_rotated_token() {
        let now = 1_800_000_000;
        let body = r#"{"access_token":"new","refresh_token":"rotated","expires_in":3600,"refresh_token_expires_in":125}"#;
        let (base, requests) = spawn_mock(vec![
            ("429 Too Many Requests", "Content-Length: 0\r\n\r\n".into()),
            (
                "200 OK",
                format!("Content-Length: {}\r\n\r\n{body}", body.len()),
            ),
            ("400 Bad Request", "Content-Length: 0\r\n\r\n".into()),
        ])
        .await;
        let (oauth, http, mut state) = renewal_fixture(base, now);
        let deadline = state.refresh_expires_at;
        let due = deadline - RENEWAL_LEEWAY_SECS;
        assert!(
            oauth
                .ensure_access_token(&http, &mut state, false, due)
                .await
                .unwrap()
        );
        assert_eq!(state.access_token, "access");
        assert!(
            !oauth
                .ensure_access_token(&http, &mut state, false, due + 5)
                .await
                .unwrap()
        );
        let retry = due + EARLY_RETRY_SECS;
        assert!(
            oauth
                .ensure_access_token(&http, &mut state, false, retry)
                .await
                .unwrap()
        );
        assert_eq!(state.refresh_expires_at, retry + 125);
        assert!(state.refresh_expires_at < deadline);
        assert_eq!(state.access_token, "new");
        assert_eq!(
            oauth
                .ensure_access_token(&http, &mut state, true, retry + 1)
                .await,
            Err(Error::Expired)
        );
        assert!(requests.await.unwrap()[2].contains("refresh_token=rotated"));
    }

    #[tokio::test]
    async fn unusable_refresh_does_not_end_healthy_access_or_hide_mandatory_sign_in() {
        let now = 1_800_000_000;
        let body = r#"{"error":"invalid_grant"}"#;
        let (base, requests) = spawn_mock(vec![(
            "400 Bad Request",
            format!("Content-Length: {}\r\n\r\n{body}", body.len()),
        )])
        .await;
        let (oauth, http, mut state) = renewal_fixture(base, now);
        let mut resumed = state.clone();
        let deadline = state.refresh_expires_at;
        let due = deadline - RENEWAL_LEEWAY_SECS;
        assert!(
            oauth
                .ensure_access_token(&http, &mut state, false, due)
                .await
                .unwrap()
        );
        assert_eq!(requests.await.unwrap().len(), 1);
        assert_eq!(state.access_token, "access");
        assert!(
            !oauth
                .ensure_access_token(&http, &mut state, false, due + 1)
                .await
                .unwrap()
        );
        for t in [deadline - MIN_REFRESH_LIFE_SECS, deadline + 1] {
            assert!(
                !oauth
                    .ensure_access_token(&http, &mut resumed, false, t)
                    .await
                    .unwrap()
            );
        }
        let access_due = state.access_expires_at - RENEWAL_LEEWAY_SECS;
        assert_eq!(
            oauth
                .ensure_access_token(&http, &mut state, false, access_due)
                .await,
            Err(Error::InteractionRequired)
        );
    }

    #[tokio::test]
    async fn early_refresh_respects_an_explicit_access_denial() {
        let now = 1_800_000_000;
        let body = r#"{"error":"access_denied"}"#;
        let (base, requests) = spawn_mock(vec![(
            "403 Forbidden",
            format!("Content-Length: {}\r\n\r\n{body}", body.len()),
        )])
        .await;
        let (oauth, http, mut state) = renewal_fixture(base, now);
        let due = state.refresh_expires_at - RENEWAL_LEEWAY_SECS;
        assert_eq!(
            oauth
                .ensure_access_token(&http, &mut state, false, due)
                .await,
            Err(Error::AccessDenied)
        );
        assert_eq!(requests.await.unwrap().len(), 1);
    }

    #[test]
    fn pkce_challenge_matches_sha256_and_callback_validates_state() {
        let pkce = Pkce::generate().unwrap();
        assert_eq!(pkce.verifier.len(), 64);
        assert_eq!(
            pkce.challenge,
            BASE64_URL_SAFE_NO_PAD.encode(digest(&SHA256, pkce.verifier.as_bytes()))
        );
        let ok = Url::parse(&format!(
            "https://outlook.cloud.microsoft/mail/#code=abc123&state={}",
            pkce.state
        ))
        .unwrap();
        assert_eq!(parse_callback(&ok, &pkce.state).unwrap(), "abc123");

        let bad_state =
            Url::parse("https://outlook.cloud.microsoft/mail/#code=abc123&state=wrong").unwrap();
        assert_eq!(
            parse_callback(&bad_state, &pkce.state),
            Err(Error::Identity)
        );

        let interact = Url::parse(
            "https://outlook.cloud.microsoft/mail/#error=interaction_required&state=any",
        )
        .unwrap();
        assert_eq!(
            parse_callback(&interact, &pkce.state),
            Err(Error::InteractionRequired)
        );

        let denied =
            Url::parse("https://outlook.cloud.microsoft/mail/#error=access_denied").unwrap();
        assert_eq!(
            parse_callback(&denied, &pkce.state),
            Err(Error::AccessDenied)
        );
    }

    #[tokio::test]
    async fn exchanges_code_refreshes_tokens_and_falls_back_to_silent_cookie_renewal() {
        let tid = "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa";
        let tok1 = fake_jwt(tid, "alex@example.invalid");
        let tok2 = fake_jwt(tid, "alex@example.invalid");
        let tok3 = fake_jwt(tid, "alex@example.invalid");

        let body1 = serde_json::json!({
            "access_token": tok1,
            "refresh_token": "rt-1",
            "expires_in": 3600,
            "refresh_token_expires_in": 86400
        })
        .to_string();
        let body2 = serde_json::json!({
            "access_token": tok2,
            "refresh_token": "rt-2",
            "expires_in": 3600,
            "refresh_token_expires_in": 86000
        })
        .to_string();
        let err_rt = serde_json::json!({"error": "invalid_grant"}).to_string();
        let body3 = serde_json::json!({
            "access_token": tok3,
            "refresh_token": "rt-3",
            "expires_in": 90000,
            "refresh_token_expires_in": 86400
        })
        .to_string();

        // First server: code exchange + refresh rotation + expired refresh error.
        let (base, handle) = spawn_mock(vec![
            (
                "200 OK",
                format!(
                    "Content-Type: application/json\r\nContent-Length: {}\r\n\r\n{body1}",
                    body1.len()
                ),
            ),
            (
                "200 OK",
                format!(
                    "Content-Type: application/json\r\nContent-Length: {}\r\n\r\n{body2}",
                    body2.len()
                ),
            ),
            (
                "400 Bad Request",
                format!(
                    "Content-Type: application/json\r\nContent-Length: {}\r\n\r\n{err_rt}",
                    err_rt.len()
                ),
            ),
        ])
        .await;

        let http = Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap();
        let oauth = OAuthClient {
            login_origin: base.clone(),
            redirect_uri: format!("{base}/mail/"),
            refresh_redirect_uri: format!("{base}/mail/oauthRedirect.html"),
        };

        let now = 1_800_000_000;
        let mut state = oauth
            .exchange_code(
                &http,
                CodeGrant {
                    tenant: "common",
                    code: "auth-code-1",
                    verifier: "verifier-1",
                    origin: DEFAULT_OUTLOOK_ORIGIN,
                    user_agent: DEFAULT_USER_AGENT,
                },
                now,
            )
            .await
            .unwrap();
        assert_eq!(state.tenant_id.as_deref(), Some(tid));
        assert_eq!(state.address.as_deref(), Some("alex@example.invalid"));
        assert_eq!(state.refresh_token, "rt-1");

        // Still fresh -> no network call.
        assert!(
            !oauth
                .ensure_access_token(&http, &mut state, false, now + 100)
                .await
                .unwrap()
        );

        // Near expiry -> Tier-1 refresh rotates tokens.
        assert!(
            oauth
                .ensure_access_token(&http, &mut state, false, now + 3500)
                .await
                .unwrap()
        );
        assert_eq!(state.refresh_token, "rt-2");
        assert_eq!(state.refresh_expires_at, now + 86_400);

        // Refresh returns invalid_grant and no login cookie -> InteractionRequired.
        assert_eq!(
            oauth
                .ensure_access_token(&http, &mut state, true, now + 3600)
                .await
                .err(),
            Some(Error::InteractionRequired)
        );
        let reqs = handle.await.unwrap();
        assert_eq!(reqs.len(), 3);
        assert!(!reqs[0].to_ascii_lowercase().contains("\r\ncookie:"));
        assert!(reqs[0].contains("grant_type=authorization_code"));
        assert!(reqs[1].contains("grant_type=refresh_token"));
        assert!(reqs[1].contains("refresh_token=rt-1"));

        // Second server: Tier-2 silent cookie renewal past 24h (dynamic state echo).
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base2 = format!("http://{}", listener.local_addr().unwrap());
        let base2_clone = base2.clone();
        let server2 = tokio::spawn(async move {
            // Request 1: authorize?prompt=none -> 302 #code=silent-code&state=<state>
            let (mut s1, _) = listener.accept().await.unwrap();
            let mut buf = vec![0u8; 8192];
            let n = s1.read(&mut buf).await.unwrap();
            let req_text = String::from_utf8_lossy(&buf[..n]).into_owned();
            assert!(req_text.contains("prompt=none"));
            assert!(req_text.contains("ESTSAUTHPERSISTENT=session-cookie-90d"));
            let req_line = req_text.lines().next().unwrap();
            let path = req_line.split_whitespace().nth(1).unwrap();
            let parsed = Url::parse(&format!("{base2_clone}{path}")).unwrap();
            let st = parsed
                .query_pairs()
                .find(|(k, _)| k == "state")
                .unwrap()
                .1
                .into_owned();
            let reply1 = format!(
                "HTTP/1.1 302 Found\r\nSet-Cookie: ESTSAUTHPERSISTENT=rotated-cookie-90d; Path=/; HttpOnly\r\nLocation: {base2_clone}/mail/#code=silent-code&state={st}\r\nConnection: close\r\nContent-Length: 0\r\n\r\n"
            );
            s1.write_all(reply1.as_bytes()).await.unwrap();

            // Request 2: POST /token with silent-code
            let (mut s2, _) = listener.accept().await.unwrap();
            let n2 = s2.read(&mut buf).await.unwrap();
            let req2 = String::from_utf8_lossy(&buf[..n2]).into_owned();
            assert!(req2.contains("code=silent-code"));
            let reply2 = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body3}",
                body3.len()
            );
            s2.write_all(reply2.as_bytes()).await.unwrap();
        });

        let oauth2 = OAuthClient {
            login_origin: base2.clone(),
            redirect_uri: format!("{base2}/mail/"),
            refresh_redirect_uri: format!("{base2}/mail/oauthRedirect.html"),
        };
        let host2 = Url::parse(&base2).unwrap().host_str().unwrap().to_owned();
        state.cookies.push(StoredCookie {
            domain: host2,
            path: "/".into(),
            name: "ESTSAUTHPERSISTENT".into(),
            value: "session-cookie-90d".into(),
            expires_at: Some(now + 90 * 86400),
            secure: false, // loopback test uses http://
            http_only: true,
            host_only: true,
        });
        // Simulate past 24h refresh expiry -> Tier-2 silent renewal kicks in.
        state.early_refresh_after = state.refresh_expires_at;
        assert!(
            oauth2
                .ensure_access_token(&http, &mut state, false, now + 90_000)
                .await
                .unwrap()
        );
        server2.await.unwrap();
        assert_eq!(state.refresh_token, "rt-3");
        assert_eq!(state.refresh_expires_at, now + 90_000 + 86_400);
        assert_eq!(state.early_refresh_after, 0);
        assert!(
            state
                .cookies
                .iter()
                .any(|c| c.name == "ESTSAUTHPERSISTENT" && c.value == "rotated-cookie-90d")
        );
    }
}
