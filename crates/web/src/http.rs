//! Native Rust Tokio + reqwest HTTP transport implementing ADR 0016.
//! Replaces the Chromium `read.js` fetch layer while keeping identical
//! response bounds, protected-item stripping and read/write semantics.

use base64::prelude::*;
use reqwest::{
    Client, Method,
    header::{
        ACCEPT, ACCEPT_LANGUAGE, AUTHORIZATION, CONTENT_DISPOSITION, CONTENT_TYPE, COOKIE,
        HeaderMap, HeaderName, HeaderValue, ORIGIN, REFERER, SET_COOKIE, USER_AGENT,
    },
};
use serde_json::{Value, json};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use url::Url;

use crate::{
    Error, Read, Result, Startup, Transport,
    auth::{
        CodeGrant, DEFAULT_OUTLOOK_ORIGIN, DEFAULT_USER_AGENT, OAuthClient, Pkce, now_unix,
        parse_callback,
    },
    browser::Browser,
    navigation::outlook_origin,
    vault::{KeyStore, SystemKeyring, Vault, VaultState},
    wire,
};

const STARTUP_PREFER: &str = r#"exchange.behavior="IncludeThirdPartyOnlineMeetingProviders""#;
const SERVICE_PREFER: &str =
    r#"IdType="ImmutableId", exchange.behavior="IncludeThirdPartyOnlineMeetingProviders""#;
const ATTACHMENTS_ORIGIN: &str = "https://attachments.office.net";
const DEFAULT_CLIENT_VERSION: &str = "20261211008.07";
const REQUEST_TIMEOUT: Duration = Duration::from_secs(20);
const STARTUP_TIMEOUT: Duration = Duration::from_secs(30);
const TRANSFER_TIMEOUT: Duration = Duration::from_secs(120);
const MAX_JSON_BYTES: usize = 12 * 1024 * 1024;
const MAX_DOWNLOAD_BYTES: usize = 25 * 1024 * 1024;
const MAX_HTML_BODY_BYTES: usize = 256 * 1024;
const MAX_HTML_TOTAL_BYTES: usize = 2 * 1024 * 1024;

pub(super) struct HttpTransport<K: KeyStore> {
    rt: tokio::runtime::Runtime,
    http: Client,
    oauth: OAuthClient,
    vault: Vault<K>,
    state: VaultState,
    cancelled: Arc<AtomicBool>,
    #[cfg(test)]
    allow_loopback: bool,
}

fn build_client() -> Result<Client> {
    Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(15))
        .pool_idle_timeout(Duration::from_secs(60))
        .build()
        .map_err(|_| Error::Offline)
}

fn build_runtime() -> Result<tokio::runtime::Runtime> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| Error::Browser)
}

fn status_error(code: u16) -> Result<()> {
    match code {
        200 => Ok(()),
        301 | 302 | 303 | 307 | 308 | 401 | 440 => Err(Error::Expired),
        403 | 451 => Err(Error::AccessDenied),
        408 | 500..=599 => Err(Error::Offline),
        100..=599 => Err(Error::Http(code)),
        _ => Err(Error::Protocol),
    }
}

fn startup_status_error(code: u16) -> Result<()> {
    match code {
        401 => Err(Error::StartupUnauthorized),
        440 => Err(Error::StartupExpired),
        301 | 302 | 303 | 307 | 308 => Err(Error::StartupRedirect),
        _ => status_error(code),
    }
}

impl HttpTransport<SystemKeyring> {
    pub(super) fn remember_primary_mailbox(&mut self, inbox: &crate::Inbox) -> Result<()> {
        if !self
            .state
            .matches_primary_mailbox(&inbox.mail, &inbox.address)
        {
            self.state.primary_mailbox = Some((
                inbox.mail.account().as_str().to_owned(),
                inbox.mail.id().as_str().to_owned(),
                inbox.address.clone(),
            ));
            self.vault.save(&self.state)?;
        }
        Ok(())
    }

