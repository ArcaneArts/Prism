use std::time::Duration;

use axum::body::{to_bytes, Body};
use axum::http::{HeaderName, HeaderValue, Method, Request};
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use futures::{SinkExt, StreamExt};
use prism_db::repos::{sessions as sessions_repo, worker as worker_repo};
use prism_protocol::{RelayTunnelMessage, ServerEvent};
use tokio::sync::watch;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::Message;
use tower::ServiceExt;
use tracing::{debug, info, warn};

use crate::build_router;
use crate::state::WorkerState;

pub(crate) const MAX_RESPONSE_BODY_BYTES: usize = 32 * 1024 * 1024;

#[derive(Clone, Copy)]
pub(crate) struct RelayFileOffset(pub u64);

/// Background 1:1 relay publisher task.
/// Watches `worker_config.relay_config`; when enabled, holds a persistent outbound WebSocket
/// tunnel to the single configured `prism-relay`, syncs active client linkage-key hashes, and
/// dispatches forwarded HTTP requests directly against the local Axum router.
pub fn spawn_relay_publisher(
    state: WorkerState,
    mut shutdown_rx: watch::Receiver<bool>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        loop {
            if *shutdown_rx.borrow() {
                break;
            }
            let maybe_cfg = load_enabled_relay_config(&state).await;
            let Some((relay_url, worker_secret)) = maybe_cfg else {
                tokio::select! {
                    _ = tokio::time::sleep(Duration::from_millis(500)) => {}
                    _ = state.relay_changed.notified() => {}
                    _ = shutdown_rx.changed() => {
                        if *shutdown_rx.borrow() { break; }
                    }
                }
                continue;
            };

            let ws_url = to_worker_ws_url(&relay_url);
            let Ok(mut req) = ws_url.as_str().into_client_request() else {
                tokio::time::sleep(Duration::from_secs(2)).await;
                continue;
            };
            if let Ok(auth_val) = HeaderValue::from_str(&format!("Bearer {worker_secret}")) {
                req.headers_mut()
                    .insert(axum::http::header::AUTHORIZATION, auth_val);
            }
            if let Ok(wid_val) = HeaderValue::from_str(state.identity.worker_id()) {
                req.headers_mut()
                    .insert(HeaderName::from_static("x-prism-worker-id"), wid_val);
            }

            match tokio_tungstenite::connect_async(req).await {
                Ok((ws_stream, _)) => {
                    info!(relay_url = %relay_url, "connected outbound to 1:1 prism-relay");
                    state
                        .relay_connected
                        .store(true, std::sync::atomic::Ordering::Relaxed);
                    state.emit(ServerEvent::RelayStatus { connected: true });
                    let (mut ws_sink, mut ws_read) = ws_stream.split();
                    let router = build_router(state.clone());

                    let mut sync_tick = tokio::time::interval(Duration::from_millis(500));
                    let mut last_keys_snapshot = String::new();

                    loop {
                        tokio::select! {
                            _ = shutdown_rx.changed() => {
                                if *shutdown_rx.borrow() {
                                    let _ = ws_sink.close().await;
                                    return;
                                }
                            }
                            _ = state.relay_changed.notified() => sync_tick.reset_immediately(),
                            _ = sync_tick.tick() => {
                                // Check if relay was disabled or config changed
                                if load_enabled_relay_config(&state).await != Some((relay_url.clone(), worker_secret.clone())) {
                                    let _ = ws_sink.close().await;
                                    break;
                                }
                                if let Some(update) = keys_update(&state, &mut last_keys_snapshot).await {
                                    if ws_sink.send(update).await.is_err() {
                                        break;
                                    }
                                }
                            }
                            incoming = ws_read.next() => {
                                match incoming {
                                    Some(Ok(Message::Text(txt))) => {
                                        if let Ok(RelayTunnelMessage::HttpRequest { req_id, method, path_and_query, headers, body_b64, file_offset }) = serde_json::from_str::<RelayTunnelMessage>(&txt) {
                                            let resp_msg = dispatch_local_http(&router, req_id, &method, &path_and_query, headers, &body_b64, file_offset).await;
                                            if method == "POST" && path_and_query.split('?').next() == Some("/api/v1/playback/session") {
                                                if let Some(update) = keys_update(&state, &mut last_keys_snapshot).await {
                                                    if ws_sink.send(update).await.is_err() {
                                                        break;
                                                    }
                                                }
                                            }
                                            if let Ok(json) = serde_json::to_string(&resp_msg) {
                                                if ws_sink.send(Message::Text(json.into())).await.is_err() {
                                                    break;
                                                }
                                            }
                                        }
                                    }
                                    Some(Ok(Message::Close(_))) | None => break,
                                    Some(Err(e)) => {
                                        debug!(error = %e, "relay ws read error");
                                        break;
                                    }
                                    _ => {}
                                }
                            }
                        }
                    }

                    state
                        .relay_connected
                        .store(false, std::sync::atomic::Ordering::Relaxed);
                    state.emit(ServerEvent::RelayStatus { connected: false });
                }
                Err(e) => {
                    warn!(relay_url = %relay_url, error = %e, "failed to connect to 1:1 prism-relay; retrying");
                    tokio::select! {
                        _ = tokio::time::sleep(Duration::from_secs(1)) => {}
                        _ = shutdown_rx.changed() => {
                            if *shutdown_rx.borrow() { break; }
                        }
                    }
                }
            }
        }
    })
}

