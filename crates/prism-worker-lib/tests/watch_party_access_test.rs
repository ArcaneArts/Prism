mod common;

use std::time::Duration;

use common::Harness;
use futures::{SinkExt, StreamExt};
use prism_core::{ClientTab, IdentificationState, ItemKind};
use prism_db::repos::{catalog, watch_party};
use prism_protocol::{AuthResponse, WatchPartyRoomDto};
use reqwest::StatusCode;
use serde_json::{json, Value};
use tokio_tungstenite::tungstenite::{Error, Message};
use tokio_tungstenite::{connect_async, MaybeTlsStream, WebSocketStream};

type Socket = WebSocketStream<MaybeTlsStream<tokio::net::TcpStream>>;

struct Party {
    server: Harness,
    guest: AuthResponse,
    room: WatchPartyRoomDto,
    _media: tempfile::TempDir,
}

impl Party {
    async fn login(server: &Harness) -> AuthResponse {
        serde_json::from_value(server.post("/api/v1/auth/login", json!({
            "username": "guest", "password": "guest-password", "device_id": "guest-device",
            "device_name": "Guest", "platform": "web"
        })).await).unwrap()
    }

    async fn start() -> Self {
        let media = tempfile::tempdir().unwrap();
        let server = Harness::start(media.path(), None).await;
        let pool = server.worker.state.db.pool();
        let movie = catalog::create_media_item(
            pool,
            server.library.id,
            None,
            ItemKind::Movie,
            ClientTab::Watch,
            IdentificationState::Matched,
            "Movie night",
            None,
            None,
            Some(120_000),
            &json!({}),
        )
        .await
        .unwrap();
        sqlx::query("UPDATE media_items SET content_rating = 'PG' WHERE id = $1")
            .bind(movie.id)
            .execute(pool)
            .await
            .unwrap();
        let user = server.post("/api/v1/admin/users", json!({
            "username": "guest", "display_name": "Guest", "password": "guest-password", "is_admin": false
        })).await;
        server
            .put(
                &format!(
                    "/api/v1/admin/users/{}/permissions",
                    user["id"].as_str().unwrap()
                ),
                json!({"permissions": [{"library_id": server.library.id, "access_level": "read",
                "can_delete": false, "can_download": false}]}),
            )
            .await;
        let guest = Self::login(&server).await;
        let room = serde_json::from_value(
            server
                .post(
                    "/api/v1/watch-party",
                    json!({"item_id": movie.id, "control_mode": "open"}),
                )
                .await,
        )
        .unwrap();
        let party = Self {
            server,
            guest,
            room,
            _media: media,
        };
        party.join().await.error_for_status().unwrap();
        party
    }

    async fn post(&self, path: &str, body: Value) -> reqwest::Response {
        self.server
            .http
            .post(format!("{}/api/v1/{path}", self.server.base))
            .bearer_auth(&self.guest.access_token)
            .json(&body)
            .send()
            .await
            .unwrap()
    }

    async fn join(&self) -> reqwest::Response {
        self.post(
            "watch-party/join",
            json!({"invite_code": self.room.invite_code}),
        )
        .await
    }

    async fn leave(&self) {
        self.post(&format!("watch-party/{}/leave", self.room.id), json!({}))
            .await
            .error_for_status()
            .unwrap();
    }

    async fn join_as_kids(&self) -> String {
        let profile: Value = self.post("me/profiles", json!({
            "name": "Kids", "is_kids": true, "max_content_rating": "PG", "allow_unrated": false
        })).await.error_for_status().unwrap().json().await.unwrap();
        self.post("me/profiles/select", json!({"profile_id": profile["id"]}))
            .await
            .error_for_status()
            .unwrap();
        assert_eq!(self.join().await.status(), StatusCode::CONFLICT);
        self.post(
            "me/profiles/select",
            json!({"profile_id": null, "password": "guest-password"}),
        )
        .await
        .error_for_status()
        .unwrap();
        self.leave().await;
        self.post("me/profiles/select", json!({"profile_id": profile["id"]}))
            .await
            .error_for_status()
            .unwrap();
        self.join().await.error_for_status().unwrap();
        format!(
            "/api/v1/admin/users/{}/profiles/{}",
            self.guest.user.id,
            profile["id"].as_str().unwrap()
        )
    }

    fn url(&self, token: &str) -> String {
        format!(
            "ws://{}{}?token={token}",
            self.server.worker.local_addr, self.room.ws_path
        )
    }

