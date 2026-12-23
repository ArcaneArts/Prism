use std::collections::{BTreeMap, HashMap};
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::body::{to_bytes, Body};
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::State;
use axum::http::{HeaderMap, HeaderName, HeaderValue, Method, Request, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use futures::{SinkExt, StreamExt};
use prism_crypto::verify_relay_challenge;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use subtle::ConstantTimeEq;
use tokio::net::TcpListener;
use tokio::sync::{mpsc, oneshot, watch, Mutex, RwLock};
use tower_http::cors::{Any, CorsLayer};
use tracing::{info, warn};
use uuid::Uuid;

use crate::protocol::RelayTunnelMessage;

const MAX_RELAY_BODY_BYTES: usize = 32 * 1024 * 1024;
const NONCE_TTL: Duration = Duration::from_secs(90);
const RELAY_AUTH: HeaderName = HeaderName::from_static("x-prism-relay-auth");

#[derive(Debug, Clone)]
pub struct RelayConfig {
    pub bind_addr: SocketAddr,
    pub worker_secret: String,
}

struct WorkerTunnel {
    id: Uuid,
    tx: mpsc::Sender<RelayTunnelMessage>,
    keys: HashMap<String, Vec<u8>>,
    native_hls: BTreeMap<Uuid, Vec<u8>>,
    client_tokens: HashMap<String, (String, Instant)>,
}

impl WorkerTunnel {
    fn permits(&self, req: &Request<Body>) -> bool {
        if let Some(token) = req.headers().get("X-Prism-Relay-Token") {
            return token
                .to_str()
                .ok()
                .and_then(|value| self.client_tokens.get(value))
                .is_some_and(|(key, expiry)| {
                    *expiry > Instant::now() && self.keys.contains_key(key)
                });
        }
        if !matches!(*req.method(), Method::GET | Method::HEAD) || req.uri().query().is_some() {
            return false;
        }
        let Some(path) = req.uri().path().strip_prefix("/api/v1/transcode/") else {
            return false;
        };
        let Some((id, rest)) = path.split_once("/native/") else {
            return false;
        };
        let Some((token, asset)) = rest.split_once('/') else {
            return false;
        };
        let Ok(id) = Uuid::parse_str(id) else {
            return false;
        };
        let Some((stem, "m3u8" | "mp4" | "m4s")) = asset.rsplit_once('.') else {
            return false;
        };
        if stem.is_empty()
            || !stem
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
        {
            return false;
        }
        self.native_hls
            .get(&id)
            .is_some_and(|hash| bool::from(hash.ct_eq(&prism_crypto::hash_token(token))))
    }
}

#[derive(Clone)]
struct RelayState {
    worker_secret: String,
    tunnel: Arc<RwLock<Option<WorkerTunnel>>>,
    /// Pending HTTP requests awaiting worker response over the tunnel.
    pending: Arc<Mutex<HashMap<Uuid, oneshot::Sender<RelayTunnelMessage>>>>,
    /// Short-lived issued challenge nonces for client linkage verification.
    nonces: Arc<Mutex<HashMap<String, Instant>>>,
}

impl RelayState {
    fn new(worker_secret: String) -> Self {
        Self {
            worker_secret,
            tunnel: Arc::new(RwLock::new(None)),
            pending: Arc::new(Mutex::new(HashMap::new())),
            nonces: Arc::new(Mutex::new(HashMap::new())),
        }
    }
}

pub struct RelayHandle {
    pub local_addr: SocketAddr,
    shutdown_tx: watch::Sender<bool>,
    server_task: tokio::task::JoinHandle<()>,
}

impl RelayHandle {
    pub async fn start(config: RelayConfig) -> anyhow::Result<Self> {
        let listener = TcpListener::bind(config.bind_addr).await?;
        let local_addr = listener.local_addr()?;
        let state = RelayState::new(config.worker_secret);
        let (shutdown_tx, mut shutdown_rx) = watch::channel(false);

        let router = build_relay_router(state);
        let server_task = tokio::spawn(async move {
            let _ = axum::serve(listener, router)
                .with_graceful_shutdown(async move {
                    loop {
                        if *shutdown_rx.borrow() {
                            break;
                        }
                        if shutdown_rx.changed().await.is_err() {
                            break;
                        }
                    }
                })
                .await;
        });

        Ok(Self {
            local_addr,
            shutdown_tx,
            server_task,
        })
    }

    pub async fn shutdown(self) {
        let _ = self.shutdown_tx.send(true);
        let _ = self.server_task.await;
    }
}

fn build_relay_router(state: RelayState) -> Router {
    let cors = CorsLayer::new()
        .allow_origin(Any)
        .allow_methods(Any)
        .allow_headers(Any)
        .expose_headers([
            RELAY_AUTH,
            axum::http::header::ETAG,
            HeaderName::from_static("upload-offset"),
        ]);

    Router::new()
        .route("/_relay/health", get(relay_health))
        .route("/_relay/worker/connect", get(worker_ws_connect))
        .route("/_relay/challenge", get(issue_challenge))
        .route("/_relay/auth", post(authenticate_client_linkage))
        .fallback(forward_client_request)
        .layer(cors)
        .with_state(state)
}

async fn relay_health(State(state): State<RelayState>) -> Json<serde_json::Value> {
    let tunnel = state.tunnel.read().await;
    let connected = tunnel.is_some();
    let key_count = tunnel.as_ref().map_or(0, |worker| worker.keys.len());
    Json(serde_json::json!({
        "ok": true,
        "worker_connected": connected,
        "linked_devices": key_count,
    }))
}

async fn worker_ws_connect(
    ws: WebSocketUpgrade,
    State(state): State<RelayState>,
    headers: HeaderMap,
) -> Response {
    let provided = headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.strip_prefix("Bearer "))
        .unwrap_or("");

    let secret_ok: bool = provided
        .as_bytes()
        .ct_eq(state.worker_secret.as_bytes())
        .into();
    if !secret_ok {
        return (StatusCode::UNAUTHORIZED, "invalid worker secret").into_response();
    }

    let worker_id = headers
        .get("X-Prism-Worker-Id")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("unknown")
        .to_string();

    ws.on_upgrade(move |socket| handle_worker_tunnel(socket, state, worker_id))
}

