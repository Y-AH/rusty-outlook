//! One HTTP route, one stateless MCP revision. The SDK models discovery,
//! calls and errors. The beta Events extension also mirrors its name in
//! Mcp-Name and keeps one SSE response alive per subscription.
use super::{Backend, events};
use axum::{
    Json, Router,
    body::to_bytes,
    extract::{Request, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::post,
};
use hyper::server::conn::http1;
use hyper_util::{
    rt::{TokioIo, TokioTimer},
    service::TowerToHyperService,
};
use rmcp::model::{
    CallToolResult, DiscoverResult, ErrorCode, ErrorData, Implementation, JsonRpcError,
    JsonRpcRequest, ProtocolVersion, RequestId, ServerCapabilities,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    sync::{Arc, atomic::Ordering},
    time::Duration,
};
use subtle::ConstantTimeEq;
use tokio::{net::TcpListener, sync::oneshot, task::JoinSet, time};
use zeroize::Zeroizing;

const VERSION: &str = "2026-07-28";
const MAX_CONNECTIONS: usize = 32;

struct Endpoint {
    token: Zeroizing<String>,
    authority: String,
    backend: Backend,
}

pub(crate) async fn serve(
    listener: TcpListener,
    token: Zeroizing<String>,
    backend: Backend,
    mut shutdown: oneshot::Receiver<()>,
) {
    let Ok(address) = listener.local_addr() else {
        return;
    };
    if !address.ip().is_loopback() || token.is_empty() {
        return;
    }
    let endpoint = Arc::new(Endpoint {
        token,
        authority: address.to_string(),
        backend: backend.clone(),
    });
    let app = Router::new()
        .route("/mcp", post(dispatch))
        .with_state(endpoint);
    // Track every socket, including half-open requests. Axum's default server
    // detaches HTTP tasks which would outlive token rotation.
    let mut clients = JoinSet::new();
    let mut check = time::interval(Duration::from_millis(150));
    while backend.alive() {
        tokio::select! {
            biased;
            _ = &mut shutdown => break,
            _ = clients.join_next(), if !clients.is_empty() => {},
            _ = check.tick() => {},
            accepted = listener.accept(), if clients.len() < MAX_CONNECTIONS => {
                let Ok((socket, _)) = accepted else { break };
                let router = TowerToHyperService::new(app.clone());
                clients.spawn(async move {
                    let _ = http1::Builder::new()
                        .timer(TokioTimer::new())
                        .header_read_timeout(Duration::from_secs(5))
                        .max_buf_size(32768)
                        .keep_alive(false)
                        .serve_connection(TokioIo::new(socket), router).await;
                });
            }
        }
        backend
            .events
            .sockets
            .store(clients.len(), Ordering::Relaxed);
    }
    drop(listener);
    backend.events.close();
    // Give healthy streams a chance to flush their termination frame, then
    // also drop slow clients, hanging request bodies and pending reads.
    let _ = time::timeout(Duration::from_millis(100), async {
        while clients.join_next().await.is_some() {}
    })
    .await;
    clients.shutdown().await;
    backend.events.sockets.store(0, Ordering::Relaxed);
}

fn header<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    let mut values = headers.get_all(name).iter();
    let value = values.next()?.to_str().ok()?;
    values.next().is_none().then_some(value)
}

#[derive(Deserialize)]
struct Method {
    method: String,
    params: Value,
}

fn error(id: Option<RequestId>, code: i32, message: &'static str, data: Option<Value>) -> Response {
    let status = if code == -32601 {
        StatusCode::NOT_FOUND
    } else {
        StatusCode::BAD_REQUEST
    };
    (
        status,
        Json(JsonRpcError::new(
            id,
            ErrorData::new(ErrorCode(code), message, data),
        )),
    )
        .into_response()
}

