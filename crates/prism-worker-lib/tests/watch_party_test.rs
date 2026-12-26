//! Watch Together WebSocket integration test: a live worker and three simulated members, each with
//! its own injected network latency, buffering delay, clock skew and decoder start error.
//!
//! Proves against the real server engine:
//! * buffer barriers: nobody starts (initially or after a seek) before the slowest member reports
//!   buffered;
//! * drift correction converges and keeps the playback spread under 300 ms, nudging without
//!   seeking, and hard-seeks a member that jumps far away;
//! * host-only vs open control, pause sync, chat fan-out, host hand-off, and kids-profile /
//!   library enforcement on join.

use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use futures::{SinkExt, StreamExt};
use prism_core::{
    ClientTab, ContentType, IdentificationState, ItemKind, LibraryAccessLevel, Platform,
    WorkerRuntimeConfig,
};
use prism_db::repos::{catalog, profiles, storage, users, watch_party as wp_repo};
use prism_protocol::{
    AuthResponse, BootstrapRequest, CreateUserRequest, CreateWatchPartyRequest,
    JoinWatchPartyRequest, LoginRequest, UserDto, WatchPartyClientMessage, WatchPartyControlMode,
    WatchPartyRoomDto, WatchPartyServerMessage, WatchPartyStateDto, WatchPartyStatus,
};
use prism_worker_lib::PrismWorkerHandle;
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;
use uuid::Uuid;

fn wall() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

#[derive(Debug, Clone, Copy)]
struct NetProfile {
    /// One-way latency applied to every message in both directions.
    latency_ms: u64,
    /// Time from receiving a barrier until reporting `ready` (simulated buffering).
    buffer_delay_ms: u64,
    /// Local clock = server clock + offset.
    clock_offset_ms: i64,
    /// Decoder start error: actual playback begins this long after the scheduled instant.
    start_error_ms: i64,
}

#[derive(Debug, Default)]
struct Player {
    // Local playback model.
    playing: bool,
    base_pos: f64,
    base_local: i64,
    rate: f64,
    scheduled_start_local: Option<i64>,
    // Sync bookkeeping.
    state: Option<WatchPartyStateDto>,
    last_version: u64,
    epoch_acked: u64,
    offset_ms: Option<f64>,
    best_rtt: i64,
    welcomed: bool,
    // Observations.
    ready_sent_wall: Vec<(u64, i64)>,
    play_started_wall: Vec<(u64, i64)>,
    corrections: u32,
    nudges: u32,
    hard_seeks: u32,
    errors: Vec<String>,
    chats: Vec<String>,
}

impl Player {
    fn pos_at(&self, local: i64) -> f64 {
        if self.playing {
            self.base_pos + (local - self.base_local) as f64 * self.rate
        } else {
            self.base_pos
        }
    }
    fn rebase(&mut self, local: i64) {
        self.base_pos = self.pos_at(local);
        self.base_local = local;
    }
}

struct SimClient {
    name: &'static str,
    net: NetProfile,
    player: Arc<StdMutex<Player>>,
    out: mpsc::UnboundedSender<WatchPartyClientMessage>,
}

impl SimClient {
    fn local_now(&self) -> i64 {
        wall() + self.net.clock_offset_ms
    }
    fn position_now(&self) -> f64 {
        let local = self.local_now();
        self.player.lock().unwrap().pos_at(local)
    }
    fn send(&self, msg: WatchPartyClientMessage) {
        self.out.send(msg).unwrap();
    }
    fn p(&self) -> std::sync::MutexGuard<'_, Player> {
        self.player.lock().unwrap()
    }
}

