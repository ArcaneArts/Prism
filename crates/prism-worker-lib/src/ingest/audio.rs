use std::path::Path;

use prism_core::{
    ArtifactKind, DetectedKind, IdentificationState, PrismError, ProcessingState, Result,
};
use prism_db::repos::{catalog as catalog_repo, phase2 as phase2_repo};
use prism_media::{
    classify_owned_media, is_generic_audio_title, parse_audio_filename, parse_audio_title,
    scan_audio_file, AudioScanResult, OwnedMediaClassification, ParsedAudioName,
};
use prism_protocol::ServerEvent;
use uuid::Uuid;

use super::artwork::cache_inline_artwork;
use crate::job_gate::CreateLock;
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

    // Music with no title and artist tags, or no artist at all: AcoustID candidates (when
    // enabled).
    let mut untagged_tracks: Vec<Uuid> = Vec::new();
    // Music missing an artist tag, an album or a cover: looked up in the online catalogs. A track
    // whose tags name it keeps its names and only gains what is missing.
    let mut lookups: Vec<(Uuid, bool)> = Vec::new();
    // Tracks whose tags name them but carry no synced lyrics: LRCLIB may have some. (A looked-up
    // track asks once its lookup settles its names.)
    let mut lyric_lookups: Vec<Uuid> = Vec::new();
    let artist_tagged = scan.artist.is_some() || scan.album_artist.is_some();
    let fully_tagged = artist_tagged && scan.title.is_some();
    let needs_lookup = !fully_tagged || scan.album.is_none() || poster_id.is_none();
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
                if needs_lookup {
                    // A guessed single/filename album is not authoritative when the tags omitted
                    // an album; let the catalog supply the real release while keeping fully tagged
                    // album metadata intact.
                    lookups.push((item_id, fully_tagged && scan.album.is_some()));
                } else if scan.lyrics_lrc.is_none() {
                    lyric_lookups.push(item_id);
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
    crate::online_match::enqueue_tracks(state, &lookups).await?;
    crate::online_match::lyrics::enqueue(state, &lyric_lookups).await?;
    Ok(true)
}

const UNKNOWN_ARTIST: &str = "Unknown Artist";
const VARIOUS_ARTISTS: &str = "Various Artists";

/// Where a track without an album tag belongs.
#[derive(Debug, PartialEq)]
enum UntaggedAlbum {
    /// An `Artist/Album/` folder layout, or a folder of numbered tracks (`01 Title`): an album.
    Folder(String),
    /// Anything else, like a download folder full of songs by different artists: each track is
    /// its own single by its artist, as streaming services show singles. Online matching may
    /// later move it onto the album it was released on.
    Single,
}

fn untagged_album(
    parsed: &ParsedAudioName,
    track_number: Option<i32>,
    parent_folder: Option<&str>,
) -> UntaggedAlbum {
    if let Some(album) = &parsed.album {
        return UntaggedAlbum::Folder(album.clone());
    }
    match (track_number, parent_folder) {
        (Some(_), Some(folder)) => UntaggedAlbum::Folder(folder.to_string()),
        _ => UntaggedAlbum::Single,
    }
}

/// Album artist for a folder album with no artist tags: the `Artist/` folder, else the track's
/// artist when the folder is named after them, else a compilation.
fn untagged_album_artist(parsed: &ParsedAudioName, artist: &str, folder: &str) -> String {
    if let Some(folder_artist) = &parsed.album_artist {
        return folder_artist.clone();
    }
    if folder.eq_ignore_ascii_case(artist)
        || folder.to_lowercase().starts_with(&artist.to_lowercase())
    {
        artist.to_string()
    } else {
        VARIOUS_ARTISTS.to_string()
    }
}

fn should_leave_music_pending(title: &str, artist: Option<&str>) -> bool {
    artist.is_none_or(prism_media::is_placeholder_audio_tag) || is_generic_audio_title(title)
}

