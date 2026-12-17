use prism_core::{PrismError, Result};
use sqlx::{FromRow, PgPool};
use uuid::Uuid;

#[derive(Debug, Clone, FromRow)]
pub struct MusicAlbumDetailsRow {
    pub item_id: Uuid,
    pub artist_name: String,
    pub release_type: Option<String>,
    pub label: Option<String>,
    pub musicbrainz_release_id: Option<String>,
    pub total_tracks: Option<i32>,
    pub total_discs: Option<i32>,
}

#[derive(Debug, Clone, FromRow)]
pub struct MusicTrackDetailsRow {
    pub item_id: Uuid,
    pub artist_name: Option<String>,
    pub album_artist: Option<String>,
    pub album_name: Option<String>,
    pub track_number: Option<i32>,
    pub disc_number: Option<i32>,
    pub replaygain_track_db: Option<f32>,
    pub replaygain_album_db: Option<f32>,
    pub lyrics_text: Option<String>,
    pub lyrics_lrc: Option<String>,
    pub sample_rate: Option<i32>,
    pub bit_depth: Option<i32>,
    pub channels: Option<i32>,
    /// `file` or `lrclib`.
    pub lyrics_source: Option<String>,
}

#[derive(Debug, Clone, FromRow)]
pub struct AudiobookDetailsRow {
    pub item_id: Uuid,
    pub author: Option<String>,
    pub narrator: Option<String>,
    pub series_name: Option<String>,
    pub series_index: Option<f32>,
    pub publisher: Option<String>,
    pub isbn: Option<String>,
    pub asin: Option<String>,
    pub abridged: bool,
    pub total_chapters: i32,
    pub default_playback_rate: f32,
}

#[derive(Debug, Clone, FromRow)]
pub struct MediaChapterRow {
    pub id: Uuid,
    pub item_id: Uuid,
    pub media_file_id: Option<Uuid>,
    pub chapter_index: i32,
    pub title: String,
    pub start_ms: i64,
    pub end_ms: i64,
    pub file_offset_ms: i64,
}

#[derive(Debug, Clone, FromRow)]
pub struct PodcastShowDetailsRow {
    pub item_id: Uuid,
    pub author: Option<String>,
    pub category: Option<String>,
    pub is_video_podcast: bool,
    pub language: Option<String>,
}

#[derive(Debug, Clone, FromRow)]
pub struct PodcastEpisodeDetailsRow {
    pub item_id: Uuid,
    pub show_name: Option<String>,
    pub episode_number: Option<i32>,
    pub season_number: Option<i32>,
    pub published_at: Option<String>,
    pub is_video: bool,
    pub show_notes: Option<String>,
}

#[derive(Debug, Clone, FromRow)]
pub struct EbookDetailsRow {
    pub item_id: Uuid,
    pub format: String,
    pub author: Option<String>,
    pub series_name: Option<String>,
    pub series_index: Option<f32>,
    pub publisher: Option<String>,
    pub isbn: Option<String>,
    pub language: Option<String>,
    pub page_count: Option<i32>,
    pub spine_count: Option<i32>,
    pub has_drm: bool,
    pub toc: serde_json::Value,
}

#[derive(Debug, Clone)]
pub struct ChapterInput {
    pub media_file_id: Option<Uuid>,
    pub chapter_index: i32,
    pub title: String,
    pub start_ms: i64,
    pub end_ms: i64,
    pub file_offset_ms: i64,
}