async fn handle_worker_tunnel(socket: WebSocket, state: RelayState, worker_id: String) {
    let (mut ws_sink, mut ws_stream) = socket.split();
    let (tx, mut rx) = mpsc::channel::<RelayTunnelMessage>(256);

    let id = Uuid::now_v7();
    *state.tunnel.write().await = Some(WorkerTunnel {
        id,
        tx,
        keys: HashMap::new(),
        native_hls: BTreeMap::new(),
        client_tokens: HashMap::new(),
    });
    info!(worker_id = %worker_id, "1:1 worker connected to prism-relay");

    let send_task = tokio::spawn(async move {
        while let Some(msg) = rx.recv().await {
            if let Ok(json) = serde_json::to_string(&msg) {
                if ws_sink.send(Message::Text(json.into())).await.is_err() {
                    break;
                }
            }
        }
    });

    while let Some(Ok(frame)) = ws_stream.next().await {
        match frame {
            Message::Text(txt) => {
                if let Ok(msg) = serde_json::from_str::<RelayTunnelMessage>(&txt) {
                    match msg {
                        RelayTunnelMessage::SyncKeys {
                            keys, native_hls, ..
                        } => {
                            let mut map = HashMap::new();
                            for (kid, hash_hex) in keys {
                                if let Ok(bytes) = hex::decode(hash_hex) {
                                    map.insert(kid, bytes);
                                }
                            }
                            let mut slot = state.tunnel.write().await;
                            let Some(tunnel) = slot.as_mut().filter(|tunnel| tunnel.id == id)
                            else {
                                break;
                            };
                            let now = Instant::now();
                            tunnel.client_tokens.retain(|_, (key, expiry)| {
                                *expiry > now
                                    && map
                                        .get(key)
                                        .is_some_and(|hash| Some(hash) == tunnel.keys.get(key))
                            });
                            tunnel.keys = map;
                            tunnel.native_hls = native_hls;
                        }
                        RelayTunnelMessage::HttpResponse { req_id, .. } => {
                            if let Some(waiter) = state.pending.lock().await.remove(&req_id) {
                                let _ = waiter.send(msg);
                            }
                        }
                        RelayTunnelMessage::HttpRequest { .. } => {}
                    }
                }
            }
            Message::Close(_) => break,
            _ => {}
        }
    }

    send_task.abort();
    {
        let mut guard = state.tunnel.write().await;
        if guard.as_ref().is_some_and(|tunnel| tunnel.id == id) {
            *guard = None;
        }
    }
    warn!(worker_id = %worker_id, "1:1 worker disconnected from prism-relay");
}

#[derive(Serialize)]
struct ChallengeResponse {
    nonce_hex: String,
}

async fn issue_challenge(State(state): State<RelayState>) -> Json<ChallengeResponse> {
    let mut raw = [0u8; 16];
    rand::rngs::OsRng.fill_bytes(&mut raw);
    let nonce_hex = hex::encode(raw);
    let mut map = state.nonces.lock().await;
    map.retain(|_, ts| ts.elapsed() < NONCE_TTL);
    map.insert(nonce_hex.clone(), Instant::now());
    Json(ChallengeResponse { nonce_hex })
}

#[derive(Deserialize)]
struct RelayAuthRequest {
    key_id: String,
    nonce_hex: String,
    proof_hex: String,
}

#[derive(Serialize)]
struct RelayAuthResponse {
    relay_session_token: String,
}

