use std::path::Path;

use prism_core::{ArtifactKind, DetectedKind, PrismError, ProcessingState, Result};
use prism_db::repos::{catalog as catalog_repo, phase2 as phase2_repo};
use prism_media::{
    classify_owned_media, parse_audio_filename, parse_audio_title, scan_audio_file,
    AudioScanResult, OwnedMediaClassification, ParsedAudioName,
};
use prism_protocol::ServerEvent;
use uuid::Uuid;

use super::artwork::cache_inline_artwork;
use crate::state::WorkerState;

/// What every per-kind audio ingest step needs about the file being ingested.
#[derive(Clone, Copy)]
pub(super) struct AudioCtx<'a> {
    pub state: &'a WorkerState,
    pub obj: &'a catalog_repo::SourceObjectRow,
    pub local_path: &'a Path,
    pub scan: &'a AudioScanResult,
    pub poster_id: Option<Uuid>,
    pub fallback_title: &'a String,
    /// False when only the name is known (a cloud-only file): nothing beside it may be read
    /// either, since reading a placeholder downloads it.
    pub from_contents: bool,
}

/// Scans a local audio file via pure-Rust `lofty`/`symphonia` and organizes it into
/// Music (`Album -> Track`), Audiobook (single-file or multi-file folder virtual timeline),
/// or Audio-Only Podcast (`Listen` tab) — strictly in Postgres with ZERO file moving!
pub async fn ingest_local_audio_object(
    state: &WorkerState,
    obj: &catalog_repo::SourceObjectRow,
    local_path: &Path,
    fingerprint: &str,
    pending_items: &[(Uuid, Uuid)],
) -> Result<bool> {
    let scan = scan_audio_file(local_path)?;
    ingest_audio(
        state,
        obj,
        local_path,
        &scan,
        fingerprint,
        pending_items,
        true,
    )
    .await
}

/// Files a cloud-only audio file from its name and folders alone, without downloading it. Its
/// tags are read if and when the cloud lane downloads it.
pub async fn ingest_named_audio_object(
    state: &WorkerState,
    obj: &catalog_repo::SourceObjectRow,
    path: &Path,
    pending_items: &[(Uuid, Uuid)],
) -> Result<bool> {
    let scan = AudioScanResult::default();
    ingest_audio(state, obj, path, &scan, "", pending_items, false).await
}

