use std::path::PathBuf;
use std::process::Command;

use axum::routing::get;
use axum::{Json, Router};
use prism_core::{ClientTab, DetectedKind, ItemKind};
use prism_media::{
    build_virtual_audiobook_timeline, classify_owned_media, parse_audiobook_sidecar,
    scan_audio_file, AudnexusClient, MusicBrainzClient, OpenLibraryClient,
    OwnedMediaClassification,
};

#[tokio::test]
async fn pure_rust_audio_audiobook_podcast_scanners_and_mock_providers() {
    let tmp = tempfile::tempdir().unwrap();
    let script =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/generate_fixtures.sh");
    let status = Command::new("bash")
        .arg(&script)
        .arg(tmp.path())
        .status()
        .expect("run generate_fixtures.sh");
    assert!(status.success(), "generate_fixtures.sh failed");

    // 1. FLAC music scan (lofty + ReplayGain + synced .lrc lyrics + folder cover.png + untouched inode!)
    let flac_path = tmp
        .path()
        .join("Music/Public Domain/02 - Moonlight Sonata.flac");
    let orig_meta = std::fs::metadata(&flac_path).unwrap();
    let flac = scan_audio_file(&flac_path).unwrap();
    assert_eq!(flac.title.as_deref(), Some("Moonlight Sonata"));
    assert_eq!(flac.artist.as_deref(), Some("Ludwig van Beethoven"));
    assert_eq!(flac.album.as_deref(), Some("Piano Sonatas"));
    assert_eq!(flac.track_number, Some(2));
    assert_eq!(flac.disc_number, Some(1));
    assert_eq!(flac.year, Some(1801));
    assert!(flac.duration_ms.unwrap_or(0) >= 1500);
    assert!(flac.sample_rate.unwrap_or(0) > 0);
    assert!(flac.replaygain_track_db.is_some());
    assert!(flac
        .lyrics_lrc
        .as_deref()
        .unwrap_or("")
        .contains("Adagio sostenuto"));
    assert!(flac.folder_cover_path.is_some());
    let after_meta = std::fs::metadata(&flac_path).unwrap();
    assert_eq!(orig_meta.len(), after_meta.len());

    // 2. Multi-file folder Audiobook virtual timeline + metadata.json sidecar (zero file moving!)
    let ab_dir = tmp.path().join("Audiobooks/The Time Machine");
    let sidecar = parse_audiobook_sidecar(&ab_dir).expect("should parse metadata.json");
    assert_eq!(sidecar.title.as_deref(), Some("The Time Machine"));
    assert_eq!(sidecar.author.as_deref(), Some("H. G. Wells"));
    assert_eq!(sidecar.narrator.as_deref(), Some("Prism Narrator"));
    assert_eq!(sidecar.year, Some(1895));

    let p1 = ab_dir.join("01 - Chapter 1.mp3");
    let p2 = ab_dir.join("02 - Chapter 2.mp3");
    let s1 = scan_audio_file(&p1).unwrap();
    let s2 = scan_audio_file(&p2).unwrap();
    assert!(s1.is_audiobook_hint);
    let timeline = build_virtual_audiobook_timeline(vec![(p2.clone(), s2), (p1.clone(), s1)]);
    assert_eq!(timeline.parts.len(), 2);
    assert_eq!(timeline.parts[0].chapter_index, 0);
    assert_eq!(timeline.parts[0].start_ms, 0);
    assert!(timeline.parts[0].end_ms > 1000);
    assert_eq!(timeline.parts[1].start_ms, timeline.parts[0].end_ms);
    assert_eq!(timeline.total_duration_ms, timeline.parts[1].end_ms);
    // Files stay completely untouched in their original folder!
    assert!(p1.exists() && p2.exists());

    // 3. Single-file M4B Audiobook & Owned Video/Audio Podcasts classification
    let m4b_path = tmp.path().join("Audiobooks/Short Story.m4b");
    let m4b = scan_audio_file(&m4b_path).unwrap();
    assert!(m4b.is_audiobook_hint);
    assert_eq!(
        classify_owned_media(
            "Audiobooks/Short Story.m4b",
            DetectedKind::Audio,
            Some(&m4b),
            None
        ),
        OwnedMediaClassification::Audiobook
    );

    let pod_audio_path = tmp
        .path()
        .join("Podcasts/Rust Unpacked/S01E01 - Ownership Basics.mp3");
    let pod_audio = scan_audio_file(&pod_audio_path).unwrap();
    assert!(pod_audio.is_podcast_hint);
    let audio_pod_cls = classify_owned_media(
        "Podcasts/Rust Unpacked/S01E01 - Ownership Basics.mp3",
        DetectedKind::Audio,
        Some(&pod_audio),
        None,
    );
    assert_eq!(audio_pod_cls, OwnedMediaClassification::AudioPodcast);
    assert_eq!(audio_pod_cls.client_tab(), ClientTab::Listen);

    let video_pod_cls = classify_owned_media(
        "Podcasts/Systems Live/Episode 01 - Storage Engines.mp4",
        DetectedKind::Video,
        None,
        None,
    );
    assert_eq!(video_pod_cls, OwnedMediaClassification::VideoPodcast);
    assert_eq!(video_pod_cls.client_tab(), ClientTab::Watch);

    // 4. Deterministic offline mock HTTP server for MusicBrainz + OpenLibrary + Audnexus
    let mock_router = Router::new()
        .route(
            "/ws/2/release",
            get(|| async {
                Json(serde_json::json!({
                    "releases": [{
                        "id": "mb-rel-1234",
                        "title": "Piano Sonatas",
                        "date": "1801-01-01",
                        "score": 98,
                        "artist-credit": [{"name": "Ludwig van Beethoven"}]
                    }]
                }))
            }),
        )
        .route(
            "/search.json",
            get(|| async {
                Json(serde_json::json!({
                    "docs": [{
                        "key": "/works/OL123W",
                        "title": "The Time Machine",
                        "author_name": ["H. G. Wells"],
                        "first_publish_year": 1895,
                        "cover_i": 8231991
                    }]
                }))
            }),
        )
        .route(
            "/books/B08G9PRS1K",
            get(|| async {
                Json(serde_json::json!({
                    "asin": "B08G9PRS1K",
                    "title": "Project Hail Mary",
                    "summary": "A lone astronaut must save Earth.",
                    "authors": [{"name": "Andy Weir"}],
                    "narrators": [{"name": "Ray Porter"}],
                    "releaseDate": "2021-05-04",
                    "publisherName": "Audible Studios"
                }))
            }),
        );

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mock_addr = listener.local_addr().unwrap();
    let srv = tokio::spawn(async move {
        let _ = axum::serve(listener, mock_router).await;
    });
    let base = format!("http://{mock_addr}");

    let mb = MusicBrainzClient::new(Some(format!("{base}/ws/2")), Some(base.clone()));
    let releases = mb
        .search_releases("Piano Sonatas", Some("Ludwig van Beethoven"))
        .await
        .unwrap();
    assert_eq!(releases.len(), 1);
    assert_eq!(releases[0].provider, "musicbrainz");
    assert_eq!(releases[0].item_kind, ItemKind::Album);
    assert!(releases[0]
        .poster_url
        .as_deref()
        .unwrap()
        .contains("/release/mb-rel-1234/front-500"));

    let ol = OpenLibraryClient::new(Some(base.clone()));
    let books = ol
        .search_books("The Time Machine", ItemKind::Audiobook)
        .await
        .unwrap();
    assert_eq!(books.len(), 1);
    assert_eq!(books[0].provider, "openlibrary");
    assert_eq!(books[0].item_kind, ItemKind::Audiobook);
    assert_eq!(books[0].year, Some(1895));

    let aud = AudnexusClient::new(Some(base))
        .book("B08G9PRS1K")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(aud.title, "Project Hail Mary");
    assert_eq!(aud.narrators[0].name, "Ray Porter");

    srv.abort();
}
