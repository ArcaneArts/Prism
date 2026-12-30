pub mod activity;
pub mod analysis;
pub mod auth;
mod auto_scan;
pub mod car;
pub mod cast;
pub mod cloud_files;
pub mod collections;
pub mod comics;
pub mod dashboard;
pub mod device_auth;
mod embedded_subs;
pub mod env_keys;
pub mod error;
pub mod events;
mod file_body;
pub mod fingerprinting;
pub mod identifier;
pub mod ingest;
pub mod job_gate;
pub mod markers;
pub mod metrics;
mod movie_thumbnails;
pub mod offline;
pub mod online_match;
pub mod reidentify;
pub mod relay_client;
pub mod removal;
pub mod routes;
pub mod scanner;
mod sealed;
pub mod series;
pub mod sidecar_subs;
pub mod state;
mod transcode_input;
pub mod watch_party;
pub mod worker_loop;

pub use prism_transcode::init_hls_supervisor;

use std::net::SocketAddr;

use axum::routing::{delete, get, head, patch, post, put};
use axum::Router;
use prism_core::{PrismError, Result, WorkerRuntimeConfig};
use tokio::net::TcpListener;
use tokio::sync::watch;
use tower_http::cors::{AllowHeaders, Any, CorsLayer};
use tower_http::trace::TraceLayer;

use crate::state::WorkerState;