async fn spawn_client(name: &'static str, ws_url: String, net: NetProfile) -> SimClient {
    let (ws, _) = tokio_tungstenite::connect_async(ws_url)
        .await
        .expect("ws connect");
    let (mut sink, mut stream) = ws.split();
    let player = Arc::new(StdMutex::new(Player {
        rate: 1.0,
        best_rtt: i64::MAX,
        ..Default::default()
    }));
    let latency = Duration::from_millis(net.latency_ms);
    let local = move || wall() + net.clock_offset_ms;

    // Outgoing: every message is delivered `latency` after it was queued (order preserved).
    let (out_tx, mut out_rx) = mpsc::unbounded_channel::<WatchPartyClientMessage>();
    let (stamped_tx, mut stamped_rx) = mpsc::unbounded_channel::<(tokio::time::Instant, String)>();
    tokio::spawn(async move {
        while let Some(msg) = out_rx.recv().await {
            let at = tokio::time::Instant::now() + latency;
            if stamped_tx
                .send((at, serde_json::to_string(&msg).unwrap()))
                .is_err()
            {
                break;
            }
        }
    });
    tokio::spawn(async move {
        while let Some((at, text)) = stamped_rx.recv().await {
            tokio::time::sleep_until(at).await;
            if sink.send(Message::text(text)).await.is_err() {
                break;
            }
        }
    });

    // Incoming: delivered to the player logic `latency` after arrival (a separate delay stage so
    // the player loop itself never blocks).
    let (stamped_in_tx, mut stamped_in_rx) =
        mpsc::unbounded_channel::<(tokio::time::Instant, WatchPartyServerMessage)>();
    let (in_tx, mut in_rx) = mpsc::unbounded_channel::<WatchPartyServerMessage>();
    tokio::spawn(async move {
        while let Some(Ok(msg)) = stream.next().await {
            if let Message::Text(t) = msg {
                let parsed: WatchPartyServerMessage =
                    serde_json::from_str(&t).expect("server message parses");
                if stamped_in_tx
                    .send((tokio::time::Instant::now() + latency, parsed))
                    .is_err()
                {
                    break;
                }
            }
        }
    });
    tokio::spawn(async move {
        while let Some((at, msg)) = stamped_in_rx.recv().await {
            tokio::time::sleep_until(at).await;
            if in_tx.send(msg).is_err() {
                break;
            }
        }
    });

    // Player logic.
    let logic_player = player.clone();
    let out = out_tx.clone();
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_millis(10));
        let mut last_report = 0i64;
        let mut last_ping = 0i64;
        let mut pings_sent = 0u32;
        loop {
            tokio::select! {
                Some(msg) = in_rx.recv() => {
                    let now = local();
                    let mut p = logic_player.lock().unwrap();
                    match msg {
                        WatchPartyServerMessage::Welcome { room, .. } => {
                            p.welcomed = true;
                            apply_state(&mut p, room.state, now, &out, net);
                        }
                        WatchPartyServerMessage::Pong { client_time_ms, server_time_ms } => {
                            let rtt = now - client_time_ms;
                            if rtt <= p.best_rtt {
                                p.best_rtt = rtt;
                                p.offset_ms = Some(server_time_ms as f64 - (client_time_ms as f64 + rtt as f64 / 2.0));
                            }
                        }
                        WatchPartyServerMessage::State { state, .. } => apply_state(&mut p, state, now, &out, net),
                        WatchPartyServerMessage::Correction { playback_rate, hard_seek_to_ms, .. } => {
                            p.corrections += 1;
                            p.rebase(now);
                            if hard_seek_to_ms.is_some() {
                                // Re-derive the live position from the authoritative state at our
                                // own (offset-corrected) clock, like the web sync controller.
                                p.hard_seeks += 1;
                                let st = p.state.clone().unwrap();
                                let server_now = now as f64 + p.offset_ms.unwrap_or(0.0);
                                p.base_pos = st.position_ms as f64 + (server_now - st.anchor_server_time_ms as f64).max(0.0) * st.playback_rate as f64;
                                p.rate = 1.0;
                            } else {
                                if (playback_rate as f64 - 1.0).abs() > 1e-6 { p.nudges += 1; }
                                p.rate = playback_rate as f64;
                            }
                        }
                        WatchPartyServerMessage::Error { code, .. } => p.errors.push(code),
                        WatchPartyServerMessage::Chat { message } => p.chats.push(message.text),
                        WatchPartyServerMessage::Members { .. } | WatchPartyServerMessage::Closed { .. } => {}
                    }
                }
                _ = tick.tick() => {
                    let now = local();
                    let mut p = logic_player.lock().unwrap();
                    if let Some(start) = p.scheduled_start_local {
                        if now >= start {
                            p.scheduled_start_local = None;
                            p.playing = true;
                            p.base_local = now;
                            p.rate = 1.0;
                            let epoch = p.state.as_ref().map(|s| s.barrier_epoch).unwrap_or(0);
                            p.play_started_wall.push((epoch, wall()));
                        }
                    }
                    if p.playing && now - last_report >= 400 {
                        if let Some(off) = p.offset_ms {
                            last_report = now;
                            let _ = out.send(WatchPartyClientMessage::Report {
                                position_ms: p.pos_at(now).round() as i64,
                                playing: true,
                                playback_rate: p.rate as f32,
                                sampled_server_time_ms: (now as f64 + off).round() as i64,
                            });
                        }
                    }
                    let ping_every = if pings_sent < 5 { 60 } else { 1_000 };
                    if now - last_ping >= ping_every {
                        last_ping = now;
                        pings_sent += 1;
                        let _ = out.send(WatchPartyClientMessage::Ping { client_time_ms: now });
                    }
                }
            }
        }
    });

    SimClient {
        name,
        net,
        player,
        out: out_tx,
    }
}