    async fn open(&self, token: &str) -> Socket {
        let (mut socket, _) = connect_async(self.url(token)).await.unwrap();
        assert_eq!(next(&mut socket).await["type"], "welcome");
        assert_eq!(next(&mut socket).await["type"], "members");
        socket
    }

    async fn hidden(&self, token: &str) {
        let list = format!("{}/api/v1/watch-party", self.server.base);
        let detail = format!("{list}/{}", self.room.id);
        let rooms: Vec<WatchPartyRoomDto> = common::get(&self.server.http, list, token).await;
        assert!(
            rooms.is_empty(),
            "another profile or a revoked viewer saw the room"
        );
        for request in [
            self.server.http.get(&detail),
            self.server.http.delete(&detail),
            self.server.http.post(format!("{detail}/leave")),
        ] {
            assert_eq!(
                request.bearer_auth(token).send().await.unwrap().status(),
                StatusCode::FORBIDDEN
            );
        }
        assert!(matches!(connect_async(self.url(token)).await,
            Err(Error::Http(response)) if response.status() == StatusCode::FORBIDDEN));
    }
}

async fn next(socket: &mut Socket) -> Value {
    let frame = tokio::time::timeout(Duration::from_secs(5), socket.next())
        .await
        .expect("room did not respond")
        .unwrap()
        .unwrap();
    serde_json::from_str(frame.to_text().unwrap()).unwrap()
}

async fn next_non_presence(socket: &mut Socket) -> Value {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let event = next(socket).await;
            if event["type"] != "members" {
                return event;
            }
        }
    })
    .await
    .expect("only presence updates received")
}

async fn expect_closed(socket: &mut Socket) {
    let event = next_non_presence(socket).await;
    assert_eq!(
        event["type"], "closed",
        "received a private frame after losing access: {event}"
    );
    assert!(matches!(
        tokio::time::timeout(Duration::from_secs(2), socket.next())
            .await
            .unwrap(),
        Some(Ok(Message::Close(_))) | None
    ));
}