async fn ingest_audio(
    state: &WorkerState,
    obj: &catalog_repo::SourceObjectRow,
    local_path: &Path,
    scan: &AudioScanResult,
    fingerprint: &str,
    pending_items: &[(Uuid, Uuid)],
    from_contents: bool,
) -> Result<bool> {
    // Update media_files technical metadata without needing ffprobe
    sqlx::query(
        r#"
        UPDATE media_files
        SET container = COALESCE($2, container),
            audio_codec = COALESCE($3, audio_codec),
            bitrate_bps = COALESCE($4, bitrate_bps),
            sample_rate = COALESCE($5, sample_rate),
            bit_depth = COALESCE($6, bit_depth),
            channels = COALESCE($7, channels)
        WHERE source_object_id = $1
        "#,
    )
    .bind(obj.id)
    .bind(&scan.container)
    .bind(&scan.codec)
    .bind(scan.bitrate_bps)
    .bind(scan.sample_rate)
    .bind(scan.bit_depth)
    .bind(scan.channels)
    .execute(state.db.pool())
    .await
    .map_err(|e| PrismError::Database(format!("update audio media_files failed: {e}")))?;

    // Extract artwork from embedded tag or sibling folder cover
    let poster_id = if let Some((ref mime, ref bytes)) = scan.embedded_cover {
        cache_inline_artwork(
            state,
            &format!("audio-cover:{fingerprint}"),
            ArtifactKind::Poster,
            mime,
            bytes,
        )
        .await
        .ok()
    } else if let Some(ref folder_cover) = scan.folder_cover_path {
        if let Ok(bytes) = tokio::fs::read(folder_cover).await {
            let mime = if folder_cover
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("png"))
            {
                "image/png"
            } else {
                "image/jpeg"
            };
            let folder_fp = format!(
                "folder-cover:{}",
                blake3::hash(folder_cover.to_string_lossy().as_bytes()).to_hex()
            );
            cache_inline_artwork(state, &folder_fp, ArtifactKind::Poster, mime, &bytes)
                .await
                .ok()
        } else {
            None
        }
    } else {
        None
    };

    let fallback_title = super::file_stem_title(&obj.filename);
    let ctx = AudioCtx {
        state,
        obj,
        local_path,
        scan,
        poster_id,
        fallback_title: &fallback_title,
        from_contents,
    };

    // Music with neither a title nor an artist tag: AcoustID candidates (when enabled).
    let mut untagged_tracks: Vec<Uuid> = Vec::new();
    // Music whose artist came from its file name (or nowhere): looked up online.
    let mut guessed_tracks: Vec<Uuid> = Vec::new();
    let artist_tagged = scan.artist.is_some() || scan.album_artist.is_some();
    for &(item_id, library_id) in pending_items {
        let lib_ct: Option<String> =
            sqlx::query_scalar("SELECT content_type FROM libraries WHERE id = $1")
                .bind(library_id)
                .fetch_optional(state.db.pool())
                .await
                .map_err(|e| {
                    PrismError::Database(format!("lookup library content_type failed: {e}"))
                })?;
        let cls = classify_owned_media(
            &obj.relative_path,
            DetectedKind::Audio,
            Some(scan),
            lib_ct.as_deref(),
        );

        match cls {
            OwnedMediaClassification::MusicTrack => {
                if ingest_music_track(&ctx, item_id, library_id).await? {
                    untagged_tracks.push(item_id);
                }
                if !artist_tagged {
                    guessed_tracks.push(item_id);
                }
            }
            OwnedMediaClassification::Audiobook => {
                super::audiobook::ingest_audiobook_file(&ctx, item_id, library_id).await?;
            }
            OwnedMediaClassification::AudioPodcast => {
                super::podcast::ingest_audio_podcast_episode(&ctx, item_id, library_id).await?;
            }
            _ => {}
        }
    }

    catalog_repo::update_source_object_processing(
        state.db.pool(),
        obj.id,
        ProcessingState::Ready,
        None,
        None,
        None,
    )
    .await?;
    if from_contents {
        // Without the contents there are no tags to judge; the cloud lane decides later.
        crate::fingerprinting::on_untagged_tracks(state, obj.id, &untagged_tracks).await?;
    }
    crate::online_match::enqueue(state, &guessed_tracks).await?;
    Ok(true)
}

const UNKNOWN_ARTIST: &str = "Unknown Artist";
const VARIOUS_ARTISTS: &str = "Various Artists";

/// Album artist for a file with no artist tags. An `Artist/Album/` layout names it; a single
/// folder named after the track's artist is that artist's; any other folder (a dump of singles
/// by many artists, some unknown) is a compilation, so its tracks stay together in one album.
fn untagged_album_artist(
    parsed: &ParsedAudioName,
    artist: &str,
    album_tagged: bool,
    parent_folder: Option<&str>,
) -> String {
    if let Some(folder_artist) = &parsed.album_artist {
        return folder_artist.clone();
    }
    if album_tagged {
        return artist.to_string();
    }
    match parent_folder {
        Some(folder) if !folder.eq_ignore_ascii_case(artist) => VARIOUS_ARTISTS.to_string(),
        _ => artist.to_string(),
    }
}