async fn authenticate_client_linkage(
    State(state): State<RelayState>,
    Json(req): Json<RelayAuthRequest>,
) -> Response {
    let valid_nonce = {
        let mut map = state.nonces.lock().await;
        map.remove(&req.nonce_hex)
            .is_some_and(|ts| ts.elapsed() < NONCE_TTL)
    };
    if !valid_nonce {
        return (
            StatusCode::FORBIDDEN,
            "invalid or expired relay challenge nonce",
        )
            .into_response();
    }

    let mut slot = state.tunnel.write().await;
    let Some(tunnel) = slot.as_mut() else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            "target prism-worker is offline",
        )
            .into_response();
    };
    let Some(hash) = tunnel.keys.get(&req.key_id) else {
        return (
            StatusCode::FORBIDDEN,
            "unknown or revoked client linkage key",
        )
            .into_response();
    };

    let Ok(nonce_bytes) = hex::decode(&req.nonce_hex) else {
        return (StatusCode::BAD_REQUEST, "invalid nonce_hex").into_response();
    };
    let Ok(proof_bytes) = hex::decode(&req.proof_hex) else {
        return (StatusCode::BAD_REQUEST, "invalid proof_hex").into_response();
    };

    if !verify_relay_challenge(hash, &nonce_bytes, &proof_bytes) {
        return (
            StatusCode::FORBIDDEN,
            "linkage key proof verification failed",
        )
            .into_response();
    }

    let mut tok_bytes = [0u8; 24];
    rand::rngs::OsRng.fill_bytes(&mut tok_bytes);
    let relay_session_token = hex::encode(tok_bytes);
    tunnel.client_tokens.insert(
        relay_session_token.clone(),
        (req.key_id, Instant::now() + Duration::from_secs(3600)),
    );

    Json(RelayAuthResponse {
        relay_session_token,
    })
    .into_response()
}

async fn forward_client_request(State(state): State<RelayState>, req: Request<Body>) -> Response {
    let tx = {
        let slot = state.tunnel.read().await;
        let Some(tunnel) = slot.as_ref() else {
            return (
                StatusCode::SERVICE_UNAVAILABLE,
                "target prism-worker is offline",
            )
                .into_response();
        };
        if !tunnel.permits(&req) {
            return (
                StatusCode::FORBIDDEN,
                [(RELAY_AUTH, "required")],
                "relay requires valid client linkage authentication (POST /_relay/auth)",
            )
                .into_response();
        }
        tunnel.tx.clone()
    };

    let method = req.method().to_string();
    let path_and_query = req
        .uri()
        .path_and_query()
        .map(|pq| pq.as_str().to_string())
        .unwrap_or_else(|| "/".to_string());
    let mut forwarded_headers = Vec::new();
    for (name, val) in req.headers() {
        let n = name.as_str();
        if n.eq_ignore_ascii_case("host") || n.eq_ignore_ascii_case("x-prism-relay-token") {
            continue;
        }
        if let Ok(v) = val.to_str() {
            forwarded_headers.push((n.to_string(), v.to_string()));
        }
    }

    let body_bytes = match to_bytes(req.into_body(), MAX_RELAY_BODY_BYTES).await {
        Ok(b) => b,
        Err(_) => return (StatusCode::PAYLOAD_TOO_LARGE, "request body too large").into_response(),
    };

    let req_id = Uuid::now_v7();
    let (resp_tx, resp_rx) = oneshot::channel();
    state.pending.lock().await.insert(req_id, resp_tx);

    if tx
        .send(RelayTunnelMessage::HttpRequest {
            req_id,
            method,
            path_and_query,
            headers: forwarded_headers,
            body_b64: STANDARD.encode(&body_bytes),
        })
        .await
        .is_err()
    {
        state.pending.lock().await.remove(&req_id);
        return (StatusCode::BAD_GATEWAY, "worker tunnel closed").into_response();
    }

    match tokio::time::timeout(Duration::from_secs(30), resp_rx).await {
        Ok(Ok(RelayTunnelMessage::HttpResponse {
            status,
            headers,
            body_b64,
            ..
        })) => {
            let decoded = STANDARD.decode(body_b64).unwrap_or_default();
            let mut builder = Response::builder()
                .status(StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_GATEWAY));
            for (k, v) in headers {
                if let (Ok(hn), Ok(hv)) = (
                    HeaderName::from_bytes(k.as_bytes()),
                    HeaderValue::from_str(&v),
                ) {
                    if hn != RELAY_AUTH {
                        builder = builder.header(hn, hv);
                    }
                }
            }
            builder
                .body(Body::from(decoded))
                .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
        }
        _ => {
            state.pending.lock().await.remove(&req_id);
            (StatusCode::GATEWAY_TIMEOUT, "worker response timed out").into_response()
        }
    }
}