fn apply_state(
    p: &mut Player,
    state: WatchPartyStateDto,
    now: i64,
    out: &mpsc::UnboundedSender<WatchPartyClientMessage>,
    net: NetProfile,
) {
    if state.version <= p.last_version {
        return;
    }
    p.last_version = state.version;
    p.state = Some(state.clone());
    match state.status {
        WatchPartyStatus::Buffering => {
            p.playing = false;
            p.scheduled_start_local = None;
            p.base_pos = state.position_ms as f64;
            p.base_local = now;
            if state.barrier_epoch > p.epoch_acked {
                p.epoch_acked = state.barrier_epoch;
                let epoch = state.barrier_epoch;
                let position_ms = state.position_ms;
                let out = out.clone();
                let delay = Duration::from_millis(net.buffer_delay_ms);
                tokio::spawn(async move {
                    tokio::time::sleep(delay).await;
                    let _ = out.send(WatchPartyClientMessage::BufferState {
                        epoch,
                        ready: true,
                        position_ms,
                    });
                });
                p.ready_sent_wall
                    .push((epoch, wall() + net.buffer_delay_ms as i64));
            }
        }
        WatchPartyStatus::Playing => {
            let offset = p.offset_ms.unwrap_or(0.0);
            let local_anchor = (state.anchor_server_time_ms as f64 - offset).round() as i64;
            if now < local_anchor {
                p.playing = false;
                p.base_pos = state.position_ms as f64;
                p.base_local = now;
                p.scheduled_start_local = Some(local_anchor + net.start_error_ms);
            } else {
                let server_now = now as f64 + offset;
                p.base_pos = state.position_ms as f64
                    + (server_now - state.anchor_server_time_ms as f64)
                        * state.playback_rate as f64;
                p.base_local = now;
                p.playing = true;
                p.rate = 1.0;
                p.play_started_wall.push((state.barrier_epoch, wall()));
            }
        }
        _ => {
            p.playing = false;
            p.scheduled_start_local = None;
            p.base_pos = state.position_ms as f64;
            p.base_local = now;
        }
    }
}

fn spread(clients: &[&SimClient]) -> f64 {
    let positions: Vec<f64> = clients.iter().map(|c| c.position_now()).collect();
    let max = positions.iter().cloned().fold(f64::MIN, f64::max);
    let min = positions.iter().cloned().fold(f64::MAX, f64::min);
    max - min
}