#[allow(clippy::too_many_arguments)]
pub async fn upsert_music_album_details(
    pool: &PgPool,
    item_id: Uuid,
    artist_name: &str,
    release_type: Option<&str>,
    label: Option<&str>,
    musicbrainz_release_id: Option<&str>,
    total_tracks: Option<i32>,
    total_discs: Option<i32>,
) -> Result<()> {
    sqlx::query(
        r#"
        INSERT INTO music_album_details (item_id, artist_name, release_type, label, musicbrainz_release_id, total_tracks, total_discs)
        VALUES ($1, $2, $3, $4, $5, $6, $7)
        ON CONFLICT (item_id) DO UPDATE
        SET artist_name = EXCLUDED.artist_name,
            release_type = COALESCE(EXCLUDED.release_type, music_album_details.release_type),
            label = COALESCE(EXCLUDED.label, music_album_details.label),
            musicbrainz_release_id = COALESCE(EXCLUDED.musicbrainz_release_id, music_album_details.musicbrainz_release_id),
            total_tracks = COALESCE(EXCLUDED.total_tracks, music_album_details.total_tracks),
            total_discs = COALESCE(EXCLUDED.total_discs, music_album_details.total_discs)
        "#,
    )
    .bind(item_id)
    .bind(artist_name)
    .bind(release_type)
    .bind(label)
    .bind(musicbrainz_release_id)
    .bind(total_tracks)
    .bind(total_discs)
    .execute(pool)
    .await
    .map_err(|e| PrismError::Database(format!("upsert_music_album_details failed: {e}")))?;
    Ok(())
}

pub async fn get_music_album_details(
    pool: &PgPool,
    item_id: Uuid,
) -> Result<Option<MusicAlbumDetailsRow>> {
    sqlx::query_as::<_, MusicAlbumDetailsRow>(
        r#"
        SELECT item_id, artist_name, release_type, label, musicbrainz_release_id, total_tracks, total_discs
        FROM music_album_details
        WHERE item_id = $1
        "#,
    )
    .bind(item_id)
    .fetch_optional(pool)
    .await
    .map_err(|e| PrismError::Database(format!("get_music_album_details failed: {e}")))
}

#[allow(clippy::too_many_arguments)]
pub async fn upsert_music_track_details(
    pool: &PgPool,
    item_id: Uuid,
    artist_name: Option<&str>,
    album_artist: Option<&str>,
    album_name: Option<&str>,
    track_number: Option<i32>,
    disc_number: Option<i32>,
    replaygain_track_db: Option<f32>,
    replaygain_album_db: Option<f32>,
    lyrics_text: Option<&str>,
    lyrics_lrc: Option<&str>,
    sample_rate: Option<i32>,
    bit_depth: Option<i32>,
    channels: Option<i32>,
) -> Result<()> {
    sqlx::query(
        r#"
        INSERT INTO music_track_details (
            item_id, artist_name, album_artist, album_name, track_number, disc_number,
            replaygain_track_db, replaygain_album_db, lyrics_text, lyrics_lrc,
            sample_rate, bit_depth, channels, lyrics_source
        )
        VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13,
                CASE WHEN $9::text IS NOT NULL OR $10::text IS NOT NULL THEN 'file' END)
        ON CONFLICT (item_id) DO UPDATE
        SET artist_name = COALESCE(EXCLUDED.artist_name, music_track_details.artist_name),
            album_artist = COALESCE(EXCLUDED.album_artist, music_track_details.album_artist),
            album_name = COALESCE(EXCLUDED.album_name, music_track_details.album_name),
            track_number = COALESCE(EXCLUDED.track_number, music_track_details.track_number),
            disc_number = COALESCE(EXCLUDED.disc_number, music_track_details.disc_number),
            replaygain_track_db = COALESCE(EXCLUDED.replaygain_track_db, music_track_details.replaygain_track_db),
            replaygain_album_db = COALESCE(EXCLUDED.replaygain_album_db, music_track_details.replaygain_album_db),
            lyrics_text = COALESCE(EXCLUDED.lyrics_text, music_track_details.lyrics_text),
            lyrics_lrc = COALESCE(EXCLUDED.lyrics_lrc, music_track_details.lyrics_lrc),
            lyrics_source = COALESCE(EXCLUDED.lyrics_source, music_track_details.lyrics_source),
            sample_rate = COALESCE(EXCLUDED.sample_rate, music_track_details.sample_rate),
            bit_depth = COALESCE(EXCLUDED.bit_depth, music_track_details.bit_depth),
            channels = COALESCE(EXCLUDED.channels, music_track_details.channels)
        "#,
    )
    .bind(item_id)
    .bind(artist_name)
    .bind(album_artist)
    .bind(album_name)
    .bind(track_number)
    .bind(disc_number)
    .bind(replaygain_track_db)
    .bind(replaygain_album_db)
    .bind(lyrics_text)
    .bind(lyrics_lrc)
    .bind(sample_rate)
    .bind(bit_depth)
    .bind(channels)
    .execute(pool)
    .await
    .map_err(|e| PrismError::Database(format!("upsert_music_track_details failed: {e}")))?;
    Ok(())
}