    pub(super) fn connect(cancelled: Arc<AtomicBool>, interactive: bool) -> Result<Self> {
        let rt = build_runtime()?;
        let http = build_client()?;
        let oauth = OAuthClient::default();
        let mut vault = Vault::open()?;

        if !interactive {
            let mut loaded = match vault.load() {
                Ok(state) => state,
                Err(Error::Expired) => None,
                Err(err) => return Err(err),
            };

            if let Some(mut state) = loaded.take() {
                let ensure = rt.block_on(with_cancel(
                    &cancelled,
                    oauth.ensure_access_token(&http, &mut state, false, now_unix()),
                ));
                match ensure {
                    Ok(changed) => {
                        if changed {
                            vault.save(&state)?;
                        }
                        return Ok(Self {
                            rt,
                            http,
                            oauth,
                            vault,
                            state,
                            cancelled,
                            #[cfg(test)]
                            allow_loopback: false,
                        });
                    }
                    Err(Error::InteractionRequired | Error::Expired) => {
                        return Err(Error::InteractionRequired);
                    }
                    Err(err) => return Err(err),
                }
            }

            return Err(Error::InteractionRequired);
        }

        let pkce = Pkce::generate()?;
        let redirect_uri = Url::parse(&oauth.redirect_uri).map_err(|_| Error::Protocol)?;
        let authorize_url = pkce.authorize_url(
            &oauth.login_origin,
            "common",
            &oauth.redirect_uri,
            Some("select_account"),
            None,
        )?;
        let capture =
            Browser::interactive_pkce(cancelled.clone(), &authorize_url, &redirect_uri, false)?;
        let code = parse_callback(&capture.callback_url, &pkce.state)?;
        let origin = if outlook_origin(&capture.callback_url) {
            capture.callback_url.origin().ascii_serialization()
        } else {
            DEFAULT_OUTLOOK_ORIGIN.into()
        };
        let user_agent = capture.user_agent.as_deref().unwrap_or(DEFAULT_USER_AGENT);
        let now = now_unix();
        let mut state = rt.block_on(with_cancel(
            &cancelled,
            oauth.exchange_code(
                &http,
                CodeGrant {
                    tenant: "common",
                    code: &code,
                    verifier: &pkce.verifier,
                    origin: &origin,
                    user_agent,
                },
                now,
            ),
        ))?;
        for cookie in capture.cookies {
            state.upsert_cookie(cookie, now);
        }
        vault.save(&state)?;
        Ok(Self {
            rt,
            http,
            oauth,
            vault,
            state,
            cancelled,
            #[cfg(test)]
            allow_loopback: false,
        })
    }
}

impl<K: KeyStore> HttpTransport<K> {
    pub(super) fn alive(&self) -> Result<()> {
        if self.cancelled.load(Ordering::Acquire) {
            return Err(Error::Cancelled);
        }
        if self.state.access_token.is_empty() {
            return Err(Error::Expired);
        }
        Ok(())
    }

    fn validated_url(&self, path: &str, download: bool) -> Result<Url> {
        let allowed_path = path.starts_with("/owa/startupdata.ashx?app=Mail")
            || path.starts_with("/owa/service.svc?action=")
            || path.starts_with("/owa/service.svc/s/GetFileAttachment?")
            || path.starts_with("/compliancepolicy/api/v1.0/user/label?");
        if !allowed_path {
            return Err(Error::Protocol);
        }
        let base = Url::parse(&self.state.origin).map_err(|_| Error::OutlookDestination)?;
        #[cfg(test)]
        let loopback = self.allow_loopback;
        #[cfg(not(test))]
        let loopback = false;
        if !loopback && !outlook_origin(&base) {
            return Err(Error::OutlookDestination);
        }
        if download && !loopback {
            return attachment_download_url(
                ATTACHMENTS_ORIGIN,
                path,
                &base,
                self.state.address.as_deref(),
                self.state
                    .client_version
                    .as_deref()
                    .unwrap_or(DEFAULT_CLIENT_VERSION),
            );
        }
        let full = Url::parse(&format!("{}{path}", self.state.origin))
            .map_err(|_| Error::OutlookDestination)?;
        if full.origin() != base.origin() {
            return Err(Error::OutlookDestination);
        }
        Ok(full)
    }