/// Files a track under its album (created on first sight). Returns true when the file has
/// neither a title nor an artist tag, i.e. it is a candidate for audio fingerprinting.
async fn ingest_music_track(ctx: &AudioCtx<'_>, item_id: Uuid, library_id: Uuid) -> Result<bool> {
    let AudioCtx {
        state,
        obj,
        scan,
        poster_id,
        fallback_title,
        ..
    } = *ctx;
    let untagged = scan.title.is_none() && scan.artist.is_none() && scan.album_artist.is_none();
    // Tags win; the file's name and folders fill whatever they leave out.
    let mut parsed = parse_audio_filename(&obj.relative_path);
    // No artist tag, but a title tag like `Artist - Title`: that tag is the better source.
    let mut title_tag = scan.title.clone();
    if let (Some(tag), None, None) = (&scan.title, &scan.artist, &scan.album_artist) {
        let from_tag = parse_audio_title(tag);
        if let Some(artist) = from_tag.artist {
            parsed.artist = Some(artist);
            title_tag = Some(from_tag.title);
        }
    }
    let title = title_tag.unwrap_or_else(|| {
        if parsed.title.is_empty() {
            fallback_title.clone()
        } else {
            parsed.title.clone()
        }
    });
    let artist = scan
        .artist
        .clone()
        .or_else(|| scan.album_artist.clone())
        .or_else(|| parsed.artist.clone())
        .unwrap_or_else(|| UNKNOWN_ARTIST.into());
    let parent_folder = Path::new(&obj.relative_path)
        .parent()
        .and_then(|p| p.file_name())
        .and_then(|s| s.to_str())
        .map(ToString::to_string);
    let album_name = scan
        .album
        .clone()
        .or_else(|| parsed.album.clone())
        .or_else(|| parent_folder.clone())
        .unwrap_or_else(|| "Singles".into());
    let album_artist = match (&scan.album_artist, &scan.artist) {
        (Some(album_artist), _) => album_artist.clone(),
        (None, Some(_)) => artist.clone(),
        (None, None) => untagged_album_artist(
            &parsed,
            &artist,
            scan.album.is_some(),
            parent_folder.as_deref(),
        ),
    };
    let track_number = scan.track_number.or(parsed.track_number);

    let album_id = ensure_music_album(
        state,
        library_id,
        &album_name,
        &album_artist,
        scan.year,
        poster_id,
    )
    .await?;

    sqlx::query(
        r#"
        UPDATE media_items
        SET parent_id = $2,
            item_kind = 'track',
            client_tab = 'listen',
            identification_state = 'matched',
            title = $3,
            sort_title = $4,
            year = COALESCE($5, year),
            duration_ms = COALESCE($6, duration_ms),
            poster_artifact_id = COALESCE($7, poster_artifact_id),
            updated_at = NOW()
        WHERE id = $1
        "#,
    )
    .bind(item_id)
    .bind(album_id)
    .bind(&title)
    .bind(title.to_ascii_lowercase())
    .bind(scan.year)
    .bind(scan.duration_ms)
    .bind(poster_id)
    .execute(state.db.pool())
    .await
    .map_err(|e| PrismError::Database(format!("update music track item failed: {e}")))?;

    phase2_repo::upsert_music_track_details(
        state.db.pool(),
        item_id,
        Some(&artist),
        Some(&album_artist),
        Some(&album_name),
        track_number,
        scan.disc_number,
        scan.replaygain_track_db,
        scan.replaygain_album_db,
        scan.lyrics_text.as_deref(),
        scan.lyrics_lrc.as_deref(),
        scan.sample_rate,
        scan.bit_depth,
        scan.channels,
    )
    .await?;
    crate::analysis::enqueue_loudness_for_item(state, item_id).await?;

    state.emit(ServerEvent::ItemIdentified {
        item_id,
        library_id,
        title,
    });
    Ok(untagged)
}

/// The album `album_name` by `artist_name` in the library, created on first sight. Tracks of one
/// album are ingested in parallel, so finding-or-creating it is serialized per album: the lock is
/// held by a transaction and released when it ends, even on error.
async fn ensure_music_album(
    state: &WorkerState,
    library_id: Uuid,
    album_name: &str,
    artist_name: &str,
    year: Option<i32>,
    poster_id: Option<Uuid>,
) -> Result<Uuid> {
    let mut lock = state
        .db
        .pool()
        .begin()
        .await
        .map_err(|e| PrismError::Database(format!("begin album lock failed: {e}")))?;
    let key = format!(
        "music-album:{library_id}:{}:{}",
        album_name.to_lowercase(),
        artist_name.to_lowercase()
    );
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
        .bind(&key)
        .execute(&mut *lock)
        .await
        .map_err(|e| PrismError::Database(format!("take album lock failed: {e}")))?;
    let id =
        find_or_create_music_album(state, library_id, album_name, artist_name, year, poster_id)
            .await?;
    lock.commit()
        .await
        .map_err(|e| PrismError::Database(format!("release album lock failed: {e}")))?;
    Ok(id)
}