async fn load_enabled_relay_config(state: &WorkerState) -> Option<(String, String)> {
    let cfg = worker_repo::get_worker_config(state.db.pool())
        .await
        .ok()??;
    let val = cfg.relay_config?;
    let enabled = val
        .get("enabled")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let url = val
        .get("relay_url")
        .and_then(|v| v.as_str())?
        .trim()
        .to_string();
    let secret = val
        .get("worker_secret")
        .and_then(|v| v.as_str())?
        .trim()
        .to_string();
    if enabled && !url.is_empty() && !secret.is_empty() {
        Some((url, secret))
    } else {
        None
    }
}

fn to_worker_ws_url(relay_url: &str) -> String {
    let trimmed = relay_url.trim_end_matches('/');
    let ws_base = if let Some(rest) = trimmed.strip_prefix("https://") {
        format!("wss://{rest}")
    } else if let Some(rest) = trimmed.strip_prefix("http://") {
        format!("ws://{rest}")
    } else {
        trimmed.to_string()
    };
    format!("{ws_base}/_relay/worker/connect")
}

async fn keys_update(state: &WorkerState, previous: &mut String) -> Option<Message> {
    let snapshot = match build_sync_keys_msg(state).await {
        Ok(snapshot) => snapshot,
        Err(error) => {
            warn!(%error, "could not sync relay access");
            return None;
        }
    };
    let json = serde_json::to_string(&snapshot).ok()?;
    if *previous == json {
        return None;
    }
    previous.clone_from(&json);
    Some(Message::Text(json.into()))
}

async fn build_sync_keys_msg(state: &WorkerState) -> prism_core::Result<RelayTunnelMessage> {
    let active = sessions_repo::list_active_relay_keys(state.db.pool()).await?;
    let keys = active
        .into_iter()
        .map(|k| (k.key_id, hex::encode(k.key_hash)))
        .collect();
    let conversions = state
        .transcoder
        .active_sessions()
        .await
        .into_iter()
        .map(|(id, _)| id)
        .collect();
    let grants = state.live.relay_grants(&conversions);
    let mut native_hls = std::collections::BTreeMap::new();
    let mut native_files = std::collections::BTreeMap::new();
    let mut native_subtitles = std::collections::BTreeMap::new();
    if !grants.is_empty() {
        let sessions: Vec<_> = grants.iter().map(|grant| grant.sign_in).collect();
        let linked: std::collections::HashSet<_> =
            sessions_repo::linked_sessions(state.db.pool(), &sessions)
                .await?
                .into_iter()
                .collect();
        for grant in grants {
            if linked.contains(&grant.sign_in) {
                if let Some(hash) = grant.file {
                    native_files.insert(grant.session_id, hash);
                }
                if let Some(hash) = grant.hls {
                    native_hls.insert(grant.session_id, hash);
                }
                if let Some(hash) = grant.subtitles {
                    native_subtitles.insert(grant.session_id, hash);
                }
            }
        }
    }
    Ok(RelayTunnelMessage::SyncKeys {
        worker_id: state.identity.worker_id().to_string(),
        keys,
        native_hls,
        native_files,
        native_subtitles,
    })
}

async fn dispatch_local_http(
    router: &axum::Router,
    req_id: uuid::Uuid,
    method: &str,
    path_and_query: &str,
    headers: Vec<(String, String)>,
    body_b64: &str,
    file_offset: Option<u64>,
) -> RelayTunnelMessage {
    let parsed_method = Method::from_bytes(method.as_bytes()).unwrap_or(Method::GET);
    let body_bytes = STANDARD.decode(body_b64).unwrap_or_default();
    let mut builder = Request::builder().method(parsed_method).uri(path_and_query);
    for (k, v) in headers {
        if let (Ok(hn), Ok(hv)) = (
            HeaderName::from_bytes(k.as_bytes()),
            HeaderValue::from_str(&v),
        ) {
            builder = builder.header(hn, hv);
        }
    }
    let req = match builder.body(Body::from(body_bytes)) {
        Ok(mut r) => {
            // Only the tunnel sets this, so traffic and "now playing" can tell relay from local.
            r.extensions_mut().insert(crate::dashboard::ViaRelay);
            if let Some(offset) = file_offset {
                r.extensions_mut().insert(RelayFileOffset(offset));
            }
            r
        }
        Err(_) => {
            return RelayTunnelMessage::HttpResponse {
                req_id,
                status: 400,
                headers: vec![],
                body_b64: String::new(),
            }
        }
    };

    match router.clone().oneshot(req).await {
        Ok(resp) => {
            let status = resp.status().as_u16();
            let mut resp_headers = Vec::new();
            for (k, v) in resp.headers() {
                if let Ok(vs) = v.to_str() {
                    resp_headers.push((k.as_str().to_string(), vs.to_string()));
                }
            }
            let Ok(bytes) = to_bytes(resp.into_body(), MAX_RESPONSE_BODY_BYTES).await else {
                return RelayTunnelMessage::HttpResponse {
                    req_id,
                    status: 502,
                    headers: vec![],
                    body_b64: String::new(),
                };
            };
            RelayTunnelMessage::HttpResponse {
                req_id,
                status,
                headers: resp_headers,
                body_b64: STANDARD.encode(&bytes),
            }
        }
        Err(_) => RelayTunnelMessage::HttpResponse {
            req_id,
            status: 500,
            headers: vec![],
            body_b64: String::new(),
        },
    }
}