    fn dispatch(
        &mut self,
        request: Value,
        check: fn(u16) -> Result<()>,
        retry_on_401: bool,
    ) -> Result<Value> {
        if self.cancelled.load(Ordering::Acquire) {
            return Err(Error::Cancelled);
        }
        let action = request["action"].as_str().ok_or(Error::Protocol)?;
        let path = request["path"].as_str().ok_or(Error::Protocol)?;
        let download = action == "GetFileAttachment";
        let is_get = download || action == "GetUserLabels";
        let url = self.validated_url(path, download)?;
        let compose = request["compose"].as_bool().unwrap_or(false);
        let timeout = if download || action == "CreateAttachment" {
            TRANSFER_TIMEOUT
        } else if action == "StartupData" {
            STARTUP_TIMEOUT
        } else {
            REQUEST_TIMEOUT
        };

        // Ensure a fresh access token before dispatch.
        let now = now_unix();
        let refreshed = self.rt.block_on(with_cancel(
            &self.cancelled,
            self.oauth
                .ensure_access_token(&self.http, &mut self.state, false, now),
        ));
        match refreshed {
            Ok(true) => self.vault.save(&self.state)?,
            Ok(false) => (),
            Err(Error::InteractionRequired) => return Err(Error::Expired),
            Err(err) => return Err(err),
        }

        let mut attempt = 0;
        loop {
            let headers = self.build_headers(&url, action, &request, download)?;
            let method = if is_get { Method::GET } else { Method::POST };
            let body_bytes = if is_get || request.get("body").is_none_or(Value::is_null) {
                None
            } else {
                Some(serde_json::to_vec(&request["body"]).map_err(|_| Error::Protocol)?)
            };

            let req = {
                let mut builder = self
                    .http
                    .request(method, url.clone())
                    .timeout(timeout)
                    .headers(headers);
                if let Some(bytes) = body_bytes {
                    builder = builder
                        .header(CONTENT_TYPE, "application/json; charset=utf-8")
                        .body(bytes);
                } else if !is_get {
                    builder = builder.header(reqwest::header::CONTENT_LENGTH, "0");
                }
                builder
            };

            let reply = self.rt.block_on(with_cancel(&self.cancelled, async {
                let mut resp = req.send().await.map_err(|_| Error::Offline)?;
                let code = resp.status().as_u16();
                let set_cookies: Vec<String> = resp
                    .headers()
                    .get_all(SET_COOKIE)
                    .iter()
                    .filter_map(|v| v.to_str().ok().map(String::from))
                    .collect();
                let disposition = resp
                    .headers()
                    .get(CONTENT_DISPOSITION)
                    .and_then(|v| v.to_str().ok())
                    .map(String::from);
                if code != 200 {
                    return Ok((code, set_cookies, disposition, Vec::new(), false));
                }
                let limit = if download {
                    MAX_DOWNLOAD_BYTES
                } else {
                    MAX_JSON_BYTES
                };
                let mut bytes = Vec::new();
                while let Some(chunk) = resp.chunk().await.map_err(|_| Error::Offline)? {
                    if self.cancelled.load(Ordering::Acquire) {
                        return Err(Error::Cancelled);
                    }
                    if bytes.len().saturating_add(chunk.len()) > limit {
                        if download {
                            return Ok((code, set_cookies, disposition, Vec::new(), true));
                        }
                        return Err(Error::Protocol);
                    }
                    bytes.extend_from_slice(&chunk);
                }
                Ok((code, set_cookies, disposition, bytes, false))
            }))?;

            let (code, set_cookies, disposition, bytes, too_large) = reply;
            let now = now_unix();
            if !set_cookies.is_empty()
                && let Some(host) = url.host_str()
            {
                let mut changed = false;
                for raw in &set_cookies {
                    changed |= self.state.apply_set_cookie(host, raw, now);
                }
                self.state.prune_expired(now);
                if changed {
                    self.vault.save(&self.state)?;
                }
            }

            if matches!(code, 401 | 440) && retry_on_401 && attempt == 0 {
                attempt += 1;
                let renewed = self.rt.block_on(with_cancel(
                    &self.cancelled,
                    self.oauth
                        .ensure_access_token(&self.http, &mut self.state, true, now),
                ));
                match renewed {
                    Ok(_) => {
                        self.vault.save(&self.state)?;
                        continue;
                    }
                    Err(Error::InteractionRequired) => {
                        check(code)?;
                        return Err(Error::Expired);
                    }
                    Err(err) => return Err(err),
                }
            }

            check(code)?;

            if download {
                if too_large {
                    return Ok(json!({"tooLarge": true}));
                }
                let valid_disp = disposition.as_deref().is_some_and(|d| {
                    let lower = d.trim_start().to_ascii_lowercase();
                    lower.starts_with("attachment") || lower.starts_with("inline")
                });
                if !valid_disp {
                    return Err(Error::Protocol);
                }
                return Ok(json!({"Content": BASE64_STANDARD.encode(&bytes)}));
            }

            let mut data: Value = serde_json::from_slice(&bytes).map_err(|_| Error::Protocol)?;
            if !data.is_object() {
                return Err(Error::Protocol);
            }
            if action == "StartupData" {
                self.capture_startup_hints(&data)?;
            }
            sanitize_response(&mut data, action, compose);
            return Ok(data);
        }
    }

    fn capture_startup_hints(&mut self, data: &Value) -> Result<()> {
        let mut changed = false;
        if let Some(addr) = data["owaUserConfig"]["SessionSettings"]["UserEmailAddress"]
            .as_str()
            .filter(|s| s.contains('@') && !s.chars().any(char::is_whitespace))
        {
            let anchor = format!("smtp:{addr}");
            if self.state.anchor_mailbox.as_deref() != Some(anchor.as_str()) {
                self.state.anchor_mailbox = Some(anchor);
                changed = true;
            }
            if self.state.address.as_deref() != Some(addr) {
                self.state.address = Some(addr.to_owned());
                changed = true;
            }
        }
        if changed {
            self.vault.save(&self.state)?;
        }
        Ok(())
    }