/// Files a track under its album (created on first sight). Returns true when the file has
/// neither a title nor an artist tag, or no artist could be found at all, i.e. it is a candidate
/// for audio fingerprinting.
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
    let mut title_tag = scan
        .title
        .as_deref()
        .map(|tag| parse_audio_title(tag).title);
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

    if should_leave_music_pending(&title, Some(&artist)) {
        let previous_parent: Option<Uuid> = sqlx::query_as::<_, (Option<Uuid>,)>(
            "SELECT parent_id FROM media_items
             WHERE id = $1 AND metadata_locked = FALSE AND identification_state <> 'manual'",
        )
        .bind(item_id)
        .fetch_optional(state.db.pool())
        .await
        .map_err(|e| PrismError::Database(format!("load generic music parent failed: {e}")))?
        .and_then(|(parent,)| parent);
        sqlx::query("DELETE FROM music_track_details WHERE item_id = $1")
            .bind(item_id)
            .execute(state.db.pool())
            .await
            .map_err(|e| {
                PrismError::Database(format!("clear generic music details failed: {e}"))
            })?;
        sqlx::query(
            "UPDATE media_items
             SET parent_id = NULL, item_kind = 'unclassified_audio', client_tab = 'pending',
                 identification_state = $2, title = $3, sort_title = LOWER($3),
                 duration_ms = COALESCE($4, duration_ms), poster_artifact_id = COALESCE($5, poster_artifact_id),
                 updated_at = NOW()
             WHERE id = $1 AND metadata_locked = FALSE AND identification_state <> 'manual'",
        )
        .bind(item_id)
        .bind(IdentificationState::Uncategorized.as_str())
        .bind(&title)
        .bind(scan.duration_ms)
        .bind(poster_id)
        .execute(state.db.pool())
        .await
        .map_err(|e| PrismError::Database(format!("leave generic music pending failed: {e}")))?;
        if let Some(parent_id) = previous_parent {
            remove_album_if_empty(state, parent_id).await?;
        }
        state.emit(ServerEvent::ItemIdentified {
            item_id,
            library_id,
            title,
        });
        return Ok(true);
    }
    let parent_folder = Path::new(&obj.relative_path)
        .parent()
        .and_then(|p| p.file_name())
        .and_then(|s| s.to_str())
        .map(ToString::to_string);
    let track_number = scan.track_number.or(parsed.track_number);
    let (album_name, album_artist) = match &scan.album {
        Some(album) => (
            album.clone(),
            scan.album_artist.clone().unwrap_or_else(|| artist.clone()),
        ),
        None => match untagged_album(&parsed, track_number, parent_folder.as_deref()) {
            UntaggedAlbum::Folder(folder) => {
                let album_artist = match (&scan.album_artist, &scan.artist) {
                    (Some(album_artist), _) => album_artist.clone(),
                    (None, Some(_)) => artist.clone(),
                    (None, None) => untagged_album_artist(&parsed, &artist, &folder),
                };
                (folder, album_artist)
            }
            UntaggedAlbum::Single => (title.clone(), artist.clone()),
        },
    };

    let album_id = ensure_music_album(
        state,
        library_id,
        &album_name,
        &album_artist,
        scan.year,
        poster_id,
        item_id,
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
    // The genre tag files the track and its album under Listen > Genres.
    if let Some(field) = &scan.genre {
        let genres = prism_media::metadata_match::split_genres(field);
        crate::identifier::attach_genres(state, item_id, &genres).await?;
        crate::identifier::attach_genres(state, album_id, &genres).await?;
    }

    state.emit(ServerEvent::ItemIdentified {
        item_id,
        library_id,
        title,
    });
    // No artist from tags or name: only the audio itself can say what it is.
    Ok(untagged || artist == UNKNOWN_ARTIST)
}

/// The lock key of an album; held while finding, creating, filling or emptying it.
pub(crate) fn album_lock_key(library_id: Uuid, album_name: &str, artist_name: &str) -> String {
    format!(
        "music-album:{library_id}:{}:{}",
        album_name.to_lowercase(),
        artist_name.to_lowercase()
    )
}

/// Files `track_id` under the album `album_name` by `artist_name` in the library, creating the
/// album on first sight. Tracks are ingested in parallel and an album left empty is removed, so
/// finding the album and attaching the track happen under one per-album lock.
pub(crate) async fn ensure_music_album(
    state: &WorkerState,
    library_id: Uuid,
    album_name: &str,
    artist_name: &str,
    year: Option<i32>,
    poster_id: Option<Uuid>,
    track_id: Uuid,
) -> Result<Uuid> {
    let lock =
        CreateLock::take(state, &album_lock_key(library_id, album_name, artist_name)).await?;
    let id =
        find_or_create_music_album(state, library_id, album_name, artist_name, year, poster_id)
            .await?;
    sqlx::query("UPDATE media_items SET parent_id = $2 WHERE id = $1")
        .bind(track_id)
        .bind(id)
        .execute(state.db.pool())
        .await
        .map_err(|e| PrismError::Database(format!("attach track to album failed: {e}")))?;
    lock.release().await?;
    Ok(id)
}