pub async fn get_music_track_details(
    pool: &PgPool,
    item_id: Uuid,
) -> Result<Option<MusicTrackDetailsRow>> {
    sqlx::query_as::<_, MusicTrackDetailsRow>(
        r#"
        SELECT item_id, artist_name, album_artist, album_name, track_number, disc_number,
               replaygain_track_db, replaygain_album_db, lyrics_text, lyrics_lrc,
               sample_rate, bit_depth, channels, lyrics_source
        FROM music_track_details
        WHERE item_id = $1
        "#,
    )
    .bind(item_id)
    .fetch_optional(pool)
    .await
    .map_err(|e| PrismError::Database(format!("get_music_track_details failed: {e}")))
}

#[allow(clippy::too_many_arguments)]
pub async fn upsert_audiobook_details(
    pool: &PgPool,
    item_id: Uuid,
    author: Option<&str>,
    narrator: Option<&str>,
    series_name: Option<&str>,
    series_index: Option<f32>,
    publisher: Option<&str>,
    isbn: Option<&str>,
    asin: Option<&str>,
    abridged: bool,
    total_chapters: i32,
    default_playback_rate: f32,
) -> Result<()> {
    sqlx::query(
        r#"
        INSERT INTO audiobook_details (
            item_id, author, narrator, series_name, series_index, publisher,
            isbn, asin, abridged, total_chapters, default_playback_rate
        )
        VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)
        ON CONFLICT (item_id) DO UPDATE
        SET author = COALESCE(EXCLUDED.author, audiobook_details.author),
            narrator = COALESCE(EXCLUDED.narrator, audiobook_details.narrator),
            series_name = COALESCE(EXCLUDED.series_name, audiobook_details.series_name),
            series_index = COALESCE(EXCLUDED.series_index, audiobook_details.series_index),
            publisher = COALESCE(EXCLUDED.publisher, audiobook_details.publisher),
            isbn = COALESCE(EXCLUDED.isbn, audiobook_details.isbn),
            asin = COALESCE(EXCLUDED.asin, audiobook_details.asin),
            abridged = EXCLUDED.abridged,
            total_chapters = EXCLUDED.total_chapters,
            default_playback_rate = EXCLUDED.default_playback_rate
        "#,
    )
    .bind(item_id)
    .bind(author)
    .bind(narrator)
    .bind(series_name)
    .bind(series_index)
    .bind(publisher)
    .bind(isbn)
    .bind(asin)
    .bind(abridged)
    .bind(total_chapters)
    .bind(default_playback_rate)
    .execute(pool)
    .await
    .map_err(|e| PrismError::Database(format!("upsert_audiobook_details failed: {e}")))?;
    Ok(())
}

pub async fn get_audiobook_details(
    pool: &PgPool,
    item_id: Uuid,
) -> Result<Option<AudiobookDetailsRow>> {
    sqlx::query_as::<_, AudiobookDetailsRow>(
        r#"
        SELECT item_id, author, narrator, series_name, series_index, publisher,
               isbn, asin, abridged, total_chapters, default_playback_rate
        FROM audiobook_details
        WHERE item_id = $1
        "#,
    )
    .bind(item_id)
    .fetch_optional(pool)
    .await
    .map_err(|e| PrismError::Database(format!("get_audiobook_details failed: {e}")))
}