    fn build_headers(
        &self,
        url: &Url,
        action: &str,
        request: &Value,
        download: bool,
    ) -> Result<HeaderMap> {
        let mut headers = HeaderMap::new();
        let insert = |headers: &mut HeaderMap, name: HeaderName, val: &str| -> Result<()> {
            let hv = HeaderValue::from_str(val).map_err(|_| Error::Protocol)?;
            headers.insert(name, hv);
            Ok(())
        };

        insert(
            &mut headers,
            AUTHORIZATION,
            &format!("Bearer {}", self.state.access_token),
        )?;
        insert(&mut headers, ORIGIN, &self.state.origin)?;
        if !download {
            insert(
                &mut headers,
                REFERER,
                &format!("{}/mail/", self.state.origin),
            )?;
        }
        insert(
            &mut headers,
            USER_AGENT,
            self.state
                .user_agent
                .as_deref()
                .unwrap_or(DEFAULT_USER_AGENT),
        )?;
        insert(&mut headers, ACCEPT, "*/*")?;
        insert(&mut headers, ACCEPT_LANGUAGE, "en-US,en;q=0.9")?;
        insert(
            &mut headers,
            HeaderName::from_static("sec-fetch-dest"),
            "empty",
        )?;
        insert(
            &mut headers,
            HeaderName::from_static("sec-fetch-mode"),
            "cors",
        )?;
        insert(
            &mut headers,
            HeaderName::from_static("sec-fetch-site"),
            if download {
                "cross-site"
            } else {
                "same-origin"
            },
        )?;
        if !download {
            insert(&mut headers, HeaderName::from_static("action"), action)?;
            insert(
                &mut headers,
                HeaderName::from_static("prefer"),
                if action == "StartupData" {
                    STARTUP_PREFER
                } else {
                    SERVICE_PREFER
                },
            )?;
            insert(
                &mut headers,
                HeaderName::from_static("x-req-source"),
                "Mail",
            )?;
            insert(
                &mut headers,
                HeaderName::from_static("x-owa-actionsource"),
                action,
            )?;
            insert(
                &mut headers,
                HeaderName::from_static("x-client-version"),
                self.state
                    .client_version
                    .as_deref()
                    .unwrap_or(DEFAULT_CLIENT_VERSION),
            )?;
            insert(
                &mut headers,
                HeaderName::from_static("x-owa-correlationid"),
                &uuid::Uuid::new_v4().to_string(),
            )?;
            if let Some(session_id) = &self.state.owa_session_id {
                insert(
                    &mut headers,
                    HeaderName::from_static("x-owa-sessionid"),
                    session_id,
                )?;
            }
            if let Some(anchor) = &self.state.anchor_mailbox {
                insert(
                    &mut headers,
                    HeaderName::from_static("x-anchormailbox"),
                    anchor,
                )?;
            }
            if let Some(cookie) = self.state.cookie_header_for(url, now_unix()) {
                insert(&mut headers, COOKIE, &cookie)?;
            }
        }
        if let Some(extra) = request.get("headers").and_then(Value::as_object) {
            for (k, v) in extra {
                if let Some(s) = v.as_str() {
                    let name = HeaderName::from_bytes(k.as_bytes()).map_err(|_| Error::Protocol)?;
                    insert(&mut headers, name, s)?;
                }
            }
        }
        Ok(headers)
    }
}

impl<K: KeyStore> Transport for HttpTransport<K> {
    fn compose(&mut self, request: wire::compose::Operation<'_>) -> Result<Value> {
        let req = request.request()?;
        let is_read = matches!(
            request,
            wire::compose::Operation::Inspect(_) | wire::compose::Operation::Download(_)
        );
        self.dispatch(req, status_error, is_read)
    }

    fn move_conversation(
        &mut self,
        change: &crate::MoveConversation,
        folder: &outlook_core::FolderId,
    ) -> Result<Value> {
        self.dispatch(change.request(folder), status_error, false)
    }

    fn write_read_state(
        &mut self,
        change: &crate::SetRead,
        folder: &outlook_core::FolderId,
    ) -> Result<Value> {
        self.dispatch(change.request(folder), status_error, false)
    }

    fn write_flag(
        &mut self,
        change: &crate::SetFlag,
        folder: &outlook_core::FolderId,
    ) -> Result<Value> {
        self.dispatch(change.request(folder), status_error, false)
    }

    fn startup(&mut self) -> Result<Startup> {
        let value = self.dispatch(Read::Startup.request(), startup_status_error, true)?;
        wire::startup(&value)
    }