pub fn build_router(state: WorkerState) -> Router {
    let cors = CorsLayer::new()
        .allow_origin(Any)
        .allow_methods(Any)
        // Fetch requires an explicit Authorization entry even when all headers are allowed.
        .allow_headers(AllowHeaders::mirror_request())
        .expose_headers([
            axum::http::header::CONTENT_RANGE,
            axum::http::header::ACCEPT_RANGES,
            axum::http::header::ETAG,
            axum::http::HeaderName::from_static("upload-offset"),
        ]);

    Router::new()
        // Info & Auth
        .route("/api/v1/info", get(routes::info_auth::get_info))
        .route("/api/v1/auth/bootstrap", post(routes::info_auth::bootstrap))
        .route("/api/v1/auth/login", post(routes::info_auth::login))
        .route("/api/v1/auth/refresh", post(routes::info_auth::refresh))
        .route("/api/v1/auth/logout", post(routes::info_auth::logout))
        .route("/api/v1/auth/companion", post(routes::info_auth::companion))
        .route("/api/v1/auth/me", get(routes::info_auth::me))
        .route("/api/v1/auth/device/start", post(device_auth::start))
        .route("/api/v1/auth/device/token", post(device_auth::poll_token))
        .route("/api/v1/auth/device/lookup", get(device_auth::lookup))
        .route("/api/v1/auth/device/approve", post(device_auth::approve))
        .route("/api/v1/auth/device/qr", get(device_auth::qr_svg))
        .route("/api/v1/me", patch(routes::appearance::update_me))
        .route(
            "/api/v1/me/launch-state",
            get(routes::launch::get_launch_state).put(routes::launch::put_launch_state),
        )
        .route(
            "/api/v1/images",
            post(routes::appearance::upload_image).layer(axum::extract::DefaultBodyLimit::max(
                routes::appearance::MAX_IMAGE_BYTES + 1024,
            )),
        )
        // Client Catalog & Streaming
        .route("/api/v1/libraries", get(routes::catalog::list_libraries))
        .route(
            "/api/v1/libraries/{library_id}/items",
            get(routes::catalog::list_library_items),
        )
        .route("/api/v1/watch/home", get(routes::catalog::watch_home))
        .route("/api/v1/watch/movies", get(routes::movies::browse_movies))
        .route("/api/v1/watch/items", get(routes::catalog::watch_items))
        .route(
            "/api/v1/items/{item_id}/collections",
            get(routes::collections::item_collections),
        )
        .route("/api/v1/listen/home", get(routes::catalog::listen_home))
        .route(
            "/api/v1/listen/artist",
            get(routes::music_shelves::get_artist),
        )
        .route(
            "/api/v1/listen/artists",
            get(routes::music_shelves::list_artists),
        )
        .route(
            "/api/v1/listen/genres",
            get(routes::music_shelves::list_genres),
        )
        .route(
            "/api/v1/listen/items",
            get(routes::music_shelves::list_items),
        )
        .route(
            "/api/v1/podcasts/episodes",
            get(routes::music_shelves::podcast_show_episodes),
        )
        .route("/api/v1/read/home", get(routes::catalog::read_home))
        .route("/api/v1/read/items", get(routes::catalog::read_items))
        .route("/api/v1/car/browse", get(car::browse))
        .route("/api/v1/pending", get(routes::pending::list_pending))
        .route(
            "/api/v1/pending/apply-suggestions",
            post(routes::pending::apply_suggestions),
        )
        .route(
            "/api/v1/pending/identify-group",
            post(routes::pending::identify_group),
        )
        .route(
            "/api/v1/pending/{source_object_id}/suggestions",
            get(routes::fingerprints::list_suggestions),
        )
        .route(
            "/api/v1/pending/{source_object_id}/suggestions/{suggestion_id}/apply",
            post(routes::fingerprints::apply_suggestion),
        )
        .route("/api/v1/search", get(routes::catalog::search))
        .route(
            "/api/v1/items/{item_id}",
            get(routes::catalog::get_item_detail),
        )
        .route(
            "/api/v1/items/{item_id}/metadata",
            patch(routes::item_edit::update_metadata),
        )
        .route(
            "/api/v1/items/{item_id}/artwork",
            get(routes::item_edit::artwork_candidates).post(routes::item_edit::fetch_artwork),
        )
        .route(
            "/api/v1/items/{item_id}/children",
            get(routes::catalog::get_item_children),
        )
        .route(
            "/api/v1/items/{item_id}/missing-episodes",
            get(routes::catalog::get_missing_episodes),
        )
        .route(
            "/api/v1/progress/{item_id}",
            put(routes::catalog::update_progress),
        )
        .route(
            "/api/v1/stream/{file_id}",
            get(routes::catalog::stream_file),
        )
        .route(
            "/api/v1/stream/{session_id}/native/{token}",
            get(routes::playback::serve_native_file),
        )
        .route(
            "/api/v1/playback/session",
            post(routes::playback::create_playback_session),
        )
        .route("/api/v1/playback/players", get(routes::players::list))
        .route(
            "/api/v1/playback/players/{player_id}/command",
            post(routes::players::command),
        )
        .route(
            "/api/v1/playback/players/{player_id}/move",
            get(routes::players::prepare_move).post(routes::players::finish_move),
        )
        .route(
            "/api/v1/playback/session/{session_id}/player",
            put(routes::players::report),
        )
        .route(
            "/api/v1/playback/session/{session_id}/renew",
            post(routes::playback::renew_playback_session),
        )
        .route(
            "/api/v1/transcode/{session_id}/{filename}",
            get(routes::playback::serve_transcode_asset),
        )
        .route(
            "/api/v1/transcode/{session_id}/native/{token}/{filename}",
            get(routes::playback::serve_native_hls_asset),
        )
        .route(
            "/api/v1/transcode/{session_id}",
            delete(routes::playback::stop_transcode_session),
        )
        .route(
            "/api/v1/subtitles/{file_id}",
            get(routes::playback::serve_subtitle),
        )
        .route(
            "/api/v1/subtitles/{file_id}/{stream_index}",
            get(routes::playback::serve_embedded_subtitle),
        )
        .route(
            "/api/v1/subtitles/{session_id}/native/{token}/{file_id}",
            get(routes::playback::serve_native_subtitle),
        )
        .route(
            "/api/v1/artifacts/{artifact_id}",
            get(routes::catalog::get_artifact),
        )
        // Identification & "Import All" / Resumable Uploads
        .route(
            "/api/v1/identify/probe",
            post(routes::identify::probe_identify),
        )
        .route(
            "/api/v1/identify/search",
            get(routes::identify::search_identify),
        )
        .route(
            "/api/v1/items/{item_id}/identify",
            post(routes::identify::identify_item),
        )
        .route("/api/v1/uploads", post(routes::uploads::create_upload))
        .route(
            "/api/v1/uploads/targets",
            get(routes::uploads::list_targets),
        )
        .route(
            "/api/v1/uploads/{upload_id}",
            head(routes::uploads::head_upload)
                .patch(routes::uploads::patch_upload_chunk)
                .delete(routes::uploads::abort_upload)
                .layer(axum::extract::DefaultBodyLimit::max(
                    routes::uploads::MAX_UPLOAD_CHUNK_BYTES as usize,
                )),
        )
        .route(
            "/api/v1/uploads/{upload_id}/parts/{part_number}/presign",
            get(routes::uploads::presign_upload_part),
        )
        .route(
            "/api/v1/uploads/{upload_id}/complete",
            post(routes::uploads::complete_upload),
        )
        .route("/api/v1/ws", get(routes::ws::ws_handler))
        // Playlists, ratings, history & stats, loudness, playback preferences
        .route(
            "/api/v1/playlists",
            get(routes::playlists::list_playlists).post(routes::playlists::create_playlist),
        )
        .route(
            "/api/v1/playlists/smart/preview",
            post(routes::playlists::preview_smart_playlist),
        )
        .route(
            "/api/v1/playlists/{playlist_id}",
            get(routes::playlists::get_playlist)
                .patch(routes::playlists::update_playlist)
                .delete(routes::playlists::delete_playlist),
        )
        .route(
            "/api/v1/playlists/{playlist_id}/played",
            post(routes::music_shelves::mark_playlist_played),
        )
        .route(
            "/api/v1/playlists/{playlist_id}/items",
            post(routes::playlists::add_playlist_items),
        )
        .route(
            "/api/v1/playlists/{playlist_id}/items/{entry_id}",
            delete(routes::playlists::remove_playlist_entry),
        )
        .route(
            "/api/v1/playlists/{playlist_id}/order",
            put(routes::playlists::reorder_playlist),
        )
        .route(
            "/api/v1/playlists/{playlist_id}/collaborators",
            put(routes::playlists::set_playlist_collaborator),
        )
        .route(
            "/api/v1/playlists/{playlist_id}/collaborators/{user_id}",
            delete(routes::playlists::remove_playlist_collaborator),
        )
        .route(
            "/api/v1/items/{item_id}/rating",
            get(routes::playlists::get_item_rating).put(routes::playlists::set_item_rating),
        )
        .route(
            "/api/v1/items/{item_id}/loudness",
            get(routes::playlists::get_item_loudness),
        )
        .route("/api/v1/me/history", get(routes::playlists::list_history))
        .route("/api/v1/me/sessions", get(routes::users::my_sessions))
        .route(
            "/api/v1/me/sessions/{session_id}",
            delete(routes::users::revoke_my_session),
        )
        .route(
            "/api/v1/me/password",
            post(routes::users::change_my_password),
        )
        .route("/api/v1/me/activity", get(routes::users::my_activity))
        .route(
            "/api/v1/me/stats/listening",
            get(routes::playlists::listening_stats),
        )
        .route(
            "/api/v1/me/preferences/playback",
            get(routes::playlists::get_playback_preferences)
                .put(routes::playlists::set_playback_preferences),
        )
        .route(
            "/api/v1/items/{id}/prefs",
            get(routes::playlists::get_user_item_prefs).put(routes::playlists::set_user_item_prefs),
        )
        .route(
            "/api/v1/admin/loudness/analyze",
            post(routes::playlists::analyze_missing_loudness),
        )
        .route(
            "/api/v1/admin/settings/features",
            get(routes::fingerprints::get_feature_settings)
                .put(routes::fingerprints::update_feature_settings),
        )
        .route(
            "/api/v1/admin/fingerprints/analyze",
            post(routes::fingerprints::analyze),
        )
        .route(
            "/api/v1/items/{item_id}/annotations",
            get(routes::reading::list_annotations).post(routes::reading::create_annotation),
        )
        .route(
            "/api/v1/items/{item_id}/annotations/export",
            get(routes::reading::export_item_annotations),
        )
        .route(
            "/api/v1/annotations/{annotation_id}",
            patch(routes::reading::update_annotation).delete(routes::reading::delete_annotation),
        )
        .route(
            "/api/v1/me/annotations/export",
            get(routes::reading::export_all_annotations),
        )
        .route(
            "/api/v1/me/profiles",
            get(routes::profiles::list_profiles).post(routes::profiles::create_profile),
        )
        .route(
            "/api/v1/me/profiles/select",
            post(routes::profiles::select_profile),
        )
        .route(
            "/api/v1/me/profiles/{profile_id}",
            put(routes::profiles::update_profile).delete(routes::profiles::delete_profile),
        )
        .route(
            "/api/v1/me/restrictions",
            get(routes::profiles::get_restrictions),
        )
        .route(
            "/api/v1/collections",
            get(routes::collections::list_collections).post(routes::collections::create_collection),
        )
        .route(
            "/api/v1/collections/{collection_id}",
            get(routes::collections::get_collection)
                .put(routes::collections::update_collection)
                .patch(routes::collections::patch_collection)
                .delete(routes::collections::delete_collection),
        )
        .route(
            "/api/v1/collections/{collection_id}/items",
            post(routes::collections::add_collection_item),
        )
        .route(
            "/api/v1/collections/{collection_id}/order",
            put(routes::collections::reorder_collection),
        )
        .route(
            "/api/v1/collections/{collection_id}/items/{item_id}",
            delete(routes::collections::remove_collection_item),
        )
        .route(
            "/api/v1/items/{item_id}/markers",
            get(routes::markers::list_markers),
        )
        .route(
            "/api/v1/items/{item_id}/markers/detect",
            post(routes::markers::detect_markers),
        )
        .route(
            "/api/v1/items/{item_id}/markers/{marker_type}",
            put(routes::markers::set_marker).delete(routes::markers::delete_marker),
        )
        .route(
            "/api/v1/bookshelves",
            get(routes::reading::list_bookshelves).post(routes::reading::create_bookshelf),
        )
        .route(
            "/api/v1/bookshelves/{shelf_id}",
            get(routes::reading::get_bookshelf)
                .patch(routes::reading::update_bookshelf)
                .delete(routes::reading::delete_bookshelf),
        )
        .route(
            "/api/v1/bookshelves/{shelf_id}/items",
            post(routes::reading::add_bookshelf_item),
        )
        .route(
            "/api/v1/bookshelves/{shelf_id}/items/{item_id}",
            delete(routes::reading::remove_bookshelf_item),
        )
        .route(
            "/api/v1/me/reading-goals",
            get(routes::reading::list_goals).put(routes::reading::upsert_goal),
        )
        .route(
            "/api/v1/me/reading-goals/{goal_id}",
            delete(routes::reading::delete_goal),
        )
        .route(
            "/api/v1/me/series-progress",
            get(routes::reading::series_progress),
        )
        .route(
            "/api/v1/me/reading-sessions",
            post(routes::reading::record_reading_session),
        )
        // Watch Together
        .route(
            "/api/v1/watch-party",
            get(routes::watch_party::list_watch_parties)
                .post(routes::watch_party::create_watch_party),
        )
        .route(
            "/api/v1/watch-party/join",
            post(routes::watch_party::join_watch_party),
        )
        .route(
            "/api/v1/watch-party/{room_id}",
            get(routes::watch_party::get_watch_party)
                .delete(routes::watch_party::close_watch_party),
        )
        .route(
            "/api/v1/watch-party/{room_id}/leave",
            post(routes::watch_party::leave_watch_party),
        )
        .route(
            "/api/v1/watch-party/{room_id}/ws",
            get(routes::watch_party::watch_party_ws),
        )
        // Admin API
        .route(
            "/api/v1/admin/storage-connections",
            get(routes::admin::list_storage_connections)
                .post(routes::admin::create_storage_connection),
        )
        .route(
            "/api/v1/admin/storage-connections/{conn_id}/test",
            post(routes::admin::test_storage_connection),
        )
        .route(
            "/api/v1/admin/sources",
            get(routes::admin::list_sources).post(routes::admin::create_source),
        )
        .route(
            "/api/v1/admin/sources/{source_id}",
            patch(routes::identification::update_source)
                .delete(routes::identification::delete_source),
        )
        .route(
            "/api/v1/admin/sources/{source_id}/browse",
            post(routes::admin::browse_source),
        )
        .route(
            "/api/v1/admin/sources/{source_id}/scan",
            post(routes::admin::scan_source_now),
        )
        .route(
            "/api/v1/admin/libraries",
            post(routes::admin::create_library),
        )
        .route(
            "/api/v1/admin/libraries/{library_id}",
            patch(routes::appearance::update_library)
                .delete(routes::identification::delete_library),
        )
        .route(
            "/api/v1/admin/library-stats",
            get(routes::appearance::library_stats),
        )
        .route(
            "/api/v1/admin/libraries/{library_id}/reidentify",
            post(routes::identification::reidentify_library),
        )
        .route(
            "/api/v1/admin/libraries/{library_id}/sources",
            put(routes::admin::update_library_sources),
        )
        .route(
            "/api/v1/admin/libraries/{library_id}/scan",
            post(routes::admin::scan_library_now),
        )
        .route(
            "/api/v1/admin/users",
            get(routes::admin::list_users).post(routes::admin::create_user),
        )
        .route(
            "/api/v1/admin/users/{user_id}",
            get(routes::users::get_user)
                .patch(routes::admin::update_user)
                .delete(routes::admin::delete_user),
        )
        .route(
            "/api/v1/admin/users/{user_id}/sessions",
            get(routes::users::user_sessions).delete(routes::users::revoke_all_user_sessions),
        )
        .route(
            "/api/v1/admin/users/{user_id}/sessions/{session_id}",
            delete(routes::users::revoke_user_session),
        )
        .route(
            "/api/v1/admin/users/{user_id}/profiles",
            get(routes::users::user_profiles).post(routes::users::create_user_profile),
        )
        .route(
            "/api/v1/admin/users/{user_id}/profiles/{profile_id}",
            put(routes::users::update_user_profile).delete(routes::users::delete_user_profile),
        )
        .route(
            "/api/v1/admin/users/{user_id}/activity",
            get(routes::users::user_activity),
        )
        .route(
            "/api/v1/admin/users/{user_id}/appearance",
            patch(routes::appearance::update_user_appearance),
        )
        .route(
            "/api/v1/admin/users/{user_id}/permissions",
            get(routes::admin::get_user_permissions).put(routes::admin::set_user_permissions),
        )
        .route(
            "/api/v1/admin/settings/providers",
            get(routes::admin::get_provider_settings).put(routes::admin::update_provider_settings),
        )
        .route(
            "/api/v1/admin/settings/transcode",
            get(routes::transcode_settings::get)
                .put(routes::transcode_settings::update)
                .delete(routes::transcode_settings::reset),
        )
        .route(
            "/api/v1/admin/settings/relay",
            get(routes::admin::get_relay_settings).put(routes::admin::update_relay_settings),
        )
        .route("/api/v1/admin/jobs", get(routes::admin::list_jobs))
        .route(
            "/api/v1/admin/activity",
            get(routes::activity::get_activity),
        )
        .route(
            "/api/v1/admin/jobs/{job_id}/retry",
            post(routes::activity::retry_job),
        )
        .route("/api/v1/admin/dashboard", get(routes::dashboard::summary))
        .route(
            "/api/v1/admin/dashboard/now-playing",
            get(routes::dashboard::now_playing),
        )
        .route(
            "/api/v1/admin/dashboard/streams/{session_id}/stop",
            post(routes::dashboard::stop_stream),
        )
        .route(
            "/api/v1/admin/system/hwaccel",
            get(routes::playback::get_hwaccel_info),
        )
        .route(
            "/api/v1/admin/health",
            delete(|| async { axum::http::StatusCode::METHOD_NOT_ALLOWED }).get(|| async { "ok" }),
        )
        .route(
            "/api/v1/admin/settings/metrics",
            get(metrics::get_settings).put(metrics::update_settings),
        )
        .route(
            "/api/v1/admin/settings/metrics/token",
            post(metrics::rotate_token),
        )
        .route(metrics::METRICS_PATH, get(metrics::scrape))
        .route("/api/v1/items/{item_id}/comic", get(comics::manifest))
        .route("/api/v1/comics/{file_id}/pages/{index}", get(comics::page))
        .route("/api/v1/offline/devices", get(offline::list_devices))
        .route(
            "/api/v1/offline/devices/{device_id}",
            put(offline::upsert_device).delete(offline::delete_device),
        )
        .route(
            "/api/v1/offline/devices/{device_id}/rules",
            post(offline::create_rule),
        )
        .route(
            "/api/v1/offline/devices/{device_id}/rules/{rule_id}",
            put(offline::update_rule).delete(offline::delete_rule),
        )
        .route(
            "/api/v1/offline/devices/{device_id}/download",
            post(offline::download),
        )
        .route(
            "/api/v1/offline/files/{link_id}/{token}",
            get(sealed::download),
        )
        .route(
            "/api/v1/offline/devices/{device_id}/report",
            post(offline::report),
        )
        .route("/api/v1/offline/plan", get(offline::plan))
        .route("/api/v1/cast/links", post(cast::create_link))
        .route("/api/v1/cast/links/{link_id}", delete(cast::revoke_link))
        .route("/api/v1/cast/stream/{token}", get(cast::stream))
        .route("/api/v1/cast/hls/{token}/{filename}", get(cast::hls_asset))
        .route("/api/v1/cast/poster/{token}", get(cast::poster))
        .route("/api/v1/cast/direct/{token}", get(cast::direct))
        .route(
            "/api/v1/cast/subtitles/{token}/{file_id}",
            get(cast::subtitle),
        )
        .route("/api/v1/cast/config", get(cast::get_config))
        .route("/api/v1/admin/settings/cast", put(cast::update_settings))
        // Counts every route above by its template; the static-web fallback isn't counted.
        .route_layer(axum::middleware::from_fn_with_state(
            state.clone(),
            metrics::track,
        ))
        .fallback(routes::static_web::serve_embedded_web)
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            dashboard::count_traffic,
        ))
        .layer(cors)
        .layer(
            TraceLayer::new_for_http().make_span_with(|request: &axum::extract::Request| {
                let route = request
                    .extensions()
                    .get::<axum::extract::MatchedPath>()
                    .map_or("unmatched", |path| path.as_str());
                tracing::debug_span!("request", method = %request.method(), route)
            }),
        )
        .with_state(state)
}