async fn wait_until(what: &str, timeout_ms: u64, mut f: impl FnMut() -> bool) {
    let deadline = tokio::time::Instant::now() + Duration::from_millis(timeout_ms);
    while !f() {
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for: {what}"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// Asserts no member started playing epoch `epoch` before every member's `ready` for it was sent.
fn assert_barrier_gated(clients: &[&SimClient], epoch: u64) -> i64 {
    let last_ready = clients
        .iter()
        .map(|c| {
            c.p()
                .ready_sent_wall
                .iter()
                .filter(|(e, _)| *e == epoch)
                .map(|(_, t)| *t)
                .max()
                .expect("ready sent")
        })
        .max()
        .unwrap();
    for c in clients {
        let started = c
            .p()
            .play_started_wall
            .iter()
            .filter(|(e, _)| *e == epoch)
            .map(|(_, t)| *t)
            .min()
            .expect("started");
        assert!(
            started >= last_ready,
            "{} started epoch {epoch} at {started} before the slowest member was buffered at {last_ready}",
            c.name
        );
    }
    last_ready
}

async fn sample_max_spread(clients: &[&SimClient], duration_ms: u64) -> f64 {
    let mut worst: f64 = 0.0;
    let end = tokio::time::Instant::now() + Duration::from_millis(duration_ms);
    while tokio::time::Instant::now() < end {
        worst = worst.max(spread(clients));
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    worst
}

async fn login(http: &reqwest::Client, base: &str, username: &str, password: &str) -> AuthResponse {
    http.post(format!("{base}/api/v1/auth/login"))
        .json(&LoginRequest {
            username: username.into(),
            password: password.into(),
            device_id: format!("dev-{username}"),
            device_name: "Sim".into(),
            platform: Platform::Web,
        })
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn watch_party_three_members_buffer_barriers_and_drift_sync() {
    let data_dir = tempfile::tempdir().unwrap();
    let cfg = WorkerRuntimeConfig {
        bind_addr: "127.0.0.1:0".parse().unwrap(),
        data_dir: data_dir.path().to_path_buf(),
        database_url: None,
        display_name: "Watch Party Test Worker".into(),
        // Metadata providers point nowhere: tests never call the real services.
        musicbrainz_api_base_url: Some("http://127.0.0.1:9".into()),
        coverart_api_base_url: Some("http://127.0.0.1:9".into()),
        openlibrary_api_base_url: Some("http://127.0.0.1:9".into()),
        audnexus_api_base_url: Some("http://127.0.0.1:9".into()),
        audible_api_base_url: Some("http://127.0.0.1:9".into()),
        lrclib_api_base_url: Some("http://127.0.0.1:9".into()),
        deezer_api_base_url: Some("http://127.0.0.1:9".into()),
        itunes_api_base_url: Some("http://127.0.0.1:9".into()),
        tvmaze_api_base_url: Some("http://127.0.0.1:9".into()),
        ..Default::default()
    };
    let handle = PrismWorkerHandle::start(cfg, None).await.unwrap();
    let base = format!("http://{}", handle.local_addr);
    let http = reqwest::Client::new();
    let pool = handle.state.db.pool().clone();

    let alice: AuthResponse = http
        .post(format!("{base}/api/v1/auth/bootstrap"))
        .json(&BootstrapRequest {
            setup_token: None,
            username: "alice".into(),
            display_name: "Alice".into(),
            password: "alice-password".into(),
            worker_display_name: None,
        })
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    for (u, d) in [("bob", "Bob"), ("carol", "Carol")] {
        let _: UserDto = http
            .post(format!("{base}/api/v1/admin/users"))
            .bearer_auth(&alice.access_token)
            .json(&CreateUserRequest {
                username: u.into(),
                display_name: d.into(),
                password: format!("{u}-password"),
                is_admin: false,
                max_bitrate_bps: None,
                content_rating_limit: None,
            })
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
    }
    let bob = login(&http, &base, "bob", "bob-password").await;
    let carol = login(&http, &base, "carol", "carol-password").await;

    // Library + items created straight in Postgres (the sync engine never touches media bytes).
    let lib = storage::create_library(&pool, "Movies", ContentType::Movies, None, None, None)
        .await
        .unwrap();
    let hidden = storage::create_library(&pool, "Private", ContentType::Movies, None, None, None)
        .await
        .unwrap();
    for user in [bob.user.id, carol.user.id] {
        users::set_user_library_permissions(
            &pool,
            user,
            &[(lib.id, LibraryAccessLevel::Read, false, true)],
        )
        .await
        .unwrap();
    }
    let mk = |library: Uuid, title: &'static str, rating: &'static str| {
        let pool = pool.clone();
        async move {
            let item = catalog::create_media_item(
                &pool,
                library,
                None,
                ItemKind::Movie,
                ClientTab::Watch,
                IdentificationState::Matched,
                title,
                None,
                Some(2001),
                Some(5_400_000),
                &serde_json::json!({}),
            )
            .await
            .unwrap();
            sqlx::query("UPDATE media_items SET content_rating = $2 WHERE id = $1")
                .bind(item.id)
                .bind(rating)
                .execute(&pool)
                .await
                .unwrap();
            item.id
        }
    };
    let family_movie = mk(lib.id, "Paddington", "PG").await;
    let scary_movie = mk(lib.id, "Alien", "R").await;
    let private_movie = mk(hidden.id, "Secret", "G").await;

    let create = |token: String, item_id: Uuid| {
        let http = http.clone();
        let base = base.clone();
        async move {
            http.post(format!("{base}/api/v1/watch-party"))
                .bearer_auth(token)
                .json(&CreateWatchPartyRequest {
                    item_id,
                    media_file_id: None,
                    name: None,
                    control_mode: None,
                    start_position_ms: None,
                })
                .send()
                .await
                .unwrap()
        }
    };
    let join = |token: String, code: String| {
        let http = http.clone();
        let base = base.clone();
        async move {
            http.post(format!("{base}/api/v1/watch-party/join"))
                .bearer_auth(token)
                .json(&JoinWatchPartyRequest { invite_code: code })
                .send()
                .await
                .unwrap()
        }
    };

    let room: WatchPartyRoomDto = create(alice.access_token.clone(), family_movie)
        .await
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(room.state.status, WatchPartyStatus::Idle);
    assert_eq!(room.state.control_mode, WatchPartyControlMode::HostOnly);
    assert_eq!(room.invite_code.len(), 6);
    // Members who have not joined cannot open the room or its socket.
    let peek = http
        .get(format!("{base}/api/v1/watch-party/{}", room.id))
        .bearer_auth(&bob.access_token)
        .send()
        .await
        .unwrap();
    assert_eq!(peek.status(), reqwest::StatusCode::FORBIDDEN);
    let joined: WatchPartyRoomDto = join(bob.access_token.clone(), room.invite_code.to_lowercase())
        .await
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(joined.members.len(), 2);

    // Library permissions and kids-profile ceilings are enforced on create and join.
    assert_eq!(
        create(bob.access_token.clone(), private_movie)
            .await
            .status(),
        reqwest::StatusCode::FORBIDDEN
    );
    let scary: WatchPartyRoomDto = create(alice.access_token.clone(), scary_movie)
        .await
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let kids = profiles::create_profile(
        &pool,
        carol.user.id,
        &profiles::ProfileInput {
            name: "Carol Jr",
            is_kids: true,
            max_content_rating: Some("PG"),
            allow_unrated: false,
            ..Default::default()
        },
        None,
    )
    .await
    .unwrap();
    sqlx::query("UPDATE sessions SET active_profile_id = $2 WHERE user_id = $1")
        .bind(carol.user.id)
        .bind(kids.id)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        join(carol.access_token.clone(), scary.invite_code.clone())
            .await
            .status(),
        reqwest::StatusCode::FORBIDDEN
    );
    assert_eq!(
        create(carol.access_token.clone(), scary_movie)
            .await
            .status(),
        reqwest::StatusCode::FORBIDDEN
    );
    assert_eq!(
        join(bob.access_token.clone(), scary.invite_code.clone())
            .await
            .status(),
        reqwest::StatusCode::OK
    );
    join(carol.access_token.clone(), room.invite_code.clone())
        .await
        .error_for_status()
        .unwrap();

    // Three members with very different networks.
    let ws_base = format!(
        "ws://{}/api/v1/watch-party/{}/ws",
        handle.local_addr, room.id
    );
    let a = spawn_client(
        "alice",
        format!("{ws_base}?token={}", alice.access_token),
        NetProfile {
            latency_ms: 15,
            buffer_delay_ms: 60,
            clock_offset_ms: 0,
            start_error_ms: 0,
        },
    )
    .await;
    let b = spawn_client(
        "bob",
        format!("{ws_base}?token={}", bob.access_token),
        NetProfile {
            latency_ms: 110,
            buffer_delay_ms: 450,
            clock_offset_ms: 4_000,
            start_error_ms: 30,
        },
    )
    .await;
    let c = spawn_client(
        "carol",
        format!("{ws_base}?token={}", carol.access_token),
        NetProfile {
            latency_ms: 240,
            buffer_delay_ms: 1_600,
            clock_offset_ms: -2_500,
            start_error_ms: 260,
        },
    )
    .await;
    let all = [&a, &b, &c];
    // An estimate is off by at most half the time a busy computer added to the round trip.
    wait_until("welcome + clock sync", 60_000, || {
        all.iter().all(|c| {
            let p = c.p();
            p.welcomed && p.best_rtt - 2 * (c.net.latency_ms as i64) < 60
        })
    })
    .await;
    for cl in &all {
        let off = cl.p().offset_ms.unwrap();
        assert!(
            (off + cl.net.clock_offset_ms as f64).abs() < 30.0,
            "{} clock offset estimate {off} vs true {}",
            cl.name,
            -cl.net.clock_offset_ms
        );
    }
    {
        let live = handle
            .state
            .watch_parties
            .get_loaded(room.id)
            .await
            .unwrap();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(60);
        while live.engine.lock().await.connected_members().len() < 3 {
            assert!(
                tokio::time::Instant::now() < deadline,
                "members never connected"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    // Host-only: Bob cannot start playback.
    b.send(WatchPartyClientMessage::Play);
    wait_until("bob forbidden", 30_000, || {
        b.p().errors.iter().any(|e| e == "forbidden")
    })
    .await;
    assert_eq!(a.p().state.as_ref().unwrap().status, WatchPartyStatus::Idle);

    // ---- Play: barrier waits for Carol's slow buffering, then a synchronized start ----
    a.send(WatchPartyClientMessage::Play);
    wait_until("all playing after initial barrier", 60_000, || {
        all.iter().all(|c| c.p().playing)
    })
    .await;
    let epoch1 = a.p().state.as_ref().unwrap().barrier_epoch;
    let last_ready = assert_barrier_gated(&all, epoch1);
    let alice_ready = a
        .p()
        .ready_sent_wall
        .iter()
        .find(|(e, _)| *e == epoch1)
        .unwrap()
        .1;
    let alice_start = a
        .p()
        .play_started_wall
        .iter()
        .find(|(e, _)| *e == epoch1)
        .unwrap()
        .1;
    assert!(
        alice_start - alice_ready >= 1_400,
        "Alice must wait at the barrier for Carol (waited {} ms)",
        alice_start - alice_ready
    );
    assert!(alice_start >= last_ready);
    eprintln!(
        "[watch-party] alice waited {} ms at the initial barrier for carol",
        alice_start - alice_ready
    );

    tokio::time::sleep(Duration::from_secs(6)).await;
    let worst = sample_max_spread(&all, 2_500).await;
    eprintln!("[watch-party] max spread after play: {worst:.1} ms");
    assert!(worst < 300.0, "spread after play was {worst:.0} ms");
    {
        let cp = c.p();
        eprintln!(
            "[watch-party] carol nudges={} hard_seeks={} corrections={}",
            cp.nudges, cp.hard_seeks, cp.corrections
        );
    }
    assert!(
        c.p().nudges > 0,
        "Carol's 260 ms late start should have been nudged"
    );
    assert_eq!(
        c.p().hard_seeks,
        0,
        "small drift is corrected by rate nudges, never by seeking"
    );
    let pos = a.position_now();
    assert!((7_000.0..12_000.0).contains(&pos), "playing position {pos}");

    // ---- Seek: everyone re-barriers at the new position, again gated on Carol ----
    a.send(WatchPartyClientMessage::Seek {
        position_ms: 1_800_000,
    });
    wait_until("seek barrier", 30_000, || {
        all.iter().all(|c| {
            c.p()
                .state
                .as_ref()
                .is_some_and(|s| s.barrier_epoch > epoch1)
        })
    })
    .await;
    wait_until("all playing after seek", 60_000, || {
        all.iter().all(|c| {
            let p = c.p();
            p.playing
                && p.state.as_ref().is_some_and(|s| {
                    s.status == WatchPartyStatus::Playing && s.barrier_epoch > epoch1
                })
        })
    })
    .await;
    let epoch2 = a.p().state.as_ref().unwrap().barrier_epoch;
    assert_barrier_gated(&all, epoch2);
    tokio::time::sleep(Duration::from_secs(5)).await;
    let worst = sample_max_spread(&all, 2_000).await;
    eprintln!("[watch-party] max spread after seek: {worst:.1} ms");
    assert!(worst < 300.0, "spread after seek was {worst:.0} ms");
    let pos = b.position_now();
    assert!(
        (1_804_000.0..1_810_000.0).contains(&pos),
        "post-seek position {pos}"
    );

    // ---- A member jumps far ahead (e.g. a local glitch): the server orders a hard re-seek ----
    {
        let local = b.local_now();
        let mut p = b.p();
        p.rebase(local);
        p.base_pos += 6_000.0;
    }
    wait_until("bob hard re-seek", 10_000, || b.p().hard_seeks > 0).await;
    tokio::time::sleep(Duration::from_millis(1_500)).await;
    let worst = sample_max_spread(&all, 1_500).await;
    eprintln!("[watch-party] max spread after hard seek: {worst:.1} ms");
    assert!(worst < 300.0, "spread after hard seek was {worst:.0} ms");

    // ---- Open control: Bob pauses for everyone; paused positions agree exactly ----
    a.send(WatchPartyClientMessage::SetControlMode {
        mode: WatchPartyControlMode::Open,
    });
    wait_until("open mode", 30_000, || {
        b.p()
            .state
            .as_ref()
            .is_some_and(|s| s.control_mode == WatchPartyControlMode::Open)
    })
    .await;
    b.send(WatchPartyClientMessage::Pause { position_ms: None });
    wait_until("all paused", 30_000, || {
        all.iter().all(|c| {
            let p = c.p();
            !p.playing
                && p.state
                    .as_ref()
                    .is_some_and(|s| s.status == WatchPartyStatus::Paused)
        })
    })
    .await;
    assert!(spread(&all) < 1.0, "paused members show the same frame");
    let paused_at = a.position_now();

    // ---- Chat / reactions fan out to everyone ----
    c.send(WatchPartyClientMessage::Chat {
        text: "  popcorn time  ".into(),
    });
    c.send(WatchPartyClientMessage::Reaction {
        emoji: "🍿".into()
    });
    wait_until("chat delivered", 30_000, || {
        all.iter().all(|cl| {
            let p = cl.p();
            p.chats.iter().any(|t| t == "popcorn time") && p.chats.iter().any(|t| t == "🍿")
        })
    })
    .await;

    // ---- Persistence & host hand-off ----
    tokio::time::sleep(Duration::from_millis(300)).await;
    let row = wp_repo::get_room(&pool, room.id).await.unwrap().unwrap();
    assert_eq!(row.status, "paused");
    assert!((row.position_ms as f64 - paused_at).abs() < 1.0);
    assert_eq!(row.control_mode, "open");
    let chat_rows = wp_repo::recent_events(&pool, room.id, &["chat", "reaction"], 10)
        .await
        .unwrap();
    assert_eq!(chat_rows.len(), 2);

    let left = http
        .post(format!("{base}/api/v1/watch-party/{}/leave", room.id))
        .bearer_auth(&alice.access_token)
        .send()
        .await
        .unwrap();
    assert!(left.status().is_success());
    let after: WatchPartyRoomDto = http
        .get(format!("{base}/api/v1/watch-party/{}", room.id))
        .bearer_auth(&bob.access_token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        after.state.host_user_id, bob.user.id,
        "hosting passes to the earliest remaining member"
    );
    assert_eq!(after.members.len(), 2);
    let closed_by_member = http
        .delete(format!("{base}/api/v1/watch-party/{}", room.id))
        .bearer_auth(&carol.access_token)
        .send()
        .await
        .unwrap();
    assert_eq!(closed_by_member.status(), reqwest::StatusCode::FORBIDDEN);
    let closed = http
        .delete(format!("{base}/api/v1/watch-party/{}", room.id))
        .bearer_auth(&bob.access_token)
        .send()
        .await
        .unwrap();
    assert!(closed.status().is_success());
    assert!(wp_repo::get_room(&pool, room.id)
        .await
        .unwrap()
        .unwrap()
        .closed_at
        .is_some());
    let rooms: Vec<WatchPartyRoomDto> = http
        .get(format!("{base}/api/v1/watch-party"))
        .bearer_auth(&bob.access_token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(rooms.iter().all(|r| r.id != room.id));

    handle.shutdown().await;
}