    fn recheck(&mut self) -> Result<Startup> {
        let value = self.dispatch(Read::Startup.request(), status_error, true)?;
        wire::startup(&value)
    }

    fn read(&mut self, read: Read<'_>) -> Result<Value> {
        if matches!(read, Read::Startup) {
            self.dispatch(read.request(), status_error, true)
        } else {
            self.dispatch(
                read.request(),
                |code| match code {
                    401 => Err(Error::Http(401)),
                    _ => status_error(code),
                },
                true,
            )
        }
    }

    fn label_policy(&mut self) -> Result<Option<Value>> {
        let req = json!({
            "action": "GetUserLabels",
            "path": "/compliancepolicy/api/v1.0/user/label?$filter=applicableTo%20has%20%27Email%27"
        });
        match self.dispatch(req, status_error, true) {
            Ok(data) => Ok(Some(data)),
            Err(Error::Cancelled) => Err(Error::Cancelled),
            // Missing or denied compliance policy keeps reading working while
            // blocking native submission under ADR 0017.
            Err(_) => Ok(None),
        }
    }

    fn calendar(&mut self, request: Value, is_write: bool) -> Result<Value> {
        self.dispatch(request, status_error, !is_write)
    }
}

/// Build the `attachments.office.net` download URL observed in the 2026-12-21
/// capture (`/owa/<encoded-email>/service.svc/s/GetFileAttachment?id=...`).
fn attachment_download_url(
    attachments_origin: &str,
    path: &str,
    owa_origin: &Url,
    address: Option<&str>,
    client_version: &str,
) -> Result<Url> {
    let query = path
        .strip_prefix("/owa/service.svc/s/GetFileAttachment?")
        .ok_or(Error::Protocol)?;
    let owa_host = owa_origin.host_str().ok_or(Error::OutlookDestination)?;
    let base_path = if let Some(email) = address.filter(|s| s.contains('@') && !s.contains('/')) {
        let encoded_email: String =
            url::form_urlencoded::byte_serialize(email.as_bytes()).collect();
        format!("{attachments_origin}/owa/{encoded_email}/service.svc/s/GetFileAttachment")
    } else {
        format!(
            "{}/owa/service.svc/s/GetFileAttachment",
            owa_origin.origin().ascii_serialization()
        )
    };
    let mut url = Url::parse(&base_path).map_err(|_| Error::Protocol)?;
    {
        let mut pairs = url.query_pairs_mut();
        for (k, v) in url::form_urlencoded::parse(query.as_bytes()) {
            pairs.append_pair(&k, &v);
        }
        pairs.append_pair("owa", owa_host);
        pairs.append_pair("scriptVer", client_version);
        pairs.append_pair("origin", "2");
        pairs.append_pair("animation", "true");
    }
    Ok(url)
}

async fn with_cancel<F, T>(cancelled: &Arc<AtomicBool>, fut: F) -> Result<T>
where
    F: std::future::Future<Output = Result<T>>,
{
    if cancelled.load(Ordering::Acquire) {
        return Err(Error::Cancelled);
    }
    let watch = async {
        loop {
            tokio::time::sleep(Duration::from_millis(50)).await;
            if cancelled.load(Ordering::Acquire) {
                return;
            }
        }
    };
    tokio::select! {
        biased;
        () = watch => Err(Error::Cancelled),
        res = fut => res,
    }
}

/// Rust-side equivalent of `read.js` projection: drops unused StartupData
/// sections (so `Service::connect` uses full independent reads), strips
/// protected/IRM mail to identifiers only, and enforces the HTML body budget.
fn sanitize_response(data: &mut Value, action: &str, compose: bool) {
    if action == "StartupData" {
        let settings = &data["owaUserConfig"]["SessionSettings"];
        let projected_settings = json!({
            "IsExplicitLogon": settings["IsExplicitLogon"],
            "IsShadowMailbox": settings["IsShadowMailbox"],
            "UserEmailAddress": settings["UserEmailAddress"],
            "LogonEmailAddress": settings["LogonEmailAddress"],
            "ExternalDirectoryTenantGuid": settings["ExternalDirectoryTenantGuid"],
            "ExternalDirectoryUserGuid": settings["ExternalDirectoryUserGuid"],
            "MailboxGuid": settings["MailboxGuid"],
        });
        let find_folders = data["findFolders"].take();
        *data = json!({
            "owaUserConfig": { "SessionSettings": projected_settings },
            "findFolders": find_folders,
        });
        return;
    }
    let reads_messages = matches!(action, "GetConversationItems" | "GetItem");
    let mut html_budget = MAX_HTML_TOTAL_BYTES;
    sanitize_node(data, reads_messages, compose, &mut html_budget);
}