async fn find_or_create_music_album(
    state: &WorkerState,
    library_id: Uuid,
    album_name: &str,
    artist_name: &str,
    year: Option<i32>,
    poster_id: Option<Uuid>,
) -> Result<Uuid> {
    let existing: Option<Uuid> = sqlx::query_scalar(
        r#"
        SELECT mi.id
        FROM media_items mi
        JOIN music_album_details mad ON mad.item_id = mi.id
        WHERE mi.library_id = $1
          AND mi.item_kind = 'album'
          AND LOWER(mi.title) = LOWER($2)
          AND LOWER(mad.artist_name) = LOWER($3)
        LIMIT 1
        "#,
    )
    .bind(library_id)
    .bind(album_name)
    .bind(artist_name)
    .fetch_optional(state.db.pool())
    .await
    .map_err(|e| PrismError::Database(format!("lookup music album failed: {e}")))?;

    if let Some(id) = existing {
        if let Some(pid) = poster_id {
            let _ = sqlx::query(
                "UPDATE media_items SET poster_artifact_id = COALESCE(poster_artifact_id, $2) WHERE id = $1",
            )
            .bind(id)
            .bind(pid)
            .execute(state.db.pool())
            .await;
        }
        return Ok(id);
    }

    let id = prism_core::new_id();
    sqlx::query(
        r#"
        INSERT INTO media_items (id, library_id, item_kind, client_tab, identification_state, title, sort_title, year, poster_artifact_id)
        VALUES ($1, $2, 'album', 'listen', 'matched', $3, $4, $5, $6)
        "#,
    )
    .bind(id)
    .bind(library_id)
    .bind(album_name)
    .bind(album_name.to_ascii_lowercase())
    .bind(year)
    .bind(poster_id)
    .execute(state.db.pool())
    .await
    .map_err(|e| PrismError::Database(format!("insert music album failed: {e}")))?;

    phase2_repo::upsert_music_album_details(
        state.db.pool(),
        id,
        artist_name,
        Some("album"),
        None,
        None,
        None,
        None,
    )
    .await?;
    Ok(id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use prism_media::parse_audio_filename;

    fn album_artist(path: &str, album_tagged: bool) -> String {
        let parsed = parse_audio_filename(path);
        let artist = parsed
            .artist
            .clone()
            .unwrap_or_else(|| UNKNOWN_ARTIST.into());
        let parent = Path::new(path)
            .parent()
            .and_then(|p| p.file_name())
            .and_then(|s| s.to_str());
        untagged_album_artist(&parsed, &artist, album_tagged, parent)
    }

    #[test]
    fn untagged_folder_of_singles_is_one_compilation() {
        assert_eq!(
            album_artist("Mixtape/- Lookas - Genesis.mp3", false),
            VARIOUS_ARTISTS
        );
        // Names without an artist land in the same album, not an "Unknown Artist" twin.
        assert_eq!(
            album_artist("Mixtape/TRAP MUSIC MIX.mp3", false),
            VARIOUS_ARTISTS
        );
    }

    #[test]
    fn artist_folders_and_tagged_albums_keep_their_artist() {
        assert_eq!(
            album_artist("Daft Punk/Discovery/01 One More Time.mp3", false),
            "Daft Punk"
        );
        assert_eq!(album_artist("Lookas/Lookas - Genesis.mp3", false), "Lookas");
        assert_eq!(
            album_artist("Mixtape/- Lookas - Genesis.mp3", true),
            "Lookas"
        );
        assert_eq!(album_artist("Lookas - Genesis.mp3", false), "Lookas");
    }
}
