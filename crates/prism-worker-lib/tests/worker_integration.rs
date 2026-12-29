use prism_core::{
    AccessMode, ContentType, DriverKind, LibraryAccessLevel, Platform, WorkerRuntimeConfig,
};
use prism_protocol::{
    AuthResponse, BootstrapRequest, CreateLibraryRequest, CreateSourceRequest, CreateUserRequest,
    LibraryDto, LibrarySourceAttachmentDto, LoginRequest, MediaItemDetailDto, PendingObjectDto,
    ServerInfoResponse, SetUserPermissionsRequest, SourceDto, UpdateProgressRequest,
    UserLibraryPermissionDto,
};
use prism_worker_lib::PrismWorkerHandle;

#[tokio::test]
async fn worker_rbac_passive_scan_immediate_pending_and_range_stream() {
    let data_dir = tempfile::tempdir().unwrap();
    let media_dir = tempfile::tempdir().unwrap();

    // Populate a mixed folder without Prism touching or moving any files!
    let movie_dir = media_dir.path().join("Movies");
    let music_dir = media_dir.path().join("Music");
    std::fs::create_dir_all(&movie_dir).unwrap();
    std::fs::create_dir_all(&music_dir).unwrap();
    let movie_bytes = b"PRISM_FAKE_MP4_PAYLOAD_0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ";
    let movie_path = movie_dir.join("Night.of.the.Living.Dead.1968.mp4");
    let song_path = music_dir.join("01-Track.mp3");
    std::fs::write(&movie_path, movie_bytes).unwrap();
    std::fs::write(&song_path, b"ID3_FAKE_AUDIO_BYTES").unwrap();

    let cfg = WorkerRuntimeConfig {
        bind_addr: "127.0.0.1:0".parse().unwrap(),
        data_dir: data_dir.path().to_path_buf(),
        database_url: None,
        display_name: "Cycle4 Test Worker".into(),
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

    // 1. Server info reports uninitialized
    let info: ServerInfoResponse = http
        .get(format!("{base}/api/v1/info"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(!info.initialized);
    assert!(info.worker_id.starts_with("wk_"));

    // 2. Bootstrap owner account
    let admin_auth: AuthResponse = http
        .post(format!("{base}/api/v1/auth/bootstrap"))
        .json(&BootstrapRequest {
            setup_token: None,
            username: "admin".into(),
            display_name: "Admin".into(),
            password: "super-password".into(),
            worker_display_name: Some("Home Prism".into()),
        })
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(admin_auth.user.is_admin);

    // 3. Create member user
    let member_user: prism_protocol::UserDto = http
        .post(format!("{base}/api/v1/admin/users"))
        .bearer_auth(&admin_auth.access_token)
        .json(&CreateUserRequest {
            username: "guest1".into(),
            display_name: "Guest One".into(),
            password: "guest-password".into(),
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

    let member_auth: AuthResponse = http
        .post(format!("{base}/api/v1/auth/login"))
        .json(&LoginRequest {
            username: "guest1".into(),
            password: "guest-password".into(),
            device_id: "phone-1".into(),
            device_name: "Test Phone".into(),
            platform: Platform::Ios,
        })
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();

    // The iOS WebView asks permission to send the bearer token before loading the library.
    let preflight = http
        .request(reqwest::Method::OPTIONS, format!("{base}/api/v1/libraries"))
        .header("origin", "capacitor://localhost")
        .header("access-control-request-method", "GET")
        .header(
            "access-control-request-headers",
            "authorization,content-type",
        )
        .send()
        .await
        .unwrap();
    assert!(preflight.status().is_success());
    let allowed = preflight.headers()["access-control-allow-headers"]
        .to_str()
        .unwrap();
    for header in ["authorization", "content-type"] {
        assert!(
            allowed
                .split(',')
                .any(|h| h.trim().eq_ignore_ascii_case(header)),
            "missing {header} in Access-Control-Allow-Headers: {allowed}"
        );
    }

    // Member cannot access admin endpoint -> 403
    let forbidden = http
        .get(format!("{base}/api/v1/admin/users"))
        .bearer_auth(&member_auth.access_token)
        .send()
        .await
        .unwrap();
    assert_eq!(forbidden.status(), reqwest::StatusCode::FORBIDDEN);

    // Files stay Pending until a job identifies them. Hold the jobs until that has been checked.
    let paused = handle.state.jobs_paused.clone();
    paused.store(true, std::sync::atomic::Ordering::Relaxed);

    // 4. Create one local source and attach it to TWO libraries (shared source!)
    let source: SourceDto = http
        .post(format!("{base}/api/v1/admin/sources"))
        .bearer_auth(&admin_auth.access_token)
        .json(&CreateSourceRequest {
            name: "Mixed Local Drive".into(),
            driver_kind: DriverKind::LocalFs,
            storage_connection_id: None,
            encrypt_s3: Some(false),
            s3_filename_mode: None,
            root_path_or_prefix: media_dir.path().to_string_lossy().into_owned(),
            access_mode: AccessMode::ReadWrite,
            watch_enabled: Some(false),
        })
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();

    let lib_shared: LibraryDto = http
        .post(format!("{base}/api/v1/admin/libraries"))
        .bearer_auth(&admin_auth.access_token)
        .json(&CreateLibraryRequest {
            name: "Shared Mixed Library".into(),
            content_type: ContentType::Mixed,
            description: None,
            default_upload_source_id: Some(source.id),
            default_upload_subpath: None,
            sources: vec![LibrarySourceAttachmentDto {
                source_id: source.id,
                priority: 0,
                include_globs: vec![],
                exclude_globs: vec![],
                allow_uploads: true,
            }],
        })
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();

    let lib_private: LibraryDto = http
        .post(format!("{base}/api/v1/admin/libraries"))
        .bearer_auth(&admin_auth.access_token)
        .json(&CreateLibraryRequest {
            name: "Admin Only Mirror".into(),
            content_type: ContentType::Movies,
            description: None,
            default_upload_source_id: None,
            default_upload_subpath: None,
            sources: vec![LibrarySourceAttachmentDto {
                source_id: source.id,
                priority: 0,
                include_globs: vec![],
                exclude_globs: vec![],
                allow_uploads: false,
            }],
        })
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();

    // Grant member Read on lib_shared ONLY (NOT lib_private)
    http.put(format!(
        "{base}/api/v1/admin/users/{}/permissions",
        member_user.id
    ))
    .bearer_auth(&admin_auth.access_token)
    .json(&SetUserPermissionsRequest {
        permissions: vec![UserLibraryPermissionDto {
            library_id: lib_shared.id,
            access_level: LibraryAccessLevel::Read,
            can_delete: false,
            can_download: true,
        }],
    })
    .send()
    .await
    .unwrap()
    .error_for_status()
    .unwrap();

    let member_libs: Vec<LibraryDto> = http
        .get(format!("{base}/api/v1/libraries"))
        .bearer_auth(&member_auth.access_token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(member_libs.len(), 1);
    assert_eq!(member_libs[0].id, lib_shared.id);
    assert_ne!(member_libs[0].id, lib_private.id);

    // 5. Passive scan -> immediate visibility in /api/v1/pending by filename!
    http.post(format!("{base}/api/v1/admin/sources/{}/scan", source.id))
        .bearer_auth(&admin_auth.access_token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();

    let pending: Vec<PendingObjectDto> = http
        .get(format!("{base}/api/v1/pending"))
        .bearer_auth(&member_auth.access_token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(pending.len(), 2);
    paused.store(false, std::sync::atomic::Ordering::Relaxed);
    let movie_pending = pending
        .iter()
        .find(|p| p.filename == "Night.of.the.Living.Dead.1968.mp4")
        .unwrap();
    let item_id = movie_pending.item_id.unwrap();

    // Verify original files were NEVER moved or modified!
    assert!(movie_path.exists());
    assert!(song_path.exists());
    assert_eq!(std::fs::read(&movie_path).unwrap(), movie_bytes);

    // 6. Immediately stream by filename with RFC 9110 Range request!
    let detail: MediaItemDetailDto = http
        .get(format!("{base}/api/v1/items/{item_id}"))
        .bearer_auth(&member_auth.access_token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(detail.files.len(), 1);
    let file_id = detail.files[0].id;

    let stream_resp = http
        .get(format!("{base}/api/v1/stream/{file_id}"))
        .bearer_auth(&member_auth.access_token)
        .header("Range", "bytes=6-22")
        .header("Origin", "tauri://localhost")
        .send()
        .await
        .unwrap();
    assert_eq!(stream_resp.status(), reqwest::StatusCode::PARTIAL_CONTENT);
    // The installed apps read the size of a PDF or comic from this.
    let exposed = stream_resp.headers()["access-control-expose-headers"]
        .to_str()
        .unwrap();
    assert!(exposed.contains("content-range"), "{exposed}");
    let partial_bytes = stream_resp.bytes().await.unwrap();
    assert_eq!(&partial_bytes[..], &movie_bytes[6..23]);

    // 7. Update playback progress
    let prog: prism_protocol::ProgressDto = http
        .put(format!("{base}/api/v1/progress/{item_id}"))
        .bearer_auth(&member_auth.access_token)
        .json(&UpdateProgressRequest {
            expected_profile_key: Some(member_auth.user.id),
            position_ms: 45_000,
            percent_complete: 0.25,
            playback_rate: Some(1.0),
            completed: Some(false),
            selected_audio_stream: None,
            selected_subtitle_stream: None,
            ebook_locator: None,
            client_updated_at: None,
        })
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(prog.position_ms, 45_000);

    handle.shutdown().await;
}