async fn dispatch(State(ep): State<Arc<Endpoint>>, request: Request) -> Response {
    let (parts, body) = request.into_parts();
    let headers = &parts.headers;
    if header(headers, "host") != Some(&ep.authority)
        || (headers.contains_key(header::ORIGIN)
            && header(headers, "origin") != Some(&format!("http://{}", ep.authority)))
    {
        return StatusCode::FORBIDDEN.into_response();
    }
    let valid = header(headers, "authorization")
        .and_then(|a| a.split_once(' '))
        .is_some_and(|(scheme, key)| {
            scheme.eq_ignore_ascii_case("bearer")
                && bool::from(key.as_bytes().ct_eq(ep.token.as_bytes()))
        });
    if !valid {
        return (
            StatusCode::UNAUTHORIZED,
            [(header::WWW_AUTHENTICATE, "Bearer")],
        )
            .into_response();
    }
    if !header(headers, "content-type").is_some_and(|c| {
        c.split(';')
            .next()
            .unwrap_or("")
            .trim()
            .eq_ignore_ascii_case("application/json")
    }) {
        return StatusCode::UNSUPPORTED_MEDIA_TYPE.into_response();
    }
    let accept = header(headers, "accept").unwrap_or_default();
    if !["application/json", "text/event-stream"]
        .iter()
        .all(|expected| {
            accept.split(',').any(|ty| {
                ty.split(';')
                    .next()
                    .unwrap_or("")
                    .trim()
                    .eq_ignore_ascii_case(expected)
            })
        })
    {
        return StatusCode::NOT_ACCEPTABLE.into_response();
    }

    let bytes = match time::timeout(Duration::from_secs(5), to_bytes(body, 64 * 1024)).await {
        Ok(Ok(bytes)) => bytes,
        Ok(Err(_)) => return StatusCode::PAYLOAD_TOO_LARGE.into_response(),
        Err(_) => return StatusCode::REQUEST_TIMEOUT.into_response(),
    };
    let JsonRpcRequest {
        id,
        request: Method { method, mut params },
        ..
    } = match serde_json::from_slice::<JsonRpcRequest<Method>>(&bytes) {
        Ok(r) => r,
        Err(e) if e.is_data() => return error(None, -32600, "Invalid request", None),
        Err(_) => return error(None, -32700, "Parse error", None),
    };
    let meta = &params["_meta"];
    let version = meta["io.modelcontextprotocol/protocolVersion"].as_str();
    let name = params["name"].as_str();
    let named = matches!(method.as_str(), "tools/call" | "events/stream");
    if version.is_none()
        || version != header(headers, "mcp-protocol-version")
        || Some(method.as_str()) != header(headers, "mcp-method")
        || (named && (name.is_none() || name != header(headers, "mcp-name")))
        || (!named && headers.contains_key("mcp-name"))
        || headers
            .keys()
            .any(|key| key.as_str().starts_with("mcp-param-"))
    {
        return error(Some(id), -32020, "MCP header mismatch", None);
    }
    if version != Some(VERSION) {
        return error(
            Some(id),
            -32022,
            "Unsupported protocol version",
            Some(json!({"requested":version,"supported":[VERSION]})),
        );
    }
    let capabilities = &meta["io.modelcontextprotocol/clientCapabilities"];
    if !capabilities.is_object() {
        return error(Some(id), -32602, "Missing client capabilities", None);
    }
    if method.starts_with("events/") && !capabilities["extensions"][events::EXTENSION].is_object() {
        return error(
            Some(id),
            -32021,
            "Missing event capability",
            Some(json!({"requiredCapabilities":{"extensions":{(events::EXTENSION):{}}}})),
        );
    }
    if !ep.backend.alive() {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    let result = match method.as_str() {
        "server/discover" => {
            let mut features = ServerCapabilities::builder().enable_tools().build();
            features.extensions = Some([(events::EXTENSION.into(), Default::default())].into());
            json!(
                DiscoverResult::new(vec![ProtocolVersion::V_2026_07_28], features)
                    .with_server_info(Implementation::new(
                        "rusty-outlook",
                        env!("CARGO_PKG_VERSION")
                    ))
            )
        }
        "ping" => json!({"resultType":"complete"}),
        "events/list" | "tools/list" if !params["cursor"].is_null() => {
            return error(Some(id), -32602, "Unknown cursor", None);
        }
        "tools/list" => {
            json!({"resultType":"complete","ttlMs":0,"cacheScope":"private","tools":ep.backend.tools()})
        }
        "tools/call" => {
            let Some(name) = name else {
                return error(Some(id), -32602, "Missing tool", None);
            };
            if !ep
                .backend
                .tools()
                .as_array()
                .is_some_and(|tools| tools.iter().any(|t| t["name"] == name))
            {
                return error(Some(id), -32602, "Unknown tool", None);
            }
            let arguments = match params.get("arguments") {
                None => json!({}),
                Some(args) if args.is_object() => args.clone(),
                _ => return error(Some(id), -32602, "Invalid arguments", None),
            };
            let output = ep.backend.call(name, arguments).await;
            if !ep.backend.alive() {
                return StatusCode::SERVICE_UNAVAILABLE.into_response();
            }
            match output {
                Ok(data) => json!(CallToolResult::structured(data)),
                Err(message) => json!(CallToolResult::structured_error(json!({"error":message}))),
            }
        }
        "events/list" => events::catalogue(),
        "events/stream" => {
            return match events::stream(ep.backend.events.clone(), json!(id), params.take()) {
                Ok(mut response) => {
                    response
                        .headers_mut()
                        .insert(header::CACHE_CONTROL, "no-store".parse().unwrap());
                    response
                }
                Err((code, msg)) => error(Some(id), code, msg, None),
            };
        }
        _ => return error(Some(id), -32601, "Method not found", None),
    };
    (
        [(header::CACHE_CONTROL, "no-store")],
        Json(json!({"jsonrpc":"2.0","id":id,"result":result})),
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mcp::Hub;
    use axum::body::Body;
    use tokio::{
        io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
        net::TcpStream,
    };

    fn params(method: &str, mut params: Value) -> Value {
        params["_meta"] = json!({
            "io.modelcontextprotocol/protocolVersion":VERSION,
            "io.modelcontextprotocol/clientCapabilities":{"extensions":{(events::EXTENSION):{}}}
        });
        json!({"jsonrpc":"2.0","method":method,"id":"req-1","params":params})
    }

    fn request(method: &str, arguments: Value) -> Request {
        let mut request = Request::post("/mcp")
            .header(header::HOST, "127.0.0.1:43127")
            .header(header::AUTHORIZATION, "Bearer test")
            .header(header::ACCEPT, "application/json, text/event-stream")
            .header(header::CONTENT_TYPE, "application/json")
            .header("mcp-method", method)
            .header("mcp-protocol-version", VERSION);
        if let Some(name) = arguments["name"].as_str() {
            request = request.header("mcp-name", name);
        }
        request
            .body(Body::from(params(method, arguments).to_string()))
            .unwrap()
    }

    async fn json_body(response: Response) -> Value {
        let bytes = to_bytes(response.into_body(), 128 * 1024).await.unwrap();
        serde_json::from_slice(&bytes).unwrap()
    }

    #[tokio::test]
    async fn discovery_catalogues_and_tool_read_use_the_verified_backend() {
        let (hub, queue) = Hub::new();
        let state = State(Arc::new(Endpoint {
            token: Zeroizing::new("test".into()),
            authority: "127.0.0.1:43127".into(),
            backend: hub.start(),
        }));
        let discover = dispatch(state.clone(), request("server/discover", json!({}))).await;
        assert_eq!(discover.status(), StatusCode::OK);
        let discover = json_body(discover).await;
        assert_eq!(discover["result"]["supportedVersions"], json!([VERSION]));
        assert_eq!(
            discover["result"]["capabilities"]["extensions"][events::EXTENSION],
            json!({})
        );
        let catalogue =
            json_body(dispatch(state.clone(), request("events/list", json!({}))).await).await;
        assert_eq!(
            catalogue["result"]["events"][0]["delivery"],
            json!(["push"])
        );
        let tools =
            json_body(dispatch(state.clone(), request("tools/list", json!({}))).await).await;
        assert_eq!(tools["result"]["tools"].as_array().unwrap().len(), 7);
        let call = request(
            "tools/call",
            json!({"name":"mail_read","arguments":{"item_id":"CaseSensitive"}}),
        );
        let response = tokio::spawn(dispatch(state, call));
        tokio::task::yield_now().await;
        let pending = queue.try_recv().unwrap();
        assert_eq!(pending.name, "mail_read");
        assert_eq!(pending.arguments["item_id"], "CaseSensitive");
        pending.reply.send(Ok(json!({"ready":true}))).unwrap();
        let result = json_body(response.await.unwrap()).await;
        assert_eq!(result["result"]["structuredContent"]["ready"], true);
        assert_eq!(result["id"], "req-1");
    }

    #[tokio::test]
    async fn invalid_origin_host_token_headers_and_writes_cannot_reach_worker() {
        let (hub, queue) = Hub::new();
        let state = State(Arc::new(Endpoint {
            token: Zeroizing::new("test".into()),
            authority: "127.0.0.1:43127".into(),
            backend: hub.start(),
        }));
        for (header, value, status) in [
            ("authorization", "Bearer bogus", 401),
            ("origin", "https://example.invalid", 403),
            ("host", "localhost.evil.invalid:43127", 403),
            ("mcp-method", "tools/list", 400),
            ("mcp-name", "mail_read", 400),
            ("mcp-protocol-version", "legacy", 400),
            ("mcp-param-unknown", "unexpected", 400),
            ("accept", "text/html", 406),
        ] {
            let mut call = request("tools/call", json!({"name":"mail_status"}));
            call.headers_mut().insert(header, value.parse().unwrap());
            assert_eq!(
                dispatch(state.clone(), call).await.status(),
                status,
                "{header}"
            );
        }
        let mut oversized = request("tools/list", json!({}));
        *oversized.body_mut() = Body::from("x".repeat(65537));
        assert_eq!(dispatch(state.clone(), oversized).await.status(), 413);
        let mut duplicate = request("tools/list", json!({}));
        duplicate
            .headers_mut()
            .append(header::AUTHORIZATION, "Bearer test".parse().unwrap());
        assert_eq!(dispatch(state.clone(), duplicate).await.status(), 401);
        let mut malformed = request("tools/list", json!({}));
        *malformed.body_mut() = Body::from("{");
        let result = json_body(dispatch(state.clone(), malformed).await).await;
        assert_eq!(result["error"]["code"], -32700);
        assert!(result.get("id").is_none());
        let mut stream = request("events/stream", json!({"name":"mail.received"}));
        stream.headers_mut().remove("mcp-name");
        let result = json_body(dispatch(state.clone(), stream).await).await;
        assert_eq!(result["error"]["code"], -32020);
        assert_eq!(state.backend.events.subscribers(), 0);
        let denied = dispatch(state, request("tools/call", json!({"name":"send"}))).await;
        assert_eq!(json_body(denied).await["error"]["code"], -32602);
        assert!(queue.try_recv().is_err());
    }

    #[tokio::test]
    async fn worker_shutdown_ends_the_stream_without_revoking_or_completing_it() {
        let (hub, _queue) = Hub::new();
        let state = State(Arc::new(Endpoint {
            token: Zeroizing::new("test".into()),
            authority: "127.0.0.1:43127".into(),
            backend: hub.start(),
        }));
        let subscribe = || request("events/stream", json!({"name":"mail.received"}));
        let stream = dispatch(state.clone(), subscribe()).await;
        assert_eq!(stream.status(), StatusCode::OK);
        let body = tokio::spawn(to_bytes(stream.into_body(), 128 * 1024));
        tokio::task::yield_now().await;
        hub.stop();
        let data = time::timeout(Duration::from_secs(1), body)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        let text = std::str::from_utf8(&data).unwrap();
        assert!(text.contains("notifications/events/active"));
        assert!(!text.contains("terminated") && !text.contains("resultType"));
        assert!(!text.contains("Access revoked"));
        assert_eq!(
            dispatch(state, subscribe()).await.status(),
            StatusCode::SERVICE_UNAVAILABLE
        );
    }

    #[tokio::test]
    async fn loopback_stream_heartbeats_and_revocation_close_all_sockets() {
        let (hub, _) = Hub::new();
        let backend = hub.start();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let (stop, rx) = oneshot::channel();
        let task = tokio::spawn(serve(
            listener,
            Zeroizing::new("test".into()),
            backend.clone(),
            rx,
        ));
        let mut conn = TcpStream::connect(address).await.unwrap();
        let mut idle = TcpStream::connect(address).await.unwrap();
        let body = params(
            "events/stream",
            json!({"name":"mail.received","heartbeatMs":1000}),
        )
        .to_string();
        let req = format!(
            "POST /mcp HTTP/1.1\r\nHost: {address}\r\nAuthorization: Bearer test\r\nAccept: application/json, text/event-stream\r\nContent-Type: application/json\r\nMcp-Method: events/stream\r\nMcp-Name: mail.received\r\nMcp-Protocol-Version: {VERSION}\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
        conn.write_all(req.as_bytes()).await.unwrap();
        let mut lines = BufReader::new(conn).lines();
        time::timeout(Duration::from_secs(6), async {
            // Cancelling a second watch should release its resources even
            // when the first stream is still waiting for its heartbeat.
            let mut second = TcpStream::connect(address).await.unwrap();
            second.write_all(req.as_bytes()).await.unwrap();
            while backend.events.subscribers() != 2 {
                tokio::task::yield_now().await;
            }
            drop(second);
            while backend.events.subscribers() != 1 {
                time::sleep(Duration::from_millis(10)).await;
            }
            for method in ["active", "heartbeat", "event", "terminated"] {
                let frame: Value = loop {
                    let line = lines.next_line().await.unwrap().unwrap();
                    if let Some(data) = line.strip_prefix("data:") {
                        break serde_json::from_str(data).unwrap();
                    }
                };
                assert_eq!(frame["method"], format!("notifications/events/{method}"));
                assert_eq!(
                    frame["params"]["_meta"]["io.modelcontextprotocol/subscriptionId"],
                    "req-1"
                );
                if method == "heartbeat" {
                    backend.events.test_publish("one");
                }
                if method == "terminated" {
                    assert_eq!(
                        frame["params"]["error"],
                        json!({"code":-32024,"message":"Access revoked"})
                    );
                }
                if method == "event" {
                    assert_eq!(frame["params"]["data"]["item_id"], "one");
                    backend.events.revoke();
                    hub.stop();
                }
            }
            task.await.unwrap();
            assert_eq!(backend.events.subscribers(), 0);
            assert_eq!(backend.events.connections(), 0);
            assert_eq!(idle.read(&mut [0; 1]).await.unwrap(), 0);
            assert!(TcpStream::connect(address).await.is_err());
        })
        .await
        .unwrap();
        drop(stop);
    }
}
