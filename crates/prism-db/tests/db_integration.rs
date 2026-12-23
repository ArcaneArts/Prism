use prism_core::smart::{
    SmartField, SmartMatch, SmartOperator, SmartRange, SmartRule, SmartRuleGroup, SmartSort,
    SmartValue,
};
use prism_core::{rating, DetectedKind, EncoderPreference, PrismError};
use prism_core::{
    AccessMode, ClientTab, ContentType, DriverKind, IdentificationState, ItemKind, JobType,
    LibraryAccessLevel, Platform, S3FilenameMode,
};
use prism_crypto::{hash_password, verify_password, KeyWrapper, WorkerIdentity};
use prism_db::repos::{
    catalog, collections, fingerprints, jobs, markers, phase2, playlists, profiles, reading,
    sessions, smart, storage, users, watch_party, worker,
};
use prism_db::PrismDb;
use uuid::Uuid;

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

    for legacy_budget in [0, 1_048_577] {
        sqlx::query("UPDATE worker_config SET transcode_settings = $1 WHERE id = 1")
            .bind(serde_json::json!({"temp_cache_max_mb": legacy_budget}))
            .execute(pool)
            .await
            .unwrap();
        let loaded = worker::transcode_settings(pool).await.unwrap();
        assert_eq!(loaded.temp_cache_max_mb, 4096);
        assert_eq!(loaded.hw_accel_preference, EncoderPreference::Auto);
        let mut update = prism_core::TranscodeSettingsUpdate::from(&loaded);
        update.temp_cache_max_mb = None;
        let saved = worker::update_transcode_settings(pool, Some(update))
            .await
            .unwrap();
        assert_eq!(saved.temp_cache_max_mb, 4096);
    }
    sqlx::query("UPDATE worker_config SET transcode_settings = $1 WHERE id = 1")
        .bind(serde_json::json!({"hw_accel_preference": "legacy-encoder"}))
        .execute(pool)
        .await
        .unwrap();
    let legacy = worker::transcode_settings(pool).await.unwrap();
    assert_eq!(legacy.hw_accel_preference, EncoderPreference::Software);
    let mut older_client = prism_core::TranscodeSettingsUpdate::from(&legacy);
    older_client.hw_accel_preference = None;
    worker::update_transcode_settings(pool, Some(older_client))
        .await
        .unwrap();
    let stored: String = sqlx::query_scalar(
        "SELECT transcode_settings->>'hw_accel_preference' FROM worker_config WHERE id = 1",
    )
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(stored, "legacy-encoder");
    sqlx::query("UPDATE worker_config SET transcode_settings = $1 WHERE id = 1")
        .bind(serde_json::json!({
            "hls_segment_duration_secs": 3, "temp_cache_max_mb": 512, "hw_accel_preference": "software"
        }))
        .execute(pool)
        .await
        .unwrap();
    let mut settings = worker::transcode_settings(pool).await.unwrap();
    assert_eq!(settings.max_concurrent_transcodes, 2);
    assert_eq!(settings.hls_segment_duration_secs, 3);
    assert_eq!(settings.idle_timeout_minutes, 15);
    assert_eq!(settings.temp_cache_max_mb, 512);
    assert_eq!(settings.max_output_mib, 0);
    assert_eq!(settings.hw_accel_preference, EncoderPreference::Software);
    settings.max_concurrent_transcodes = 5;
    settings.idle_timeout_minutes = 30;
    settings.max_output_mib = 2048;
    worker::update_transcode_settings(pool, Some((&settings).into()))
        .await
        .unwrap();
    let saved = worker::transcode_settings(pool).await.unwrap();
    assert_eq!(saved.max_concurrent_transcodes, 5);
    assert_eq!(saved.idle_timeout_minutes, 30);
    assert_eq!(saved.temp_cache_max_mb, 512);
    assert_eq!(saved.max_output_mib, 2048);
    assert_eq!(saved.hw_accel_preference, EncoderPreference::Software);
    let reset = worker::update_transcode_settings(pool, None).await.unwrap();
    assert_eq!(reset.max_concurrent_transcodes, 2);
    assert_eq!(reset.hls_segment_duration_secs, 4);
    assert_eq!(reset.idle_timeout_minutes, 15);
    assert_eq!(reset.temp_cache_max_mb, 4096);
    assert_eq!(reset.max_output_mib, 0);
    assert_eq!(reset.hw_accel_preference, EncoderPreference::Auto);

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
    assert!(
        users::create_user(pool, "ALICE", "Dup", &admin_hash, false, false, None, None)
            .await
            .is_err()
    );

    // 3. Storage connections, overlapping sources & multi-source libraries
    let creds_blob = kek
        .wrap(b"{\"access_key\":\"a\",\"secret_key\":\"b\"}")
        .unwrap();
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
    let lib2 = storage::create_library(pool, "Guest Watch", ContentType::Movies, None, None, None)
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
    assert!(users::check_library_access(pool, &admin, lib1.id, true)
        .await
        .unwrap());
    assert!(!users::check_library_access(pool, &member, lib1.id, false)
        .await
        .unwrap());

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

    assert!(users::check_library_access(pool, &member, lib1.id, false)
        .await
        .unwrap());
    assert!(!users::check_library_access(pool, &member, lib1.id, true)
        .await
        .unwrap());
    assert!(users::check_library_access(pool, &member, lib2.id, true)
        .await
        .unwrap());

    // 5. Sessions, refresh rotation & replay-attack family revocation + relay linkage key
    let created = sessions::create_session(
        pool,
        profiles::ProfileScope::main(member.id),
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

    let (rotated_sess, new_rt) = sessions::rotate_refresh_token(pool, &created.refresh_token, 30)
        .await
        .unwrap();
    assert!(sessions::is_session_active(pool, rotated_sess.id)
        .await
        .unwrap());

    // Replaying the old refresh token MUST fail AND revoke the entire session family + relay key!
    assert!(
        sessions::rotate_refresh_token(pool, &created.refresh_token, 30)
            .await
            .is_err()
    );
    assert!(!sessions::is_session_active(pool, rotated_sess.id)
        .await
        .unwrap());
    assert!(sessions::rotate_refresh_token(pool, &new_rt, 30)
        .await
        .is_err());
    assert!(sessions::list_active_relay_keys(pool)
        .await
        .unwrap()
        .is_empty());

    // 6. Durable job queue (FOR UPDATE SKIP LOCKED)
    let j1 = jobs::enqueue_job(
        pool,
        JobType::ScanSource,
        serde_json::json!({"source_id": src_local.id}),
    )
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
    let eb = phase2::get_ebook_details(pool, book_item.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(eb.format, "epub");
    assert_eq!(eb.author.as_deref(), Some("Frank Herbert"));

    let loc = serde_json::json!({"cfi": "epubcfi(/6/4[ch1]!/4/2/1:0)", "page_number": 14, "total_pages": 412, "scroll_pct": 0.034});
    let prog = catalog::upsert_progress(
        pool,
        profiles::ProfileScope::main(admin.id),
        book_item.id,
        &catalog::ProgressWrite {
            percent_complete: 0.034,
            playback_rate: 1.0,
            ebook_locator: Some(&loc),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert!(prog.applied);
    assert_eq!(prog.row.ebook_locator.unwrap()["page_number"], 14);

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
    assert_eq!(
        phase2::list_media_chapters(pool, ab_item.id)
            .await
            .unwrap()
            .len(),
        2
    );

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
        phase2::get_music_track_details(pool, track_item.id)
            .await
            .unwrap()
            .unwrap()
            .track_number,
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
    assert!(
        phase2::get_podcast_episode_details(pool, pod_ep.id)
            .await
            .unwrap()
            .unwrap()
            .is_video
    );

    run_phase3_suite(
        pool,
        Phase3Fixtures {
            admin: admin.id,
            member: member.id,
            lib1: lib1.id,
            src_local: src_local.id,
            track: track_item.id,
            audiobook: ab_item.id,
            book: book_item.id,
        },
    )
    .await;
    pending_discovery(pool, src_movies.id, lib1.id, lib2.id).await;
}

async fn pending_discovery(pool: &sqlx::PgPool, source: Uuid, first: Uuid, other: Uuid) {
    let libraries = [first, other];
    for (name, kind) in [
        ("fresh.mkv", DetectedKind::Video),
        ("fresh.flac", DetectedKind::Audio),
        ("fresh.pdf", DetectedKind::Ebook),
        ("notes.xyz", DetectedKind::Unknown),
    ] {
        let (object, _) = catalog::upsert_discovered_object(
            pool,
            source,
            name,
            name,
            name,
            1024,
            None,
            Some("1"),
            kind,
        )
        .await
        .unwrap();
        let pending = || async {
            catalog::list_pending_objects_for_libraries(pool, &libraries)
                .await
                .unwrap()
                .into_iter()
                .filter(|row| row.source_object_id == object.id)
                .collect::<Vec<_>>()
        };
        let unlinked = pending().await;
        if kind == DetectedKind::Unknown {
            assert_eq!(unlinked.len(), 2);
            assert!(unlinked.iter().all(|row| row.item_id.is_none()));
            continue;
        }
        assert!(
            unlinked.is_empty(),
            "{name} was offered before it had a playable item"
        );
        let link = || catalog::ensure_pending_item_for_object(pool, first, &object);
        let (scan, upload, retry) = tokio::join!(link(), link(), link());
        let links = [scan.unwrap(), upload.unwrap(), retry.unwrap()];
        let pair = links[0];
        assert!(links
            .iter()
            .all(|link| (link.0, link.1) == (pair.0, pair.1)));
        let states = links.map(|(_, _, state)| state);
        let count = |expected| states.iter().filter(|&&state| state == expected).count();
        assert_eq!(count(catalog::ItemLinkState::Created), 1);
        assert_eq!(count(catalog::ItemLinkState::AwaitingProbe), 2);
        let visible = pending().await;
        assert_eq!(visible.len(), 1);
        assert_eq!(visible[0].library_id, Some(first));
        assert_eq!(visible[0].item_id, Some(pair.0));
        assert_eq!(visible[0].processing_state, "discovered");
        assert_eq!(visible[0].guess_title.as_deref(), Some(name));
        let second = catalog::ensure_pending_item_for_object(pool, other, &object)
            .await
            .unwrap();
        assert_ne!(pair.0, second.0);
        let both = pending().await;
        assert_eq!(both.len(), 2);
        assert!(both
            .iter()
            .any(|row| row.library_id == Some(other) && row.item_id == Some(second.0)));
        let files: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM media_files WHERE source_object_id = $1")
                .bind(object.id)
                .fetch_one(pool)
                .await
                .unwrap();
        assert_eq!(files, 2);
    }
}

struct Phase3Fixtures {
    admin: Uuid,
    member: Uuid,
    lib1: Uuid,
    src_local: Uuid,
    track: Uuid,
    audiobook: Uuid,
    book: Uuid,
}

async fn new_item(
    pool: &sqlx::PgPool,
    lib: Uuid,
    parent: Option<Uuid>,
    kind: ItemKind,
    title: &str,
    rating: Option<&str>,
) -> Uuid {
    let tab = match kind {
        ItemKind::Track | ItemKind::Audiobook => ClientTab::Listen,
        ItemKind::Ebook => ClientTab::Read,
        _ => ClientTab::Watch,
    };
    let item = catalog::create_media_item(
        pool,
        lib,
        parent,
        kind,
        tab,
        IdentificationState::Matched,
        title,
        None,
        Some(2020),
        Some(60_000),
        &serde_json::json!({}),
    )
    .await
    .unwrap();
    sqlx::query("UPDATE media_items SET content_rating = $2 WHERE id = $1")
        .bind(item.id)
        .bind(rating)
        .execute(pool)
        .await
        .unwrap();
    item.id
}

/// Phase 3 schema (migration 0003) + repos, run against both embedded and Docker PostgreSQL 16.
async fn run_phase3_suite(pool: &sqlx::PgPool, f: Phase3Fixtures) {
    // ---- Rating function parity (SQL `prism_rating_rank` == Rust `rating_rank`) ----
    let mut samples: Vec<Option<&str>> = rating::KNOWN_RATINGS.iter().map(|r| Some(*r)).collect();
    samples.extend([
        Some(" tv_ma "),
        Some("pg-13"),
        Some("tv y7 fv"),
        Some("NR"),
        Some(""),
        Some("Unrated"),
        None,
    ]);
    for sample in samples {
        assert_eq!(
            profiles::sql_rating_rank(pool, sample).await.unwrap(),
            rating::rating_rank(sample),
            "rating rank parity for {sample:?}"
        );
    }

    // ---- Kids / parental profiles & server-side restriction resolution ----
    let kids = profiles::create_profile(
        pool,
        f.member,
        &profiles::ProfileInput {
            name: "Kiddo",
            is_kids: true,
            max_content_rating: Some("PG"),
            allow_unrated: false,
            max_bitrate_bps: Some(2_000_000),
            ..Default::default()
        },
        Some("$argon2id$fake-hash"),
    )
    .await
    .unwrap();
    assert!(matches!(
        profiles::create_profile(
            pool,
            f.member,
            &profiles::ProfileInput {
                name: "kiddo",
                ..Default::default()
            },
            None
        )
        .await,
        Err(PrismError::Conflict(_))
    ));
    assert_eq!(
        profiles::list_profiles(pool, f.member).await.unwrap().len(),
        1
    );
    assert!(matches!(
        profiles::resolve_restrictions(pool, f.admin, Some(kids.id)).await,
        Err(PrismError::Forbidden(_))
    ));

    let none = profiles::resolve_restrictions(pool, f.member, None)
        .await
        .unwrap();
    assert!(!none.is_restricted());
    let kid = profiles::resolve_restrictions(pool, f.member, Some(kids.id))
        .await
        .unwrap();
    assert_eq!(kid.max_content_rating.as_deref(), Some("PG"));
    assert_eq!(kid.max_bitrate_bps, Some(2_000_000));
    assert!(!kid.allow_unrated);

    // User-level limits combine with the profile (stricter wins).
    sqlx::query(
        "UPDATE users SET content_rating_limit = 'G', max_bitrate_bps = 1000000 WHERE id = $1",
    )
    .bind(f.member)
    .execute(pool)
    .await
    .unwrap();
    let both = profiles::resolve_restrictions(pool, f.member, Some(kids.id))
        .await
        .unwrap();
    assert_eq!(both.max_content_rating.as_deref(), Some("G"));
    assert_eq!(both.max_bitrate_bps, Some(1_000_000));
    sqlx::query(
        "UPDATE users SET content_rating_limit = NULL, max_bitrate_bps = NULL WHERE id = $1",
    )
    .bind(f.member)
    .execute(pool)
    .await
    .unwrap();

    let pg_movie = new_item(
        pool,
        f.lib1,
        None,
        ItemKind::Movie,
        "Paddington",
        Some("PG"),
    )
    .await;
    let r_movie = new_item(pool, f.lib1, None, ItemKind::Movie, "Alien", Some("R")).await;
    let unrated_movie = new_item(pool, f.lib1, None, ItemKind::Movie, "Home Video", None).await;
    let mature_show = new_item(
        pool,
        f.lib1,
        None,
        ItemKind::Series,
        "The Wire",
        Some("TV-MA"),
    )
    .await;
    let season = new_item(
        pool,
        f.lib1,
        Some(mature_show),
        ItemKind::Season,
        "Season 1",
        None,
    )
    .await;
    let episode = new_item(
        pool,
        f.lib1,
        Some(season),
        ItemKind::Episode,
        "The Target",
        None,
    )
    .await;
    assert!(profiles::item_allowed(pool, pg_movie, &kid).await.unwrap());
    assert!(!profiles::item_allowed(pool, r_movie, &kid).await.unwrap());
    assert!(!profiles::item_allowed(pool, unrated_movie, &kid)
        .await
        .unwrap());
    assert!(
        !profiles::item_allowed(pool, episode, &kid).await.unwrap(),
        "episodes inherit the show's TV-MA rating"
    );
    assert!(profiles::item_allowed(pool, episode, &none).await.unwrap());
    let mut lenient = kid.clone();
    lenient.allow_unrated = true;
    assert!(profiles::item_allowed(pool, unrated_movie, &lenient)
        .await
        .unwrap());

    // The active profile survives refresh-token rotation.
    let s = sessions::create_session(
        pool,
        profiles::ProfileScope::main(f.member),
        "tv-1",
        "Living Room",
        Platform::Web,
        None,
        30,
    )
    .await
    .unwrap();
    profiles::set_session_family_profile(pool, s.session.id, None, Some(kids.id))
        .await
        .unwrap();
    let (rotated, _) = sessions::rotate_refresh_token(pool, &s.refresh_token, 30)
        .await
        .unwrap();
    assert_eq!(
        profiles::get_session_profile(pool, rotated.id)
            .await
            .unwrap(),
        Some(kids.id)
    );

    // ---- Watch Together rooms, members, snapshots & chat log ----
    let room = watch_party::create_room(
        pool,
        "MOVIE7",
        "Movie night",
        f.admin,
        None,
        "Alice",
        pg_movie,
        None,
        "host_only",
    )
    .await
    .unwrap();
    assert_eq!(room.status, "idle");
    assert!(watch_party::create_room(
        pool, "MOVIE7", "dup", f.admin, None, "Alice", pg_movie, None, "open"
    )
    .await
    .is_err());
    assert!(matches!(
        watch_party::create_room(
            pool, "BADMODE", "x", f.admin, None, "Alice", pg_movie, None, "anarchy"
        )
        .await,
        Err(PrismError::BadRequest(_))
    ));
    assert_eq!(
        watch_party::get_room_by_code(pool, "movie7")
            .await
            .unwrap()
            .unwrap()
            .id,
        room.id
    );
    watch_party::upsert_member(pool, room.id, f.member, Some(kids.id), "Bob")
        .await
        .unwrap();
    let guest = profiles::ProfileScope::new(f.member, Some(kids.id));
    assert_eq!(
        watch_party::list_members(pool, room.id, true)
            .await
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        watch_party::visible_room_ids(pool, rotated.id, guest, None)
            .await
            .unwrap()
            .len(),
        1
    );
    assert!(
        watch_party::save_room_state(pool, room.id, "playing", 12_000, 1.0, 1)
            .await
            .unwrap()
    );
    assert!(
        !watch_party::save_room_state(pool, room.id, "paused", 9_000, 1.0, 1)
            .await
            .unwrap(),
        "stale versions never regress state"
    );
    assert!(
        watch_party::save_room_state(pool, room.id, "paused", 15_000, 1.0, 2)
            .await
            .unwrap()
    );
    let snap = watch_party::get_room(pool, room.id).await.unwrap().unwrap();
    assert_eq!(
        (snap.status.as_str(), snap.position_ms, snap.state_version),
        ("paused", 15_000, 2)
    );
    watch_party::set_host(pool, room.id, f.member)
        .await
        .unwrap();
    let members = watch_party::list_members(pool, room.id, true)
        .await
        .unwrap();
    assert_eq!(
        members.iter().find(|m| m.role == "host").unwrap().user_id,
        f.member
    );
    watch_party::set_control_mode(pool, room.id, "open")
        .await
        .unwrap();
    for (i, text) in ["hi", "popcorn ready", "🍿"].iter().enumerate() {
        let kind = if i == 2 { "reaction" } else { "chat" };
        watch_party::append_event(
            pool,
            room.id,
            Some(f.admin),
            kind,
            Some(15_000),
            &serde_json::json!({"text": text}),
        )
        .await
        .unwrap();
    }
    watch_party::append_event(
        pool,
        room.id,
        Some(f.admin),
        "seek",
        Some(20_000),
        &serde_json::json!({}),
    )
    .await
    .unwrap();
    let chat = watch_party::recent_events(pool, room.id, &["chat", "reaction"], 2)
        .await
        .unwrap();
    assert_eq!(chat.len(), 2);
    assert_eq!(chat[0].payload["text"], "popcorn ready");
    assert_eq!(chat[1].event_type, "reaction");
    assert!(matches!(
        watch_party::leave_room(
            pool,
            room.id,
            guest,
            watch_party::Departure::TransferTo(Uuid::nil()),
        )
        .await,
        Err(PrismError::NotFound(_))
    ));
    assert_eq!(
        watch_party::visible_room_ids(pool, rotated.id, guest, None)
            .await
            .unwrap(),
        vec![room.id]
    );
    watch_party::leave_room(
        pool,
        room.id,
        profiles::ProfileScope::main(f.admin),
        watch_party::Departure::Member,
    )
    .await
    .unwrap();
    assert_eq!(
        watch_party::list_members(pool, room.id, true)
            .await
            .unwrap()
            .len(),
        1
    );
    watch_party::leave_room(pool, room.id, guest, watch_party::Departure::LastMember)
        .await
        .unwrap();
    let closed = watch_party::get_room(pool, room.id).await.unwrap().unwrap();
    assert!(closed.closed_at.is_some());
    watch_party::close_room(pool, room.id).await.unwrap();
    let retried = watch_party::get_room(pool, room.id).await.unwrap().unwrap();
    assert_eq!(retried.closed_at, closed.closed_at);
    assert!(watch_party::visible_room_ids(pool, rotated.id, guest, None)
        .await
        .unwrap()
        .is_empty());
    assert!(
        !watch_party::save_room_state(pool, room.id, "playing", 1, 1.0, 99)
            .await
            .unwrap()
    );

    // ---- Playlists, collaborators, ratings & play history ----
    let pl = playlists::create_playlist(
        pool,
        f.admin,
        "Road Trip",
        None,
        "manual",
        "private",
        None,
        None,
        None,
    )
    .await
    .unwrap();
    assert_eq!(
        playlists::playlist_access(pool, pl.id, f.member)
            .await
            .unwrap(),
        playlists::PlaylistAccess::None
    );
    let entries = playlists::append_items(pool, pl.id, &[f.track, f.audiobook, f.track], f.admin)
        .await
        .unwrap();
    assert_eq!(
        entries.iter().map(|e| e.position).collect::<Vec<_>>(),
        vec![0, 1, 2]
    );
    let viewer = profiles::ContentRestrictions::unrestricted();
    let libraries = [f.lib1];
    playlists::reorder_entries(
        pool,
        pl.id,
        &[entries[2].id, entries[0].id, entries[1].id],
        &libraries,
        &viewer,
    )
    .await
    .unwrap();
    assert!(matches!(
        playlists::reorder_entries(pool, pl.id, &[entries[0].id], &libraries, &viewer).await,
        Err(PrismError::BadRequest(_))
    ));
    let listed = playlists::list_entries(pool, pl.id).await.unwrap();
    assert_eq!(
        listed.iter().map(|e| e.id).collect::<Vec<_>>(),
        vec![entries[2].id, entries[0].id, entries[1].id]
    );
    playlists::remove_entry(pool, pl.id, entries[1].id, &libraries, &viewer)
        .await
        .unwrap();
    assert_eq!(playlists::list_entries(pool, pl.id).await.unwrap().len(), 2);
    playlists::set_collaborator(pool, pl.id, f.member, false)
        .await
        .unwrap();
    assert_eq!(
        playlists::playlist_access(pool, pl.id, f.member)
            .await
            .unwrap(),
        playlists::PlaylistAccess::View
    );
    playlists::set_collaborator(pool, pl.id, f.member, true)
        .await
        .unwrap();
    assert!(playlists::playlist_access(pool, pl.id, f.member)
        .await
        .unwrap()
        .can_edit());
    assert_eq!(
        playlists::list_collaborators(pool, pl.id).await.unwrap()[0].username,
        "bob"
    );
    assert_eq!(
        playlists::list_playlists_for_user(pool, f.member)
            .await
            .unwrap()
            .len(),
        1
    );
    playlists::remove_collaborator(pool, pl.id, f.member)
        .await
        .unwrap();
    assert!(playlists::list_playlists_for_user(pool, f.member)
        .await
        .unwrap()
        .is_empty());

    assert!(matches!(
        playlists::create_playlist(
            pool, f.admin, "Broken", None, "smart", "public", None, None, None
        )
        .await,
        Err(PrismError::BadRequest(_))
    ));
    let rules = serde_json::json!({"match_mode": "all", "rules": [{"field": "artist", "operator": "is", "value": "Pink Floyd"}]});
    let smart = playlists::create_playlist(
        pool,
        f.admin,
        "Floyd",
        None,
        "smart",
        "public",
        Some(&rules),
        Some("year_desc"),
        Some(50),
    )
    .await
    .unwrap();
    assert!(matches!(
        playlists::append_items(pool, smart.id, &[f.track], f.admin).await,
        Err(PrismError::BadRequest(_))
    ));
    assert_eq!(
        playlists::playlist_access(pool, smart.id, f.member)
            .await
            .unwrap(),
        playlists::PlaylistAccess::View
    );

    playlists::set_item_rating(pool, profiles::ProfileScope::main(f.admin), f.track, Some(4), None)
        .await
        .unwrap();
    playlists::set_item_rating(pool, profiles::ProfileScope::main(f.admin), f.track, None, Some(true))
        .await
        .unwrap();
    assert_eq!(
        playlists::get_item_rating(pool, profiles::ProfileScope::main(f.admin), f.track)
            .await
            .unwrap(),
        Some((Some(4), true))
    );
    assert!(
        playlists::set_item_rating(pool, profiles::ProfileScope::main(f.admin), f.track, Some(9), None)
            .await
            .is_err()
    );

    let h1 = playlists::accumulate_play(
        pool, f.admin, None, f.track, "track", "playlist", 30_000, 0, false, 300,
    )
    .await
    .unwrap();
    let h2 = playlists::accumulate_play(
        pool, f.admin, None, f.track, "track", "playlist", 45_000, 0, true, 300,
    )
    .await
    .unwrap();
    assert_eq!(
        h1.id, h2.id,
        "progress pings within the window merge into one session"
    );
    assert_eq!((h2.played_ms, h2.completed), (75_000, true));
    playlists::record_play(
        pool,
        f.admin,
        None,
        f.audiobook,
        "audiobook",
        "direct",
        chrono::Utc::now(),
        600_000,
        0,
        false,
    )
    .await
    .unwrap();
    let since = chrono::Utc::now() - chrono::Duration::days(7);
    let history = playlists::HistoryAccess::Viewer {
        scope: profiles::ProfileScope::main(f.admin),
        libraries: &libraries,
        restrictions: &viewer,
    };
    let (plays, _, ms, _, done, _) = playlists::usage_since(pool, history, since).await.unwrap();
    assert_eq!((plays, ms, done), (2, 675_000, 1));
    assert_eq!(
        playlists::listening_since(pool, history, since)
            .await
            .unwrap(),
        (675_000, 1)
    );
    let top = playlists::top_tracks(pool, history, since, 5)
        .await
        .unwrap();
    assert_eq!((top.len(), top[0].played_ms), (1, 75_000));
    assert_eq!(
        (top[0].item_id, top[0].key.as_str()),
        (Some(f.track), "Time")
    );
    assert_eq!(
        playlists::top_artists(pool, history, since, 5)
            .await
            .unwrap()[0]
            .key,
        "Pink Floyd"
    );
    assert_eq!(
        playlists::list_history(pool, history, &[], 10)
            .await
            .unwrap()
            .len(),
        2
    );

    // ---- Source object + media file used by loudness / markers / fingerprints ----
    let (obj, _) = catalog::upsert_discovered_object(
        pool,
        f.src_local,
        "show/ep1.mkv",
        "show/ep1.mkv",
        "ep1.mkv",
        1234,
        None,
        Some("1"),
        DetectedKind::Video,
    )
    .await
    .unwrap();
    let (obj_item, obj_file, _) = catalog::ensure_pending_item_for_object(pool, f.lib1, &obj)
        .await
        .unwrap();

    // ---- Loudness ----
    markers::upsert_loudness(
        pool,
        obj.id,
        Some(obj_item),
        "r128",
        Some(-23.0),
        Some(4.5),
        Some(-1.2),
        Some(5.0),
        None,
    )
    .await
    .unwrap();
    markers::upsert_loudness(
        pool,
        obj.id,
        None,
        "r128",
        Some(-14.0),
        Some(4.5),
        Some(-0.5),
        Some(-4.0),
        Some(-3.5),
    )
    .await
    .unwrap();
    let ld = markers::get_loudness(pool, obj.id).await.unwrap().unwrap();
    assert_eq!(
        (ld.item_id, ld.track_gain_db, ld.album_gain_db),
        (Some(obj_item), Some(-4.0), Some(-3.5))
    );
    assert!(
        markers::upsert_loudness(pool, obj.id, None, "guess", None, None, None, None, None)
            .await
            .is_err()
    );
    assert!(markers::list_tracks_missing_loudness(pool, 10)
        .await
        .unwrap()
        .iter()
        .all(|(_, item)| *item != f.track));

    // ---- Intro / credits markers (manual > chapter > fingerprint) ----
    markers::upsert_marker(
        pool,
        obj_item,
        Some(obj_file),
        "intro",
        61_000,
        91_000,
        "fingerprint",
        0.91,
    )
    .await
    .unwrap();
    markers::upsert_marker(
        pool,
        obj_item,
        Some(obj_file),
        "intro",
        60_000,
        90_000,
        "chapter",
        1.0,
    )
    .await
    .unwrap();
    markers::upsert_marker(
        pool,
        obj_item,
        Some(obj_file),
        "credits",
        1_300_000,
        1_380_000,
        "fingerprint",
        0.8,
    )
    .await
    .unwrap();
    markers::upsert_marker(
        pool,
        obj_item,
        Some(obj_file),
        "credits",
        1_310_000,
        1_380_000,
        "fingerprint",
        0.85,
    )
    .await
    .unwrap();
    assert!(matches!(
        markers::upsert_marker(pool, obj_item, None, "intro", 5_000, 5_000, "manual", 1.0).await,
        Err(PrismError::BadRequest(_))
    ));
    let mk = markers::list_markers(pool, obj_item).await.unwrap();
    assert_eq!(mk.len(), 2);
    let intro = mk.iter().find(|m| m.marker_type == "intro").unwrap();
    assert_eq!((intro.source.as_str(), intro.start_ms), ("chapter", 60_000));
    assert_eq!(
        mk.iter()
            .find(|m| m.marker_type == "credits")
            .unwrap()
            .start_ms,
        1_310_000
    );
    assert_eq!(
        markers::delete_markers(pool, obj_item, Some("fingerprint"))
            .await
            .unwrap(),
        2
    );

    // ---- Fingerprints, suggestions & feature settings ----
    fingerprints::upsert_fingerprint(
        pool,
        obj.id,
        "keyframe_dhash",
        1,
        Some(1_400_000),
        Some(12),
        &[1, 2, 3, 4],
        None,
    )
    .await
    .unwrap();
    fingerprints::upsert_fingerprint(
        pool,
        obj.id,
        "keyframe_dhash",
        1,
        Some(1_400_000),
        Some(12),
        &[9, 9, 9, 9],
        None,
    )
    .await
    .unwrap();
    assert_eq!(
        fingerprints::get_fingerprint(pool, obj.id, "keyframe_dhash")
            .await
            .unwrap()
            .unwrap()
            .data,
        vec![9, 9, 9, 9]
    );
    assert!(
        fingerprints::list_identified_fingerprints(pool, "keyframe_dhash")
            .await
            .unwrap()
            .is_empty(),
        "pending items are not references"
    );
    sqlx::query("UPDATE media_items SET identification_state = 'matched' WHERE id = $1")
        .bind(obj_item)
        .execute(pool)
        .await
        .unwrap();
    let refs = fingerprints::list_identified_fingerprints(pool, "keyframe_dhash")
        .await
        .unwrap();
    assert_eq!((refs.len(), refs[0].0), (1, obj_item));
    assert!(
        fingerprints::upsert_fingerprint(pool, obj.id, "md5", 1, None, None, &[0], None)
            .await
            .is_err()
    );
    fingerprints::upsert_suggestion(
        pool,
        obj.id,
        "acoustid",
        "mbid-1",
        "track",
        "Time",
        Some(1973),
        0.62,
        &serde_json::json!({}),
    )
    .await
    .unwrap();
    fingerprints::upsert_suggestion(
        pool,
        obj.id,
        "keyframe_hash",
        "item-x",
        "movie",
        "Alien",
        Some(1979),
        0.97,
        &serde_json::json!({"matched": 12}),
    )
    .await
    .unwrap();
    fingerprints::upsert_suggestion(
        pool,
        obj.id,
        "acoustid",
        "mbid-1",
        "track",
        "Time",
        Some(1973),
        0.71,
        &serde_json::json!({}),
    )
    .await
    .unwrap();
    let sugg = fingerprints::list_suggestions(pool, obj.id).await.unwrap();
    assert_eq!(sugg.len(), 2);
    assert_eq!(
        (sugg[0].provider.as_str(), sugg[1].confidence),
        ("keyframe_hash", 0.71)
    );
    fingerprints::clear_suggestions(pool, obj.id).await.unwrap();
    assert!(fingerprints::list_suggestions(pool, obj.id)
        .await
        .unwrap()
        .is_empty());
    assert_eq!(
        fingerprints::get_feature_settings(pool).await.unwrap(),
        serde_json::json!({})
    );
    fingerprints::merge_feature_settings(pool, &serde_json::json!({"acoustid_enabled": true}))
        .await
        .unwrap();
    let fs = fingerprints::merge_feature_settings(
        pool,
        &serde_json::json!({"keyframe_hashing_enabled": true}),
    )
    .await
    .unwrap();
    assert_eq!(
        fs,
        serde_json::json!({"acoustid_enabled": true, "keyframe_hashing_enabled": true})
    );

    // ---- Annotations (EPUB CFI, PDF page rects, audiobook timestamps) with tombstone sync ----
    let owner = profiles::ProfileScope::main(f.admin);
    let (hl, inserted) = reading::create_annotation(
        pool,
        owner,
        f.book,
        &reading::AnnotationInput {
            kind: "highlight",
            locator_type: "epub_cfi",
            cfi_range: Some("epubcfi(/6/4[ch1]!/4/2,/1:0,/1:24)"),
            selected_text: Some("I must not fear."),
            color: Some("yellow"),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert!(inserted);
    assert!(matches!(
        reading::create_annotation(
            pool,
            owner,
            f.book,
            &reading::AnnotationInput {
                kind: "highlight",
                locator_type: "epub_cfi",
                ..Default::default()
            }
        )
        .await,
        Err(PrismError::BadRequest(_))
    ));
    let rects = serde_json::json!([{"x": 0.1, "y": 0.2, "width": 0.5, "height": 0.03}]);
    reading::create_annotation(
        pool,
        owner,
        f.book,
        &reading::AnnotationInput {
            kind: "note",
            locator_type: "pdf_page",
            page_number: Some(12),
            rects: Some(&rects),
            note_markdown: Some("**key** idea"),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    reading::create_annotation(
        pool,
        owner,
        f.audiobook,
        &reading::AnnotationInput {
            kind: "bookmark",
            locator_type: "audio_time",
            position_ms: Some(1_234_000),
            chapter_title: Some("Chapter 2"),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let anns = reading::list_annotations(pool, owner, f.book, None)
        .await
        .unwrap();
    assert_eq!(anns.len(), 2);
    assert!(
        reading::list_annotations(pool, profiles::ProfileScope::main(f.member), f.book, None)
            .await
            .unwrap()
            .is_empty(),
        "annotations are per-user"
    );
    let checkpoint = chrono::Utc::now();
    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    let edited = reading::update_annotation(
        pool,
        owner,
        hl.id,
        None,
        Some("Litany against fear"),
        None,
        Some(hl.updated_at),
    )
    .await
    .unwrap();
    assert_eq!(
        (edited.note_markdown.as_deref(), edited.color.as_deref()),
        (Some("Litany against fear"), Some("yellow"))
    );
    assert!(matches!(
        reading::update_annotation(
            pool,
            profiles::ProfileScope::main(f.member),
            hl.id,
            None,
            Some("x"),
            None,
            None
        )
        .await,
        Err(PrismError::NotFound(_))
    ));
    reading::delete_annotation(pool, owner, hl.id, Some(edited.updated_at))
        .await
        .unwrap();
    assert_eq!(
        reading::list_annotations(pool, owner, f.book, None)
            .await
            .unwrap()
            .len(),
        1
    );
    let delta = reading::list_annotations(pool, owner, f.book, Some(checkpoint))
        .await
        .unwrap();
    assert_eq!(delta.len(), 1);
    assert!(
        delta[0].deleted_at.is_some(),
        "incremental sync returns tombstones"
    );

    // ---- Bookshelves, goals & series progress ----
    let unrestricted = profiles::ContentRestrictions::unrestricted();
    let shelf = reading::create_bookshelf(pool, owner, "Sci-Fi Classics", None)
        .await
        .unwrap();
    assert!(matches!(
        reading::create_bookshelf(pool, owner, "sci-fi classics", None).await,
        Err(PrismError::Conflict(_))
    ));
    reading::add_to_bookshelf(pool, owner, shelf.id, f.book)
        .await
        .unwrap();
    reading::add_to_bookshelf(pool, owner, shelf.id, f.book)
        .await
        .unwrap();
    reading::add_to_bookshelf(pool, owner, shelf.id, f.audiobook)
        .await
        .unwrap();
    assert_eq!(
        reading::list_bookshelves(pool, owner, &[f.lib1], &unrestricted, Some(shelf.id))
            .await
            .unwrap()[0]
            .item_count,
        2
    );
    assert_eq!(
        reading::list_bookshelf_item_ids(pool, owner, shelf.id)
            .await
            .unwrap(),
        vec![f.book, f.audiobook]
    );
    reading::remove_from_bookshelf(pool, owner, shelf.id, f.audiobook)
        .await
        .unwrap();
    assert_eq!(
        reading::list_bookshelves(pool, owner, &[f.lib1], &unrestricted, None)
            .await
            .unwrap()[0]
            .item_count,
        1
    );

    reading::upsert_goal(pool, f.admin, "pages", "week", 50)
        .await
        .unwrap();
    let goal = reading::upsert_goal(pool, f.admin, "pages", "week", 100)
        .await
        .unwrap();
    assert_eq!(goal.target, 100);
    assert_eq!(reading::list_goals(pool, f.admin).await.unwrap().len(), 1);
    assert!(reading::upsert_goal(pool, f.admin, "pages", "week", 0)
        .await
        .is_err());
    playlists::record_play(
        pool,
        f.admin,
        None,
        f.book,
        "ebook",
        "reader",
        chrono::Utc::now(),
        1_200_000,
        30,
        true,
    )
    .await
    .unwrap();
    assert_eq!(
        reading::goal_progress(pool, history, "pages", "week")
            .await
            .unwrap()
            .0,
        30
    );
    assert_eq!(
        reading::goal_progress(pool, history, "books", "year")
            .await
            .unwrap()
            .0,
        1
    );
    assert_eq!(
        reading::goal_progress(pool, history, "minutes", "day")
            .await
            .unwrap()
            .0,
        30,
        "20 min ebook + 10 min audiobook"
    );

    let messiah = new_item(pool, f.lib1, None, ItemKind::Ebook, "Dune Messiah", None).await;
    phase2::upsert_ebook_details(
        pool,
        messiah,
        "epub",
        Some("Frank Herbert"),
        Some("Dune Chronicles"),
        Some(2.0),
        None,
        None,
        None,
        None,
        None,
        false,
        &serde_json::json!([]),
    )
    .await
    .unwrap();
    catalog::upsert_progress(
        pool,
        profiles::ProfileScope::main(f.admin),
        f.book,
        &catalog::ProgressWrite {
            percent_complete: 1.0,
            playback_rate: 1.0,
            completed: true,
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let series = reading::series_progress(pool, owner, &[f.lib1], &unrestricted)
        .await
        .unwrap();
    let dune = series
        .iter()
        .find(|s| s.series_name == "Dune Chronicles")
        .unwrap();
    assert_eq!((dune.total_items, dune.completed_items), (2, 1));
    assert_eq!(
        (dune.next_item_id, dune.next_series_index),
        (Some(messiah), Some(2.0))
    );
    assert!(
        reading::series_progress(pool, owner, &[], &unrestricted)
            .await
            .unwrap()
            .is_empty(),
        "series respect library access"
    );

    // ---- Collections / box sets ----
    let manual = collections::create_collection(pool, Some(f.admin), "Favourites", None)
        .await
        .unwrap();
    collections::add_collection_item(pool, manual.id, r_movie, None)
        .await
        .unwrap();
    collections::add_collection_item(pool, manual.id, pg_movie, Some(-1))
        .await
        .unwrap();
    assert_eq!(
        collections::list_collection_item_ids(pool, manual.id)
            .await
            .unwrap(),
        vec![pg_movie, r_movie]
    );
    let t1 =
        collections::upsert_tmdb_collection(pool, "10", "Alien Collection", Some("In space..."))
            .await
            .unwrap()
            .unwrap();
    let t2 = collections::upsert_tmdb_collection(pool, "10", "Alien Collection", None)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        (t1.id, t2.overview.as_deref(), t2.kind.as_str()),
        (t2.id, Some("In space..."), "tmdb")
    );
    collections::add_collection_item(pool, t1.id, r_movie, None)
        .await
        .unwrap();
    assert_eq!(
        collections::list_collections(pool, &[f.lib1])
            .await
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        collections::collections_for_item(pool, r_movie)
            .await
            .unwrap()
            .len(),
        2
    );
    collections::remove_collection_item(pool, manual.id, r_movie)
        .await
        .unwrap();
    assert_eq!(
        collections::get_collection(pool, manual.id)
            .await
            .unwrap()
            .unwrap()
            .item_count,
        1
    );
    collections::delete_collection(pool, t1.id).await.unwrap();
    assert!(collections::list_collections(pool, &[Uuid::nil()])
        .await
        .unwrap()
        .is_empty());

    let child = profiles::ProfileScope::new(f.member, Some(kids.id));
    reading::create_annotation(
        pool,
        child,
        f.book,
        &reading::AnnotationInput {
            kind: "bookmark",
            locator_type: "pdf_page",
            page_number: Some(8),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(
        reading::list_all_annotations(pool, child)
            .await
            .unwrap()
            .len(),
        1
    );
    profiles::delete_profile(pool, f.member, kids.id)
        .await
        .unwrap();
    assert!(
        reading::list_all_annotations(pool, profiles::ProfileScope::main(f.member))
            .await
            .unwrap()
            .is_empty(),
        "a deleted profile's notes must not move to main"
    );
    for session_id in [s.session.id, rotated.id, Uuid::new_v4()] {
        assert!(!sessions::is_session_active(pool, session_id).await.unwrap());
        assert!(matches!(
            profiles::get_session_profile(pool, session_id).await,
            Err(PrismError::Unauthorized(_))
        ));
    }
    assert!(matches!(
        sessions::create_session(
            pool,
            profiles::ProfileScope::new(f.member, Some(kids.id)),
            "tv-2",
            "Bedroom",
            Platform::Web,
            None,
            30,
        )
        .await,
        Err(PrismError::Unauthorized(_))
    ));
    assert!(sessions::list_active_relay_keys(pool)
        .await
        .unwrap()
        .is_empty());

    run_smart_playlist_suite(pool, f.admin, f.lib1).await;
}

#[allow(clippy::too_many_arguments)]
async fn smart_track(
    pool: &sqlx::PgPool,
    lib: Uuid,
    parent: Option<Uuid>,
    kind: ItemKind,
    title: &str,
    artist: &str,
    year: i32,
    duration_ms: i64,
    added_days_ago: i64,
    genre: Option<&str>,
) -> Uuid {
    let item = catalog::create_media_item(
        pool,
        lib,
        parent,
        kind,
        ClientTab::Listen,
        IdentificationState::Matched,
        title,
        None,
        Some(year),
        Some(duration_ms),
        &serde_json::json!({}),
    )
    .await
    .unwrap();
    sqlx::query(
        "UPDATE media_items SET added_at = NOW() - make_interval(days => $2) WHERE id = $1",
    )
    .bind(item.id)
    .bind(added_days_ago as i32)
    .execute(pool)
    .await
    .unwrap();
    if kind == ItemKind::Track {
        phase2::upsert_music_track_details(
            pool,
            item.id,
            Some(artist),
            Some(artist),
            Some("Album"),
            Some(1),
            Some(1),
            None,
            None,
            None,
            None,
            None,
            None,
            None,
        )
        .await
        .unwrap();
    } else {
        phase2::upsert_audiobook_details(
            pool,
            item.id,
            Some(artist),
            None,
            None,
            None,
            None,
            None,
            None,
            false,
            0,
            1.0,
        )
        .await
        .unwrap();
    }
    if let Some(g) = genre {
        tag_genre(pool, item.id, g).await;
    }
    item.id
}

async fn tag_genre(pool: &sqlx::PgPool, item: Uuid, genre: &str) {
    sqlx::query("INSERT INTO genres (id, name) VALUES ($1, $2) ON CONFLICT DO NOTHING")
        .bind(prism_core::new_id())
        .bind(genre)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO media_tags (item_id, genre_id) SELECT $1, id FROM genres WHERE LOWER(name) = LOWER($2) ON CONFLICT DO NOTHING")
        .bind(item)
        .bind(genre)
        .execute(pool)
        .await
        .unwrap();
}

/// Smart Playlist rules compiled to SQL and evaluated by PostgreSQL against known fixtures.
async fn run_smart_playlist_suite(pool: &sqlx::PgPool, user: Uuid, other_lib: Uuid) {
    let lib = storage::create_library(pool, "Smart Music", ContentType::Music, None, None, None)
        .await
        .unwrap()
        .id;
    let album = smart_track(
        pool,
        lib,
        None,
        ItemKind::Album,
        "Blue Train (Album)",
        "John Coltrane",
        1957,
        0,
        400,
        Some("Jazz"),
    )
    .await;
    let a = smart_track(
        pool,
        lib,
        Some(album),
        ItemKind::Track,
        "Blue Train",
        "John Coltrane",
        1957,
        640_000,
        400,
        None,
    )
    .await;
    let b = smart_track(
        pool,
        lib,
        None,
        ItemKind::Track,
        "So What",
        "Miles Davis",
        1959,
        545_000,
        100,
        Some("jazz"),
    )
    .await;
    let c = smart_track(
        pool,
        lib,
        None,
        ItemKind::Track,
        "Bohemian Rhapsody",
        "Queen",
        1975,
        354_000,
        2,
        Some("Rock"),
    )
    .await;
    let d = smart_track(
        pool,
        lib,
        None,
        ItemKind::Track,
        "Clair de Lune",
        "Claude Debussy",
        1905,
        300_000,
        50,
        Some("Classical"),
    )
    .await;
    let e = smart_track(
        pool,
        lib,
        None,
        ItemKind::Audiobook,
        "The Time Machine",
        "H. G. Wells",
        1895,
        9_000_000,
        10,
        None,
    )
    .await;
    let x = smart_track(
        pool,
        lib,
        None,
        ItemKind::Track,
        "Explicit Cut",
        "MC Test",
        2021,
        200_000,
        1,
        None,
    )
    .await;
    sqlx::query("UPDATE media_items SET content_rating = 'TV-MA' WHERE id = $1")
        .bind(x)
        .execute(pool)
        .await
        .unwrap();
    // The album row itself is not playable and must never appear.
    for _ in 0..5 {
        playlists::record_play(
            pool,
            user,
            None,
            a,
            "track",
            "direct",
            chrono::Utc::now(),
            60_000,
            0,
            true,
        )
        .await
        .unwrap();
    }
    playlists::record_play(
        pool,
        user,
        None,
        b,
        "track",
        "direct",
        chrono::Utc::now(),
        60_000,
        0,
        false,
    )
    .await
    .unwrap();
    for _ in 0..3 {
        playlists::record_play(
            pool,
            user,
            None,
            d,
            "track",
            "direct",
            chrono::Utc::now(),
            60_000,
            0,
            true,
        )
        .await
        .unwrap();
    }
    sqlx::query("UPDATE play_history SET started_at = NOW() - INTERVAL '40 days', ended_at = NOW() - INTERVAL '40 days' WHERE item_id = $1")
        .bind(d)
        .execute(pool)
        .await
        .unwrap();
    playlists::set_item_rating(pool, profiles::ProfileScope::main(user), a, Some(5), Some(true))
        .await
        .unwrap();
    playlists::set_item_rating(pool, profiles::ProfileScope::main(user), b, Some(4), None)
        .await
        .unwrap();
    playlists::set_item_rating(pool, profiles::ProfileScope::main(user), d, Some(2), Some(true))
        .await
        .unwrap();

    let rule = |field, operator, value| SmartRule {
        field,
        operator,
        value,
    };
    let text = |s: &str| SmartValue::Text(s.into());
    let all = |rules: Vec<SmartRule>| SmartRuleGroup {
        match_mode: SmartMatch::All,
        rules,
        groups: vec![],
    };
    let open = profiles::ContentRestrictions::unrestricted();
    let eval = |rules: SmartRuleGroup,
                sort: SmartSort,
                limit: Option<u32>,
                r: profiles::ContentRestrictions,
                libs: Vec<Uuid>| async move {
        smart::evaluate(pool, profiles::ProfileScope::main(user), &libs, &r, &rules, sort, limit)
            .await
            .unwrap()
    };

    // Genre matches the track's own tags or its album's, case-insensitively.
    let jazz = all(vec![rule(
        SmartField::Genre,
        SmartOperator::Is,
        text("JAZZ"),
    )]);
    assert_eq!(
        eval(
            jazz.clone(),
            SmartSort::TitleAsc,
            None,
            open.clone(),
            vec![lib]
        )
        .await,
        vec![a, b]
    );
    // AND: a 1950s favourite.
    let fifties_fav = all(vec![
        rule(
            SmartField::Year,
            SmartOperator::Between,
            SmartValue::Range(SmartRange {
                min: 1950.0,
                max: 1959.0,
            }),
        ),
        rule(
            SmartField::Favorite,
            SmartOperator::Is,
            SmartValue::Bool(true),
        ),
    ]);
    assert_eq!(
        eval(
            fifties_fav,
            SmartSort::TitleAsc,
            None,
            open.clone(),
            vec![lib]
        )
        .await,
        vec![a]
    );
    // OR + play-count sort.
    let rock_or_played = SmartRuleGroup {
        match_mode: SmartMatch::Any,
        rules: vec![
            rule(SmartField::Genre, SmartOperator::Is, text("rock")),
            rule(
                SmartField::PlayCount,
                SmartOperator::Gte,
                SmartValue::Number(3.0),
            ),
        ],
        groups: vec![],
    };
    assert_eq!(
        eval(
            rock_or_played,
            SmartSort::PlayCountDesc,
            None,
            open.clone(),
            vec![lib]
        )
        .await,
        vec![a, d, c]
    );
    // Nested: (artist contains "davis" OR title starts with "clair") AND rating >= 2.
    let nested = SmartRuleGroup {
        match_mode: SmartMatch::All,
        rules: vec![rule(
            SmartField::Rating,
            SmartOperator::Gte,
            SmartValue::Number(2.0),
        )],
        groups: vec![SmartRuleGroup {
            match_mode: SmartMatch::Any,
            rules: vec![
                rule(SmartField::Artist, SmartOperator::Contains, text("davis")),
                rule(SmartField::Title, SmartOperator::StartsWith, text("clair")),
            ],
            groups: vec![],
        }],
    };
    assert_eq!(
        eval(nested, SmartSort::TitleAsc, None, open.clone(), vec![lib]).await,
        vec![d, b]
    );
    // Negation keeps untagged items; dates and recency.
    let not_jazz = all(vec![rule(
        SmartField::Genre,
        SmartOperator::IsNot,
        text("jazz"),
    )]);
    assert_eq!(
        eval(
            not_jazz.clone(),
            SmartSort::TitleAsc,
            None,
            open.clone(),
            vec![lib]
        )
        .await,
        vec![c, d, x]
    );
    let stale = all(vec![rule(
        SmartField::LastPlayedDaysAgo,
        SmartOperator::Gt,
        SmartValue::Number(30.0),
    )]);
    assert_eq!(
        eval(stale, SmartSort::TitleAsc, None, open.clone(), vec![lib]).await,
        vec![d]
    );
    let old_adds = all(vec![rule(
        SmartField::AddedDaysAgo,
        SmartOperator::Gt,
        SmartValue::Number(365.0),
    )]);
    assert_eq!(
        eval(old_adds, SmartSort::TitleAsc, None, open.clone(), vec![lib]).await,
        vec![a]
    );
    let rated = all(vec![rule(
        SmartField::Rating,
        SmartOperator::Gte,
        SmartValue::Number(4.0),
    )]);
    assert_eq!(
        eval(rated, SmartSort::RatingDesc, None, open.clone(), vec![lib]).await,
        vec![a, b]
    );
    // Sort + limit.
    let short = all(vec![rule(
        SmartField::DurationMs,
        SmartOperator::Lt,
        SmartValue::Number(400_000.0),
    )]);
    assert_eq!(
        eval(
            short,
            SmartSort::DurationAsc,
            Some(2),
            open.clone(),
            vec![lib]
        )
        .await,
        vec![x, d]
    );
    // `kind` lifts the implicit tracks-only filter.
    let books = all(vec![rule(
        SmartField::Kind,
        SmartOperator::Is,
        text("audiobook"),
    )]);
    assert_eq!(
        eval(books, SmartSort::TitleAsc, None, open.clone(), vec![lib]).await,
        vec![e]
    );
    let wells = all(vec![rule(
        SmartField::Artist,
        SmartOperator::Contains,
        text("wells"),
    )]);
    assert!(
        eval(wells, SmartSort::TitleAsc, None, open.clone(), vec![lib])
            .await
            .is_empty(),
        "audiobooks excluded without a kind rule"
    );
    // Content restrictions and library access are applied in the same query.
    let kids = profiles::ContentRestrictions {
        max_content_rating: Some("TV-PG".into()),
        allow_unrated: true,
        ..Default::default()
    };
    assert_eq!(
        eval(not_jazz.clone(), SmartSort::TitleAsc, None, kids, vec![lib]).await,
        vec![c, d]
    );
    let strict = profiles::ContentRestrictions {
        max_content_rating: Some("TV-PG".into()),
        allow_unrated: false,
        ..Default::default()
    };
    assert!(
        eval(not_jazz, SmartSort::TitleAsc, None, strict, vec![lib])
            .await
            .is_empty(),
        "unrated items hidden when not allowed"
    );
    assert!(eval(
        jazz.clone(),
        SmartSort::TitleAsc,
        None,
        open.clone(),
        vec![other_lib]
    )
    .await
    .is_empty());
    assert!(eval(jazz, SmartSort::Random, None, open, vec![])
        .await
        .is_empty());
    let _ = e;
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
    // Phase 1/2 acceptance exports PRISM_TEST_EXTERNAL_PG_URL; keep the older name working too.
    let Ok(url) = std::env::var("PRISM_TEST_EXTERNAL_PG_URL")
        .or_else(|_| std::env::var("PRISM_TEST_EXTERNAL_DATABASE_URL"))
    else {
        eprintln!("external_postgres_parity_when_configured: PRISM_TEST_EXTERNAL_PG_URL not set; skipping");
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    let db = PrismDb::connect(tmp.path(), Some(&url)).await.unwrap();
    assert!(!db.is_embedded());
    run_full_db_suite(&db).await;
    db.shutdown().await;
}