pub async fn replace_media_chapters(
    pool: &PgPool,
    item_id: Uuid,
    chapters: &[ChapterInput],
) -> Result<Vec<MediaChapterRow>> {
    let mut tx = pool
        .begin()
        .await
        .map_err(|e| PrismError::Database(format!("begin tx failed: {e}")))?;
    sqlx::query("DELETE FROM media_chapters WHERE item_id = $1")
        .bind(item_id)
        .execute(&mut *tx)
        .await
        .map_err(|e| PrismError::Database(format!("delete chapters failed: {e}")))?;

    let mut out = Vec::with_capacity(chapters.len());
    for ch in chapters {
        let id = prism_core::new_id();
        let row = sqlx::query_as::<_, MediaChapterRow>(
            r#"
            INSERT INTO media_chapters (id, item_id, media_file_id, chapter_index, title, start_ms, end_ms, file_offset_ms)
            VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
            RETURNING id, item_id, media_file_id, chapter_index, title, start_ms, end_ms, file_offset_ms
            "#,
        )
        .bind(id)
        .bind(item_id)
        .bind(ch.media_file_id)
        .bind(ch.chapter_index)
        .bind(&ch.title)
        .bind(ch.start_ms)
        .bind(ch.end_ms)
        .bind(ch.file_offset_ms)
        .fetch_one(&mut *tx)
        .await
        .map_err(|e| PrismError::Database(format!("insert chapter failed: {e}")))?;
        out.push(row);
    }

    tx.commit()
        .await
        .map_err(|e| PrismError::Database(format!("commit chapters tx failed: {e}")))?;
    Ok(out)
}

pub async fn list_media_chapters(pool: &PgPool, item_id: Uuid) -> Result<Vec<MediaChapterRow>> {
    sqlx::query_as::<_, MediaChapterRow>(
        r#"
        SELECT id, item_id, media_file_id, chapter_index, title, start_ms, end_ms, file_offset_ms
        FROM media_chapters
        WHERE item_id = $1
        ORDER BY chapter_index ASC
        "#,
    )
    .bind(item_id)
    .fetch_all(pool)
    .await
    .map_err(|e| PrismError::Database(format!("list_media_chapters failed: {e}")))
}

pub async fn upsert_podcast_show_details(
    pool: &PgPool,
    item_id: Uuid,
    author: Option<&str>,
    category: Option<&str>,
    is_video_podcast: bool,
    language: Option<&str>,
) -> Result<()> {
    sqlx::query(
        r#"
        INSERT INTO podcast_show_details (item_id, author, category, is_video_podcast, language)
        VALUES ($1, $2, $3, $4, $5)
        ON CONFLICT (item_id) DO UPDATE
        SET author = COALESCE(EXCLUDED.author, podcast_show_details.author),
            category = COALESCE(EXCLUDED.category, podcast_show_details.category),
            is_video_podcast = EXCLUDED.is_video_podcast,
            language = COALESCE(EXCLUDED.language, podcast_show_details.language)
        "#,
    )
    .bind(item_id)
    .bind(author)
    .bind(category)
    .bind(is_video_podcast)
    .bind(language)
    .execute(pool)
    .await
    .map_err(|e| PrismError::Database(format!("upsert_podcast_show_details failed: {e}")))?;
    Ok(())
}

pub async fn get_podcast_show_details(
    pool: &PgPool,
    item_id: Uuid,
) -> Result<Option<PodcastShowDetailsRow>> {
    sqlx::query_as::<_, PodcastShowDetailsRow>(
        r#"
        SELECT item_id, author, category, is_video_podcast, language
        FROM podcast_show_details
        WHERE item_id = $1
        "#,
    )
    .bind(item_id)
    .fetch_optional(pool)
    .await
    .map_err(|e| PrismError::Database(format!("get_podcast_show_details failed: {e}")))
}

#[allow(clippy::too_many_arguments)]
pub async fn upsert_podcast_episode_details(
    pool: &PgPool,
    item_id: Uuid,
    show_name: Option<&str>,
    episode_number: Option<i32>,
    season_number: Option<i32>,
    published_at: Option<&str>,
    is_video: bool,
    show_notes: Option<&str>,
) -> Result<()> {
    sqlx::query(
        r#"
        INSERT INTO podcast_episode_details (item_id, show_name, episode_number, season_number, published_at, is_video, show_notes)
        VALUES ($1, $2, $3, $4, $5, $6, $7)
        ON CONFLICT (item_id) DO UPDATE
        SET show_name = COALESCE(EXCLUDED.show_name, podcast_episode_details.show_name),
            episode_number = COALESCE(EXCLUDED.episode_number, podcast_episode_details.episode_number),
            season_number = COALESCE(EXCLUDED.season_number, podcast_episode_details.season_number),
            published_at = COALESCE(EXCLUDED.published_at, podcast_episode_details.published_at),
            is_video = EXCLUDED.is_video,
            show_notes = COALESCE(EXCLUDED.show_notes, podcast_episode_details.show_notes)
        "#,
    )
    .bind(item_id)
    .bind(show_name)
    .bind(episode_number)
    .bind(season_number)
    .bind(published_at)
    .bind(is_video)
    .bind(show_notes)
    .execute(pool)
    .await
    .map_err(|e| PrismError::Database(format!("upsert_podcast_episode_details failed: {e}")))?;
    Ok(())
}

