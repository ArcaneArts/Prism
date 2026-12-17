//! `GET /api/v1/ws`: the event socket. Each connection forwards only the events its session may
//! see (see [`crate::events`]). It follows the session, not the access token it opened with:
//! every few seconds it re-reads the session's profile, libraries and limits, and it closes once
//! the session is revoked or expires or the account is disabled.

use std::time::Duration;

use axum::extract::ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade};
use axum::extract::State;
use axum::response::IntoResponse;
use tokio::sync::broadcast::error::RecvError;

use crate::auth::AuthUser;
use crate::events::Viewer;
use crate::state::WorkerState;

/// How often a socket re-reads what its session may see.
const REFRESH: Duration = Duration::from_secs(5);

/// Close code for an ended session: clients reconnect with a fresh token, or sign in again.
const SESSION_ENDED: u16 = 4401;

pub async fn ws_handler(
    ws: WebSocketUpgrade,
    State(state): State<WorkerState>,
    auth: AuthUser,
) -> impl IntoResponse {
    ws.on_upgrade(move |socket| handle_socket(socket, state, auth))
}

async fn handle_socket(mut socket: WebSocket, state: WorkerState, auth: AuthUser) {
    // Subscribe first, so nothing emitted while the viewer loads is missed.
    let mut rx = state.events.subscribe();
    let mut viewer = match Viewer::load(&state, auth.user.id, auth.session_id).await {
        Ok(Some(v)) => v,
        Ok(None) => return close(socket, SESSION_ENDED, "session ended").await,
        Err(e) => {
            tracing::warn!(error = %e, "event socket could not load its session");
            return close(socket, 1011, "try again").await;
        }
    };
    let mut refresh = tokio::time::interval(REFRESH);
    refresh.tick().await;
    loop {
        tokio::select! {
            evt = rx.recv() => match evt {
                Ok(routed) => {
                    if !viewer.may_see(&routed.route) {
                        continue;
                    }
                    let Ok(text) = serde_json::to_string(&routed.event) else { continue };
                    if socket.send(Message::Text(text.into())).await.is_err() {
                        break;
                    }
                }
                Err(RecvError::Lagged(_)) => continue,
                Err(RecvError::Closed) => break,
            },
            _ = refresh.tick() => match Viewer::load(&state, viewer.user_id, viewer.session_id).await {
                Ok(Some(v)) => viewer = v,
                Ok(None) => return close(socket, SESSION_ENDED, "session ended").await,
                // Keep the last known view through a database hiccup.
                Err(e) => tracing::warn!(error = %e, "event socket could not refresh its session"),
            },
            incoming = socket.recv() => match incoming {
                Some(Ok(Message::Ping(p))) => {
                    if socket.send(Message::Pong(p)).await.is_err() {
                        break;
                    }
                }
                Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
                _ => {}
            },
        }
    }
}

async fn close(mut socket: WebSocket, code: u16, reason: &'static str) {
    let _ = socket
        .send(Message::Close(Some(CloseFrame {
            code,
            reason: reason.into(),
        })))
        .await;
}