/// Albums with no cover take their first track's artwork (by disc and track number), so an album
/// whose release has no cover in the catalogs still shows the art its files carry. `only` limits
/// it to one album; locked albums are left alone. Returns how many albums gained a cover.
pub(crate) async fn fill_album_covers(state: &WorkerState, only: Option<Uuid>) -> Result<u64> {
    let done = sqlx::query(
        "UPDATE media_items a SET poster_artifact_id = t.poster, updated_at = NOW()
         FROM (SELECT DISTINCT ON (t.parent_id) t.parent_id, t.poster_artifact_id AS poster
               FROM media_items t LEFT JOIN music_track_details mt ON mt.item_id = t.id
               WHERE t.item_kind = 'track' AND t.parent_id IS NOT NULL
                 AND t.poster_artifact_id IS NOT NULL
                 AND ($1::uuid IS NULL OR t.parent_id = $1)
               ORDER BY t.parent_id, mt.disc_number NULLS LAST, mt.track_number NULLS LAST,
                        t.sort_title) t
         WHERE a.id = t.parent_id AND a.item_kind = 'album' AND a.poster_artifact_id IS NULL
           AND a.metadata_locked = FALSE",
    )
    .bind(only)
    .execute(state.db.pool())
    .await
    .map_err(|e| PrismError::Database(format!("fill album covers from tracks: {e}")))?;
    Ok(done.rows_affected())
}

/// Removes an album nobody curated once its last track has moved elsewhere.
pub(crate) async fn remove_album_if_empty(state: &WorkerState, album_id: Uuid) -> Result<()> {
    let album: Option<(Uuid, String, Option<String>)> = sqlx::query_as(
        "SELECT a.library_id, a.title, d.artist_name FROM media_items a
         LEFT JOIN music_album_details d ON d.item_id = a.id
         WHERE a.id = $1 AND a.item_kind = 'album'",
    )
    .bind(album_id)
    .fetch_optional(state.db.pool())
    .await
    .map_err(|e| PrismError::Database(format!("load album for cleanup failed: {e}")))?;
    let Some((library_id, title, artist)) = album else {
        return Ok(());
    };
    let key = album_lock_key(library_id, &title, artist.as_deref().unwrap_or_default());
    let lock = CreateLock::take(state, &key).await?;
    sqlx::query(
        "DELETE FROM media_items a
         WHERE a.id = $1 AND a.metadata_locked = FALSE AND a.identification_state <> 'manual'
           AND NOT EXISTS (SELECT 1 FROM media_items c WHERE c.parent_id = a.id)
           AND NOT EXISTS (SELECT 1 FROM media_files mf WHERE mf.item_id = a.id)",
    )
    .bind(album_id)
    .execute(state.db.pool())
    .await
    .map_err(|e| PrismError::Database(format!("remove empty album failed: {e}")))?;
    lock.release().await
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

    #[test]
    fn loose_downloads_are_singles_and_numbered_folders_are_albums() {
        let loose = parse_audio_filename("Music/PHANTOMAPIMUSIC/- Aero Chord - Surface.mp3");
        assert_eq!(
            untagged_album(&loose, None, Some("PHANTOMAPIMUSIC")),
            UntaggedAlbum::Single
        );
        assert_eq!(
            untagged_album(&loose, Some(3), Some("Discovery")),
            UntaggedAlbum::Folder("Discovery".into())
        );
        let layout = parse_audio_filename("Music/Daft Punk/Discovery/01 One More Time.mp3");
        assert_eq!(
            untagged_album(&layout, layout.track_number, Some("Discovery")),
            UntaggedAlbum::Folder("Discovery".into())
        );
        assert_eq!(
            untagged_album_artist(&layout, "Daft Punk", "Discovery"),
            "Daft Punk"
        );
    }

    #[test]
    fn generic_music_stays_pending_without_an_artist() {
        assert!(should_leave_music_pending("Track 07", None));
        assert!(should_leave_music_pending(
            "New Recording 3",
            Some("Unknown Artist")
        ));
        assert!(should_leave_music_pending(
            "Voice 001",
            Some("Unknown Artist")
        ));
        assert!(!should_leave_music_pending(
            "Inertia Creeps",
            Some("Massive Attack")
        ));
        assert!(!should_leave_music_pending("Song", Some("Various Artists")));
    }
}