pub async fn get_podcast_episode_details(
    pool: &PgPool,
    item_id: Uuid,
) -> Result<Option<PodcastEpisodeDetailsRow>> {
    sqlx::query_as::<_, PodcastEpisodeDetailsRow>(
        r#"
        SELECT item_id, show_name, episode_number, season_number, published_at, is_video, show_notes
        FROM podcast_episode_details
        WHERE item_id = $1
        "#,
    )
    .bind(item_id)
    .fetch_optional(pool)
    .await
    .map_err(|e| PrismError::Database(format!("get_podcast_episode_details failed: {e}")))
}

/// A comic's archive format, reading direction and pages (`[{name, double_page}]`).
#[derive(Debug, Clone, FromRow)]
pub struct ComicDetailsRow {
    pub format: String,
    pub archive_format: Option<String>,
    pub reading_direction: Option<String>,
    pub comic_pages: Option<serde_json::Value>,
}

pub async fn set_comic_details(
    pool: &PgPool,
    item_id: Uuid,
    archive_format: &str,
    reading_direction: &str,
    pages: &serde_json::Value,
) -> Result<()> {
    sqlx::query(
        "UPDATE ebook_details SET archive_format = $2, reading_direction = $3, comic_pages = $4 \
         WHERE item_id = $1",
    )
    .bind(item_id)
    .bind(archive_format)
    .bind(reading_direction)
    .bind(pages)
    .execute(pool)
    .await
    .map_err(|e| PrismError::Database(format!("set comic details failed: {e}")))?;
    Ok(())
}

pub async fn get_comic_details(pool: &PgPool, item_id: Uuid) -> Result<Option<ComicDetailsRow>> {
    sqlx::query_as::<_, ComicDetailsRow>(
        "SELECT format, archive_format, reading_direction, comic_pages FROM ebook_details \
         WHERE item_id = $1",
    )
    .bind(item_id)
    .fetch_optional(pool)
    .await
    .map_err(|e| PrismError::Database(format!("get comic details failed: {e}")))
}

#[allow(clippy::too_many_arguments)]
pub async fn upsert_ebook_details(
    pool: &PgPool,
    item_id: Uuid,
    format: &str,
    author: Option<&str>,
    series_name: Option<&str>,
    series_index: Option<f32>,
    publisher: Option<&str>,
    isbn: Option<&str>,
    language: Option<&str>,
    page_count: Option<i32>,
    spine_count: Option<i32>,
    has_drm: bool,
    toc: &serde_json::Value,
) -> Result<()> {
    sqlx::query(
        r#"
        INSERT INTO ebook_details (
            item_id, format, author, series_name, series_index, publisher,
            isbn, language, page_count, spine_count, has_drm, toc
        )
        VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12)
        ON CONFLICT (item_id) DO UPDATE
        SET format = EXCLUDED.format,
            author = COALESCE(EXCLUDED.author, ebook_details.author),
            series_name = COALESCE(EXCLUDED.series_name, ebook_details.series_name),
            series_index = COALESCE(EXCLUDED.series_index, ebook_details.series_index),
            publisher = COALESCE(EXCLUDED.publisher, ebook_details.publisher),
            isbn = COALESCE(EXCLUDED.isbn, ebook_details.isbn),
            language = COALESCE(EXCLUDED.language, ebook_details.language),
            page_count = COALESCE(EXCLUDED.page_count, ebook_details.page_count),
            spine_count = COALESCE(EXCLUDED.spine_count, ebook_details.spine_count),
            has_drm = EXCLUDED.has_drm,
            -- An identification carries no TOC (`[]`); keep the one read from the file.
            toc = CASE WHEN EXCLUDED.toc = '[]'::jsonb THEN ebook_details.toc ELSE EXCLUDED.toc END
        "#,
    )
    .bind(item_id)
    .bind(format)
    .bind(author)
    .bind(series_name)
    .bind(series_index)
    .bind(publisher)
    .bind(isbn)
    .bind(language)
    .bind(page_count)
    .bind(spine_count)
    .bind(has_drm)
    .bind(toc)
    .execute(pool)
    .await
    .map_err(|e| PrismError::Database(format!("upsert_ebook_details failed: {e}")))?;
    Ok(())
}

