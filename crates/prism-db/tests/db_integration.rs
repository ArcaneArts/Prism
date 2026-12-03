use prism_core::{
    AccessMode, ClientTab, ContentType, DriverKind, IdentificationState, ItemKind, JobType,
    LibraryAccessLevel, Platform, S3FilenameMode,
};
use prism_crypto::{hash_password, verify_password, KeyWrapper, WorkerIdentity};
use prism_db::repos::{catalog, jobs, phase2, sessions, storage, users, worker};
use prism_db::PrismDb;

async fn run_full_db_suite(db: &PrismDb) {
    let pool = db.pool();

    // 1. Worker identity & KEK persistence
    let kek = KeyWrapper::generate();
    let identity = WorkerIdentity::generate();
    let wrapped_priv = kek.wrap(&identity.secret_key_bytes()).unwrap();
    let cfg = worker::init_worker_config(
        pool,
        identity.worker_id(),
        "Test Worker",
        &identity.public_key_bytes(),
        &wrapped_priv,
    )
    .await
    .unwrap();
    assert_eq!(cfg.worker_id, identity.worker_id());
    let unwrapped = kek.unwrap(&cfg.encrypted_private_key).unwrap();
    let restored = WorkerIdentity::from_secret_bytes(&unwrapped).unwrap();
    assert_eq!(restored.worker_id(), identity.worker_id());

    // 2. Multi-user auth & RBAC
    let admin_hash = hash_password("admin-pass-123").unwrap();
    let member_hash = hash_password("member-pass-123").unwrap();
    let admin = users::create_user(pool, "alice", "Alice", &admin_hash, true, true, None, None)
        .await
        .unwrap();
    let member = users::create_user(pool, "bob", "Bob", &member_hash, false, false, None, None)
        .await
        .unwrap();
    assert!(verify_password("admin-pass-123", &admin.password_hash).unwrap());
    assert_eq!(users::count_users(pool).await.unwrap(), 2);

    // Duplicate username (case-insensitive) rejected
    assert!(users::create_user(pool, "ALICE", "Dup", &admin_hash, false, false, None, None)
        .await
        .is_err());

    // 3. Storage connections, overlapping sources & multi-source libraries
    let creds_blob = kek.wrap(b"{\"access_key\":\"a\",\"secret_key\":\"b\"}").unwrap();
    let conn = storage::create_storage_connection(
        pool,
        "Primary S3",
        Some("http://127.0.0.1:9000"),
        "us-east-1",
        "prism-media",
        &creds_blob,
        true,
        None,
    )
    .await
    .unwrap();

    // Two sources pointing to different prefixes in the same bucket, plus a third pointing to the exact same prefix!
    let src_movies = storage::create_source(
        pool,
        "S3 Movies",
        DriverKind::S3,
        Some(conn.id),
        true,
        S3FilenameMode::ObjectId,
        "movies/",
        "s3:http://127.0.0.1:9000/prism-media/movies/",
        AccessMode::ReadWrite,
        false,
    )
    .await
    .unwrap();
    let src_movies_ro = storage::create_source(
        pool,
        "S3 Movies RO Mirror",
        DriverKind::S3,
        Some(conn.id),
        true,
        S3FilenameMode::ObjectId,
        "movies/",
        "s3:http://127.0.0.1:9000/prism-media/movies/",
        AccessMode::ReadOnly,
        false,
    )
    .await
    .unwrap();
    let src_local = storage::create_source(
        pool,
        "Local Drive",
        DriverKind::LocalFs,
        None,
        false,
        S3FilenameMode::Plaintext,
        "/tmp/local-movies",
        "local:/tmp/local-movies",
        AccessMode::ReadWrite,
        true,
    )
    .await
    .unwrap();
    assert!(src_movies.encrypt_s3);
    assert!(!src_local.encrypt_s3);

    let lib1 = storage::create_library(
        pool,
        "Main Watch",
        ContentType::Movies,
        Some("All movies"),
        Some(src_movies.id),
        None,
    )
    .await
    .unwrap();
    let lib2 = storage::create_library(
        pool,
        "Guest Watch",
        ContentType::Movies,
        None,
        None,
        None,
    )
    .await
    .unwrap();

    storage::set_library_sources(
        pool,
        lib1.id,
        &[
            storage::LibrarySourceInput {
                source_id: src_movies.id,
                priority: 0,
                include_globs: vec![],
                exclude_globs: vec![],
                allow_uploads: true,
            },
            storage::LibrarySourceInput {
                source_id: src_local.id,
                priority: 1,
                include_globs: vec![],
                exclude_globs: vec![],
                allow_uploads: true,
            },
        ],
    )
    .await
    .unwrap();
    storage::set_library_sources(
        pool,
        lib2.id,
        &[
            storage::LibrarySourceInput {
                source_id: src_movies.id,
                priority: 0,
                include_globs: vec![],
                exclude_globs: vec![],
                allow_uploads: false,
            },
            storage::LibrarySourceInput {
                source_id: src_movies_ro.id,
                priority: 1,
                include_globs: vec![],
                exclude_globs: vec![],
                allow_uploads: false,
            },
        ],
    )
    .await
    .unwrap();

    // Shared source resolves back to both libraries
    let libs_for_src = storage::list_libraries_for_source(pool, src_movies.id)
        .await
        .unwrap();
    assert_eq!(libs_for_src.len(), 2);

    // 4. Per-library permissions (Admin has everything, Bob gets Read on lib1, ReadWrite on lib2)
    assert!(users::check_library_access(pool, &admin, lib1.id, true).await.unwrap());
    assert!(!users::check_library_access(pool, &member, lib1.id, false).await.unwrap());

    users::set_user_library_permissions(
        pool,
        member.id,
        &[
            (lib1.id, LibraryAccessLevel::Read, false, true),
            (lib2.id, LibraryAccessLevel::ReadWrite, false, true),
        ],
    )
    .await
    .unwrap();

    assert!(users::check_library_access(pool, &member, lib1.id, false).await.unwrap());
    assert!(!users::check_library_access(pool, &member, lib1.id, true).await.unwrap());
    assert!(users::check_library_access(pool, &member, lib2.id, true).await.unwrap());

    // 5. Sessions, refresh rotation & replay-attack family revocation + relay linkage key
    let created = sessions::create_session(
        pool,
        member.id,
        "dev-1",
        "MacBook",
        Platform::Desktop,
        Some("127.0.0.1"),
        30,
    )
    .await
    .unwrap();
    let active_keys = sessions::list_active_relay_keys(pool).await.unwrap();
    assert_eq!(active_keys.len(), 1);
    assert_eq!(active_keys[0].key_id, created.relay_linkage.key_id);

    let (rotated_sess, new_rt) =
        sessions::rotate_refresh_token(pool, &created.refresh_token, 30)
            .await
            .unwrap();
    assert!(sessions::is_session_active(pool, rotated_sess.id).await.unwrap());

    // Replaying the old refresh token MUST fail AND revoke the entire session family + relay key!
    assert!(sessions::rotate_refresh_token(pool, &created.refresh_token, 30)
        .await
        .is_err());
    assert!(!sessions::is_session_active(pool, rotated_sess.id).await.unwrap());
    assert!(sessions::rotate_refresh_token(pool, &new_rt, 30).await.is_err());
    assert!(sessions::list_active_relay_keys(pool).await.unwrap().is_empty());

    // 6. Durable job queue (FOR UPDATE SKIP LOCKED)
    let j1 = jobs::enqueue_job(pool, JobType::ScanSource, serde_json::json!({"source_id": src_local.id}))
        .await
        .unwrap();
    let claimed = jobs::claim_next_job(pool).await.unwrap().unwrap();
    assert_eq!(claimed.id, j1.id);
    assert_eq!(claimed.state, "running");
    assert!(jobs::claim_next_job(pool).await.unwrap().is_none());
    jobs::complete_job(pool, j1.id).await.unwrap();
    let recent = jobs::list_recent_jobs(pool, 10).await.unwrap();
    assert_eq!(recent[0].state, "succeeded");

    // 7. Phase 2 schema tables & repos (Music, Audiobooks w/ Chapters, Podcasts, Ebooks + CFI Progress)
    let book_item = catalog::create_media_item(
        pool,
        lib1.id,
        None,
        ItemKind::Ebook,
        ClientTab::Read,
        IdentificationState::Matched,
        "Dune",
        Some("Frank Herbert's classic"),
        Some(1965),
        None,
        &serde_json::json!({"openlibrary": "OL893415W"}),
    )
    .await
    .unwrap();
    phase2::upsert_ebook_details(
        pool,
        book_item.id,
        "epub",
        Some("Frank Herbert"),
        Some("Dune Chronicles"),
        Some(1.0),
        Some("Chilton"),
        Some("9780441172719"),
        Some("en"),
        Some(412),
        Some(32),
        false,
        &serde_json::json!([{"title": "Book I: Dune", "href": "ch1.xhtml", "page_number": 1, "level": 0}]),
    )
    .await
    .unwrap();
    let eb = phase2::get_ebook_details(pool, book_item.id).await.unwrap().unwrap();
    assert_eq!(eb.format, "epub");
    assert_eq!(eb.author.as_deref(), Some("Frank Herbert"));

    let loc = serde_json::json!({"cfi": "epubcfi(/6/4[ch1]!/4/2/1:0)", "page_number": 14, "total_pages": 412, "scroll_pct": 0.034});
    let prog = catalog::upsert_progress(
        pool,
        admin.id,
        book_item.id,
        0,
        0.034,
        1.0,
        false,
        None,
        None,
        Some(&loc),
    )
    .await
    .unwrap();
    assert_eq!(prog.ebook_locator.unwrap()["page_number"], 14);

    let ab_item = catalog::create_media_item(
        pool,
        lib1.id,
        None,
        ItemKind::Audiobook,
        ClientTab::Listen,
        IdentificationState::Matched,
        "Project Hail Mary",
        None,
        Some(2021),
        Some(58_000_000),
        &serde_json::json!({}),
    )
    .await
    .unwrap();
    phase2::upsert_audiobook_details(
        pool,
        ab_item.id,
        Some("Andy Weir"),
        Some("Ray Porter"),
        None,
        None,
        Some("Audible"),
        None,
        Some("B08G9PRS1K"),
        false,
        2,
        1.25,
    )
    .await
    .unwrap();
    let chs = phase2::replace_media_chapters(
        pool,
        ab_item.id,
        &[
            phase2::ChapterInput {
                media_file_id: None,
                chapter_index: 0,
                title: "Chapter 1".into(),
                start_ms: 0,
                end_ms: 1_200_000,
                file_offset_ms: 0,
            },
            phase2::ChapterInput {
                media_file_id: None,
                chapter_index: 1,
                title: "Chapter 2".into(),
                start_ms: 1_200_000,
                end_ms: 2_500_000,
                file_offset_ms: 0,
            },
        ],
    )
    .await
    .unwrap();
    assert_eq!(chs.len(), 2);
    assert_eq!(phase2::list_media_chapters(pool, ab_item.id).await.unwrap().len(), 2);

    let track_item = catalog::create_media_item(
        pool,
        lib1.id,
        None,
        ItemKind::Track,
        ClientTab::Listen,
        IdentificationState::Matched,
        "Time",
        None,
        Some(1973),
        Some(413_000),
        &serde_json::json!({}),
    )
    .await
    .unwrap();
    phase2::upsert_music_track_details(
        pool,
        track_item.id,
        Some("Pink Floyd"),
        Some("Pink Floyd"),
        Some("The Dark Side of the Moon"),
        Some(4),
        Some(1),
        Some(-6.5),
        Some(-7.1),
        Some("Ticking away..."),
        Some("[00:00.00] Ticking away..."),
        Some(44100),
        Some(16),
        Some(2),
    )
    .await
    .unwrap();
    assert_eq!(
        phase2::get_music_track_details(pool, track_item.id).await.unwrap().unwrap().track_number,
        Some(4)
    );

    let pod_ep = catalog::create_media_item(
        pool,
        lib1.id,
        None,
        ItemKind::PodcastEpisode,
        ClientTab::Watch,
        IdentificationState::Matched,
        "Episode 42: Rust Systems",
        None,
        Some(2025),
        Some(3_600_000),
        &serde_json::json!({}),
    )
    .await
    .unwrap();
    phase2::upsert_podcast_episode_details(
        pool,
        pod_ep.id,
        Some("Systems Unpacked"),
        Some(42),
        Some(2),
        Some("2025-02-01"),
        true,
        Some("Deep dive on Rust media servers"),
    )
    .await
    .unwrap();
    assert!(phase2::get_podcast_episode_details(pool, pod_ep.id).await.unwrap().unwrap().is_video);
}

#[tokio::test]
async fn embedded_postgres_full_lifecycle() {
    let tmp = tempfile::tempdir().unwrap();
    let db = PrismDb::connect(tmp.path(), None).await.unwrap();
    assert!(db.is_embedded());
    run_full_db_suite(&db).await;
    db.shutdown().await;

    // Re-open existing pgdata cluster to confirm persistence across restarts!
    let db2 = PrismDb::connect(tmp.path(), None).await.unwrap();
    assert_eq!(users::count_users(db2.pool()).await.unwrap(), 2);
    db2.shutdown().await;
}

#[tokio::test]
async fn external_postgres_parity_when_configured() {
    let Ok(url) = std::env::var("PRISM_TEST_EXTERNAL_DATABASE_URL") else {
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    let db = PrismDb::connect(tmp.path(), Some(&url)).await.unwrap();
    assert!(!db.is_embedded());
    run_full_db_suite(&db).await;
    db.shutdown().await;
}