pub struct PrismWorkerHandle {
    pub local_addr: SocketAddr,
    pub state: WorkerState,
    shutdown_tx: watch::Sender<bool>,
    server_task: tokio::task::JoinHandle<()>,
    job_task: tokio::task::JoinHandle<()>,
    relay_task: tokio::task::JoinHandle<()>,
    watch_party_task: tokio::task::JoinHandle<()>,
    activity_task: tokio::task::JoinHandle<()>,
    traffic_task: tokio::task::JoinHandle<()>,
}

impl PrismWorkerHandle {
    pub async fn start(config: WorkerRuntimeConfig, setup_token: Option<String>) -> Result<Self> {
        let bind_addr = config.bind_addr;
        // Keep the serving socket open through startup. A port conflict must
        // leave the database, provider settings and local files untouched.
        let listener = TcpListener::bind(bind_addr)
            .await
            .map_err(|e| PrismError::Internal(format!("failed to bind {bind_addr}: {e}")))?;
        let local_addr = listener
            .local_addr()
            .map_err(|e| PrismError::Internal(format!("failed to read local_addr: {e}")))?;

        let state = WorkerState::initialize(config, setup_token).await?;
        env_keys::apply(&state, &env_keys::EnvKeys::from_env()).await?;

        let (shutdown_tx, mut server_shutdown_rx) = watch::channel(false);
        let job_shutdown_rx = shutdown_tx.subscribe();
        let relay_shutdown_rx = shutdown_tx.subscribe();
        let watch_party_shutdown_rx = shutdown_tx.subscribe();

        // Movies identified before series grouping (or before a TMDB key) get grouped once.
        if let Err(e) = series::queue_grouping(&state, 30).await {
            tracing::warn!(error = %e, "failed to queue series grouping");
        }
        let job_task = worker_loop::spawn_job_worker(state.clone(), job_shutdown_rx);
        let relay_task = relay_client::spawn_relay_publisher(state.clone(), relay_shutdown_rx);
        let watch_party_task =
            watch_party::WatchPartyHub::spawn_ticker(state.clone(), watch_party_shutdown_rx);
        let activity_task = activity::spawn_notifier(state.clone(), shutdown_tx.subscribe());
        let traffic_task = state.traffic.spawn_flusher(state.db.pool().clone());
        let router = build_router(state.clone());

        let server_task = tokio::spawn(async move {
            let _ = axum::serve(listener, router)
                .with_graceful_shutdown(async move {
                    loop {
                        if *server_shutdown_rx.borrow() {
                            break;
                        }
                        if server_shutdown_rx.changed().await.is_err() {
                            break;
                        }
                    }
                })
                .await;
        });

        Ok(Self {
            local_addr,
            state,
            shutdown_tx,
            server_task,
            job_task,
            relay_task,
            watch_party_task,
            activity_task,
            traffic_task,
        })
    }

    pub async fn shutdown(self) {
        let _ = self.shutdown_tx.send(true);
        self.state.embedded_subs.close();
        self.state.transcoder.shutdown_all().await;
        let _ = self.server_task.await;
        let _ = self.job_task.await;
        let _ = self.relay_task.await;
        let _ = self.watch_party_task.await;
        let _ = self.activity_task.await;
        self.traffic_task.abort();
        if let Err(e) = self.state.traffic.flush(self.state.db.pool()).await {
            tracing::warn!("final traffic flush failed: {e}");
        }
        self.state.db.shutdown().await;
    }
}