pub async fn get_ebook_details(pool: &PgPool, item_id: Uuid) -> Result<Option<EbookDetailsRow>> {
    sqlx::query_as::<_, EbookDetailsRow>(
        r#"
        SELECT item_id, format, author, series_name, series_index, publisher,
               isbn, language, page_count, spine_count, has_drm, toc
        FROM ebook_details
        WHERE item_id = $1
        "#,
    )
    .bind(item_id)
    .fetch_optional(pool)
    .await
    .map_err(|e| PrismError::Database(format!("get_ebook_details failed: {e}")))
}

/// The fields a summary card shows beyond `media_items`, for many items in one query. `kind` is
/// the detail table the row came from: `album`, `track`, `audiobook`, `podcast_episode`, `ebook`,
/// `season` or `episode`.
#[derive(Debug, Clone, FromRow)]
pub struct SummaryDetailsRow {
    pub item_id: Uuid,
    pub kind: String,
    pub artist: Option<String>,
    pub artist_fallback: Option<String>,
    pub subtitle: Option<String>,
    pub season_number: Option<i32>,
    pub episode_number: Option<i32>,
    pub is_video: Option<bool>,
    pub ebook_format: Option<String>,
    pub has_drm: Option<bool>,
}

/// Summary fields for every listed item that has one of those detail rows. Items without one
/// (movies, shows) are simply absent.
pub async fn list_summary_details(
    pool: &PgPool,
    item_ids: &[Uuid],
) -> Result<Vec<SummaryDetailsRow>> {
    if item_ids.is_empty() {
        return Ok(Vec::new());
    }
    sqlx::query_as::<_, SummaryDetailsRow>(
        r#"
        SELECT item_id, 'album' AS kind, artist_name AS artist, NULL::text AS artist_fallback,
               NULL::text AS subtitle, NULL::int AS season_number, NULL::int AS episode_number,
               NULL::bool AS is_video, NULL::text AS ebook_format, NULL::bool AS has_drm
        FROM music_album_details WHERE item_id = ANY($1)
        UNION ALL
        SELECT item_id, 'track', artist_name, album_artist, album_name, disc_number, track_number,
               NULL, NULL, NULL
        FROM music_track_details WHERE item_id = ANY($1)
        UNION ALL
        SELECT item_id, 'audiobook', author, NULL, narrator, NULL, NULL, NULL, NULL, NULL
        FROM audiobook_details WHERE item_id = ANY($1)
        UNION ALL
        SELECT item_id, 'podcast_episode', show_name, NULL, NULL, season_number, episode_number,
               is_video, NULL, NULL
        FROM podcast_episode_details WHERE item_id = ANY($1)
        UNION ALL
        SELECT item_id, 'ebook', author, NULL, series_name, NULL, NULL, NULL, format, has_drm
        FROM ebook_details WHERE item_id = ANY($1)
        UNION ALL
        SELECT item_id, 'season', NULL, NULL, NULL, season_number, NULL, NULL, NULL, NULL
        FROM season_details WHERE item_id = ANY($1)
        UNION ALL
        SELECT item_id, 'episode', NULL, NULL, NULL, season_number, episode_number, NULL, NULL, NULL
        FROM episode_details WHERE item_id = ANY($1)
        "#,
    )
    .bind(item_ids)
    .fetch_all(pool)
    .await
    .map_err(|e| PrismError::Database(format!("list_summary_details failed: {e}")))
}