async fn send(socket: &mut Socket, event: Value) {
    socket.send(Message::text(event.to_string())).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn logout_after_rotation_stops_room_commands_and_chat() {
    let party = Party::start().await;
    let mut guest = party.open(&party.guest.access_token).await;
    let rotated: AuthResponse = party
        .post(
            "auth/refresh",
            json!({"refresh_token": party.guest.refresh_token}),
        )
        .await
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    send(&mut guest, json!({"type": "chat", "text": "still here"})).await;
    assert_eq!(
        next_non_presence(&mut guest).await["message"]["text"],
        "still here"
    );
    let mut second = party.open(&rotated.access_token).await;
    party
        .server
        .http
        .post(format!("{}/api/v1/auth/logout", party.server.base))
        .bearer_auth(&rotated.access_token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    send(&mut guest, json!({"type": "chat", "text": "signed out"})).await;
    send(&mut second, json!({"type": "seek", "position_ms": 42000})).await;
    expect_closed(&mut guest).await;
    expect_closed(&mut second).await;
    let pool = party.server.worker.state.db.pool();
    let events = watch_party::recent_events(pool, party.room.id, &["chat", "seek"], 10)
        .await
        .unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].payload["text"], "still here");
    assert_eq!(
        watch_party::get_room(pool, party.room.id)
            .await
            .unwrap()
            .unwrap()
            .position_ms,
        0
    );
    party.server.worker.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn library_revocation_stops_broadcasts_and_reconnect() {
    let party = Party::start().await;
    let mut host = party.open(&party.server.token).await;
    let mut guest = party.open(&party.guest.access_token).await;
    party
        .server
        .put(
            &format!("/api/v1/admin/users/{}/permissions", party.guest.user.id),
            json!({"permissions": []}),
        )
        .await;
    send(&mut host, json!({"type": "chat", "text": "private"})).await;
    assert_eq!(
        next_non_presence(&mut host).await["message"]["text"],
        "private"
    );
    expect_closed(&mut guest).await;
    party.hidden(&party.guest.access_token).await;
    assert_eq!(party.join().await.status(), StatusCode::FORBIDDEN);
    drop(host);
    party.server.worker.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn idle_sockets_end_on_session_expiry_and_account_disablement() {
    let party = Party::start().await;
    let mut guest = party.open(&party.guest.access_token).await;
    let mut host = party.open(&party.server.token).await;
    let pool = party.server.worker.state.db.pool();
    sqlx::query("UPDATE sessions SET expires_at = NOW() WHERE user_id = $1")
        .bind(party.room.state.host_user_id)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("UPDATE users SET is_disabled = TRUE WHERE id = $1")
        .bind(party.guest.user.id)
        .execute(pool)
        .await
        .unwrap();
    tokio::join!(expect_closed(&mut guest), expect_closed(&mut host));
    party.server.worker.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn tightening_the_active_rating_limit_disconnects_an_idle_viewer() {
    let party = Party::start().await;
    let path = party.join_as_kids().await;
    let mut guest = party.open(&party.guest.access_token).await;
    party
        .server
        .put(
            &path,
            json!({
                "name": "Kids", "is_kids": true, "max_content_rating": "G", "allow_unrated": false
            }),
        )
        .await;
    expect_closed(&mut guest).await;
    party.hidden(&party.guest.access_token).await;
    assert_eq!(party.join().await.status(), StatusCode::FORBIDDEN);
    party.server.worker.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn deleting_a_profile_transfers_the_host_and_closes_empty_restored_rooms() {
    let party = Party::start().await;
    let path = party.join_as_kids().await;
    let solo: WatchPartyRoomDto = party
        .post("watch-party", json!({"item_id": party.room.item_id}))
        .await
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let state = &party.server.worker.state;
    state.watch_parties.remove(solo.id).await;
    let mut host = party.open(&party.server.token).await;
    let mut guest = party.open(&party.guest.access_token).await;
    send(
        &mut host,
        json!({"type":"transfer_host", "user_id": party.guest.user.id}),
    )
    .await;
    assert_eq!(
        next_non_presence(&mut guest).await["state"]["host_user_id"],
        json!(party.guest.user.id)
    );
    party
        .server
        .http
        .delete(format!("{}{path}", party.server.base))
        .bearer_auth(&party.server.token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    expect_closed(&mut guest).await;
    let main = Party::login(&party.server).await;
    party.hidden(&main.access_token).await;
    let room: WatchPartyRoomDto = party
        .server
        .get(&format!("/api/v1/watch-party/{}", party.room.id))
        .await;
    assert_eq!(room.members.len(), 1);
    assert_eq!(room.state.host_user_id, party.room.state.host_user_id);
    assert!(watch_party::get_room(state.db.pool(), solo.id)
        .await
        .unwrap()
        .unwrap()
        .closed_at
        .is_some());
    drop(host);
    party.server.worker.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn rejoining_does_not_revive_the_previous_members_socket() {
    let party = Party::start().await;
    let mut original = party.open(&party.guest.access_token).await;
    party.leave().await;
    party.join().await.error_for_status().unwrap();
    let mut replacement = party.open(&party.guest.access_token).await;
    expect_closed(&mut original).await;
    send(&mut replacement, json!({"type": "chat", "text": "back"})).await;
    assert_eq!(
        next_non_presence(&mut replacement).await["message"]["text"],
        "back"
    );
    let room: WatchPartyRoomDto = party
        .server
        .get(&format!("/api/v1/watch-party/{}", party.room.id))
        .await;
    assert!(room
        .members
        .iter()
        .any(|member| member.user_id == party.guest.user.id && member.connected));
    drop(replacement);
    party.server.worker.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_different_profile_cannot_inherit_a_room_even_for_an_allowed_movie() {
    let party = Party::start().await;
    let mut host = party.open(&party.server.token).await;
    let profile = party
        .server
        .post(
            "/api/v1/me/profiles",
            json!({
                "name": "Kids", "is_kids": true, "max_content_rating": "PG", "allow_unrated": false
            }),
        )
        .await;
    party
        .server
        .post(
            "/api/v1/me/profiles/select",
            json!({"profile_id": profile["id"]}),
        )
        .await;
    party.hidden(&party.server.token).await;
    expect_closed(&mut host).await;
    party
        .server
        .post(
            "/api/v1/me/profiles/select",
            json!({"profile_id": null, "password": "admin-password"}),
        )
        .await;
    let mut reconnected = party.open(&party.server.token).await;
    party
        .server
        .post(
            &format!("/api/v1/watch-party/{}/leave", party.room.id),
            json!({}),
        )
        .await;
    expect_closed(&mut reconnected).await;
    party.hidden(&party.server.token).await;
    party.server.worker.shutdown().await;
}