fn sanitize_node(node: &mut Value, reads_messages: bool, compose: bool, html_budget: &mut usize) {
    match node {
        Value::Array(items) => {
            for item in items {
                sanitize_node(item, reads_messages, compose, html_budget);
            }
        }
        Value::Object(map) => {
            let is_protected = map.get("ItemId").is_some_and(|v| !v.is_null())
                && [
                    "IsRightsManaged",
                    "IsEncrypted",
                    "IsRestricted",
                    "RightsManagementLicenseData",
                ]
                .iter()
                .any(|k| map.get(*k).is_some_and(|v| !v.is_null() && v != false));
            if is_protected {
                let kind = map.remove("__type").unwrap_or(Value::Null);
                let item_id = map.remove("ItemId").unwrap_or(Value::Null);
                let conv_id = map.remove("ConversationId").unwrap_or(Value::Null);
                map.clear();
                map.insert("__type".into(), kind);
                map.insert("ItemId".into(), item_id);
                map.insert("ConversationId".into(), conv_id);
                map.insert("IsRightsManaged".into(), json!(true));
                return;
            }
            let is_message = map.get("ItemId").is_some_and(|v| !v.is_null())
                && map.get("__type").and_then(Value::as_str) == Some("Message:#Exchange");
            for key in ["UniqueBody", "NormalizedBody", "Body"] {
                if key == "Body" && !compose {
                    continue;
                }
                if key == "Body" && map.get("ItemId").is_none_or(Value::is_null) {
                    continue;
                }
                if let Some(body) = map.get_mut(key) {
                    if !reads_messages || !is_message || !body.is_object() {
                        *body = Value::Null;
                        continue;
                    }
                    let body_type = body["BodyType"].as_str().unwrap_or_default();
                    let truncated = body["IsTruncated"] == true;
                    match body_type {
                        "Text" => (),
                        "HTML" => {
                            let len = body["Value"].as_str().map_or(usize::MAX, str::len);
                            if truncated || len > MAX_HTML_BODY_BYTES || len > *html_budget {
                                if let Some(obj) = body.as_object_mut() {
                                    obj.remove("Value");
                                }
                            } else {
                                *html_budget -= len;
                            }
                        }
                        _ => {
                            if let Some(obj) = body.as_object_mut() {
                                obj.remove("Value");
                            }
                        }
                    }
                }
            }
            for value in map.values_mut() {
                sanitize_node(value, reads_messages, compose, html_budget);
            }
        }
        _ => (),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    #[derive(Default)]
    struct MemKeys(RefCell<Option<[u8; 32]>>);
    impl KeyStore for MemKeys {
        fn get(&self) -> Result<Option<[u8; 32]>> {
            Ok(*self.0.borrow())
        }
        fn set(&self, key: &[u8; 32]) -> Result<()> {
            *self.0.borrow_mut() = Some(*key);
            Ok(())
        }
        fn delete(&self) -> Result<()> {
            *self.0.borrow_mut() = None;
            Ok(())
        }
    }

    #[test]
    fn rust_http_transport_sends_browser_headers_refreshes_on_401_and_persists_cookies() {
        let rt = build_runtime().unwrap();
        let (base, server) = rt.block_on(async {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let base = format!("http://{}", listener.local_addr().unwrap());
            let startup_json = crate::tests::startup().to_string();
            let page_json = crate::tests::page().to_string();
            let thread_json = crate::tests::thread().to_string();
            let items_json = {
                let mut protected = crate::tests::items();
                let item = &mut protected["Body"]["ResponseMessages"]["Items"][0]["Items"][0];
                item["IsEncrypted"] = json!(true);
                item["NormalizedBody"] = json!({"BodyType":"Text","Value":"secret"});
                protected.to_string()
            };
            let refresh_json = json!({
                "access_token": "refreshed-access-token",
                "refresh_token": "rotated-refresh-token",
                "expires_in": 3600,
                "refresh_token_expires_in": 86400
            })
            .to_string();
            let early_json = json!({
                "access_token": "early-access-token",
                "refresh_token": "last-refresh-token",
                "expires_in": 3600
            }).to_string();
            let labels_json = json!({
                "value": [{
                    "Id": "11111111-1111-1111-1111-111111111111",
                    "Name": "Internal",
                    "DisplayName_Fallback": "Internal",
                    "IsParentLabel": false,
                    "ApplicableTo": "Email",
                    "Setting_enabled": "true",
                    "Setting_order": "1",
                    "PolicySetting_mandatory": "true",
                    "PolicySetting_default": "true"
                }]
            })
            .to_string();

            let handle = tokio::spawn(async move {
                let mut seen = Vec::new();
                // 1: StartupData -> 200 + Set-Cookie
                // 2: FindConversation -> 401 (triggers Tier-1 refresh)
                // 3: POST /token -> 200 rotated token
                // 4: FindConversation retry -> 200
                // 5: StartupData verify -> 200
                // 6: GET /compliancepolicy/api/v1.0/user/label -> 200
                // 7: GetConversationItems -> 200
                // 8: GetItem -> 200 (protected item stripped)
                // 9: StartupData verify -> 200
                // 10: GetFileAttachment -> 200 binary
                // 11–13: proactive renewal, identity check, check after vault reload
                let replies = vec![
                    format!("HTTP/1.1 200 OK\r\nContent-Type: application/x-javascript\r\nSet-Cookie: OWAAppIdType=1; Path=/; HttpOnly\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{startup_json}", startup_json.len()),
                    "HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".into(),
                    format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{refresh_json}", refresh_json.len()),
                    format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{page_json}", page_json.len()),
                    format!("HTTP/1.1 200 OK\r\nContent-Type: application/x-javascript\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{startup_json}", startup_json.len()),
                    format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{labels_json}", labels_json.len()),
                    format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{thread_json}", thread_json.len()),
                    format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{items_json}", items_json.len()),
                    format!("HTTP/1.1 200 OK\r\nContent-Type: application/x-javascript\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{startup_json}", startup_json.len()),
                    "HTTP/1.1 200 OK\r\nContent-Disposition: attachment; filename=\"a.bin\"\r\nContent-Length: 3\r\nConnection: close\r\n\r\n\x00\x01\x02".into(),
                    format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{early_json}", early_json.len()),
                    format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{startup_json}", startup_json.len()),
                    format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{startup_json}", startup_json.len()),
                ];
                for reply in replies {
                    let (mut stream, _) = listener.accept().await.unwrap();
                    let mut buf = vec![0u8; 16384];
                    let n = stream.read(&mut buf).await.unwrap();
                    seen.push(String::from_utf8_lossy(&buf[..n]).into_owned());
                    stream.write_all(reply.as_bytes()).await.unwrap();
                }
                seen
            });
            (base, handle)
        });

        let dir = tempfile::tempdir().unwrap();
        let mut vault = Vault::at(dir.path().join("rusty-outlook"), MemKeys::default());
        let now = now_unix();
        let state = VaultState {
            origin: base.clone(),
            tenant_id: Some("aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa".into()),
            address: Some("alex@example.invalid".into()),
            primary_mailbox: None,
            access_token: "initial-access-token".into(),
            access_expires_at: now + 3600,
            refresh_token: "initial-refresh-token".into(),
            refresh_expires_at: now + 86400,
            early_refresh_after: 0,
            anchor_mailbox: Some("smtp:alex@example.invalid".into()),
            owa_session_id: Some("11111111-1111-1111-1111-111111111111".into()),
            client_version: Some("20261211008.07".into()),
            user_agent: Some(DEFAULT_USER_AGENT.into()),
            cookies: Vec::new(),
        };
        vault.save(&state).unwrap();

        let transport = HttpTransport {
            rt,
            http: build_client().unwrap(),
            oauth: OAuthClient {
                login_origin: base.clone(),
                redirect_uri: format!("{base}/mail/"),
                refresh_redirect_uri: format!("{base}/mail/oauthRedirect.html"),
            },
            vault,
            state,
            cancelled: Arc::new(AtomicBool::new(false)),
            allow_loopback: true,
        };

        let (mut service, inbox) = crate::Service::connect(transport).unwrap();
        assert!(!inbox.previews_only);
        assert_eq!(inbox.mail.active_folder().unwrap().rows().len(), 2);
        assert_eq!(
            inbox
                .label_policy
                .as_ref()
                .and_then(|p| p.default_label_id.as_deref()),
            Some("11111111-1111-1111-1111-111111111111")
        );

        let messages = service
            .thread(
                &"Ab".parse().unwrap(),
                &outlook_core::Thread::default(),
                || true,
            )
            .unwrap();
        // Protected item "three" was stripped in Rust and withheld!
        assert!(messages.withheld.contains(&"three".parse().unwrap()));

        let file_id = "A+&B".parse().unwrap();
        let file = service
            .transport
            .compose(wire::compose::Operation::Download(&file_id))
            .unwrap();
        assert_eq!(file["Content"], BASE64_STANDARD.encode([0u8, 1, 2]));

        // Vault has rotated refresh token + OWA cookie persisted.
        let persisted = service.transport.vault.load().unwrap().unwrap();
        assert_eq!(persisted.refresh_token, "rotated-refresh-token");
        assert!(persisted.cookies.iter().any(|c| c.name == "OWAAppIdType"));

        // The idle identity check must rotate before the earlier refresh
        // deadline and save enough state to avoid repeating it on restart.
        let deadline = now_unix() + 240;
        service.transport.state.refresh_expires_at = deadline;
        service.verify().unwrap();
        let saved = service.transport.vault.load().unwrap().unwrap();
        assert_eq!(saved.refresh_token, "last-refresh-token");
        assert_eq!(saved.refresh_expires_at, deadline);
        assert_eq!(saved.early_refresh_after, deadline);
        service.transport.state = saved;
        service.verify().unwrap();

        let seen = service.transport.rt.block_on(server).unwrap();
        assert_eq!(seen.len(), 13);
        assert!(seen[10].contains("refresh_token=rotated-refresh-token"));
        for check in &seen[11..] {
            assert!(check.contains("authorization: Bearer early-access-token"));
            assert!(check.contains("action: StartupData"));
        }
        assert!(seen[0].contains("authorization: Bearer initial-access-token"));
        assert!(seen[0].contains("action: StartupData"));
        // After StartupData set OWAAppIdType=1, FindConversation sent it!
        assert!(seen[1].contains("cookie: OWAAppIdType=1"));
        // After 401 -> refresh -> retry used the refreshed Bearer token!
        assert!(seen[3].contains("authorization: Bearer refreshed-access-token"));
        assert!(seen[3].contains("x-req-source: Mail"));
        assert!(seen[3].contains("x-anchormailbox: smtp:alex@example.invalid"));
        assert!(seen[5].starts_with("GET /compliancepolicy/api/v1.0/user/label?"));
        assert!(seen[9].starts_with(
            "GET /owa/service.svc/s/GetFileAttachment?id=A%2B%26B&isDownload=true HTTP/"
        ));
        assert!(!seen[9].to_ascii_lowercase().contains("\r\ncookie:"));
        assert!(
            seen[9]
                .to_ascii_lowercase()
                .contains("sec-fetch-site: cross-site")
        );
    }

    #[test]
    fn attachment_downloads_route_to_attachments_office_net_with_encoded_mailbox() {
        let owa = Url::parse("https://outlook.cloud.microsoft").unwrap();
        let url = attachment_download_url(
            ATTACHMENTS_ORIGIN,
            "/owa/service.svc/s/GetFileAttachment?id=A%2B%26B&isDownload=true",
            &owa,
            Some("alex@example.invalid"),
            "20261211008.07",
        )
        .unwrap();
        assert_eq!(url.origin().ascii_serialization(), ATTACHMENTS_ORIGIN);
        assert_eq!(
            url.path(),
            "/owa/alex%40example.invalid/service.svc/s/GetFileAttachment"
        );
        let pairs: std::collections::HashMap<_, _> = url.query_pairs().into_owned().collect();
        assert_eq!(pairs.get("id").map(String::as_str), Some("A+&B"));
        assert_eq!(pairs.get("isDownload").map(String::as_str), Some("true"));
        assert_eq!(
            pairs.get("owa").map(String::as_str),
            Some("outlook.cloud.microsoft")
        );
        assert_eq!(
            pairs.get("scriptVer").map(String::as_str),
            Some("20261211008.07")
        );
    }

    #[test]
    fn writes_never_auto_retry_on_401() {
        let rt = build_runtime().unwrap();
        let (base, server) = rt.block_on(async {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let base = format!("http://{}", listener.local_addr().unwrap());
            let handle = tokio::spawn(async move {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut buf = vec![0u8; 4096];
                let _ = stream.read(&mut buf).await.unwrap();
                stream
                    .write_all(b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                    .await
                    .unwrap();
                1usize
            });
            (base, handle)
        });

        let dir = tempfile::tempdir().unwrap();
        let vault = Vault::at(dir.path().join("rusty-outlook"), MemKeys::default());
        let now = now_unix();
        let state = VaultState {
            origin: base.clone(),
            tenant_id: None,
            address: None,
            primary_mailbox: None,
            access_token: "tok".into(),
            access_expires_at: now + 3600,
            refresh_token: "rt".into(),
            refresh_expires_at: now + 86400,
            early_refresh_after: 0,
            anchor_mailbox: None,
            owa_session_id: None,
            client_version: None,
            user_agent: None,
            cookies: Vec::new(),
        };
        let mut transport = HttpTransport {
            rt,
            http: build_client().unwrap(),
            oauth: OAuthClient::default(),
            vault,
            state,
            cancelled: Arc::new(AtomicBool::new(false)),
            allow_loopback: true,
        };
        let mark = crate::SetRead {
            scope: crate::ReadScope::Message("Ab".parse().unwrap(), "one".parse().unwrap()),
            read: true,
        };
        assert_eq!(
            transport.write_read_state(&mark, &"In".parse().unwrap()),
            Err(Error::Expired)
        );
        assert_eq!(transport.rt.block_on(server).unwrap(), 1);
    }
}
