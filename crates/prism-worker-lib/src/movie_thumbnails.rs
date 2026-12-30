//! Prepare Movies grid artwork from the worker's poster cache, independently of browsing.
//! The original poster remains the detail image and the fallback for any cache miss.

use std::collections::HashMap;
use std::io::Write;
use std::path::Path;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant, UNIX_EPOCH};

use prism_core::ArtifactKind;
use prism_db::repos::catalog;
use tokio::sync::watch;
use tracing::warn;
use uuid::Uuid;

use crate::identifier::movie_artwork::{read_image_file, render_jpeg};
use crate::ingest::artwork::sniff_image;
use crate::state::WorkerState;

const RECIPE: i16 = 2;
const BATCH: i64 = 32;

/// The caller supplies only posters from its authorized, filtered page.
pub(crate) async fn for_page(
    state: &WorkerState,
    poster_ids: &[Uuid],
) -> HashMap<Uuid, (Uuid, Vec<u8>)> {
    if poster_ids.is_empty() {
        return HashMap::new();
    }
    sqlx::query_as::<_, (Uuid, Uuid, Vec<u8>)>(
        "SELECT d.poster_id, d.thumbnail_id, d.preview_jpeg
         FROM movie_thumbnails d
         JOIN content_artifacts p ON p.id = d.poster_id AND p.artifact_kind IN ('poster', 'picture')
           AND p.mime_type = 'image/jpeg' AND p.cache_path = d.source_path AND p.size_bytes = d.source_size
         JOIN content_artifacts t ON t.id = d.thumbnail_id AND t.artifact_kind = 'thumb'
           AND t.mime_type = 'image/jpeg'
         WHERE d.poster_id = ANY($1) AND d.recipe = $2",
    )
    .bind(poster_ids)
    .bind(RECIPE)
    .fetch_all(state.db.pool())
    .await
    .inspect_err(|error| warn!(%error, "couldn't look up movie thumbnails"))
    .unwrap_or_default()
    .into_iter()
    .map(|(poster, thumbnail, preview)| (poster, (thumbnail, preview)))
    .collect()
}

pub(crate) async fn run(state: WorkerState, mut shutdown: watch::Receiver<bool>) {
    let work = async {
        let mut verified: Option<Instant> = None;
        let mut unused = Vec::new();
        loop {
            if !state.jobs_paused.load(Ordering::Relaxed) {
                // Frequent passes only look for new assignments and due retries in SQL.
                // Check file metadata on restart and occasionally for in-place changes.
                let verify = verified.is_none_or(|at| at.elapsed() >= Duration::from_secs(900));
                match sweep(&state, verify).await {
                    Ok(()) if verify && !state.jobs_paused.load(Ordering::Relaxed) => {
                        if let Err(error) = prune(&state, &mut unused).await {
                            warn!(%error, "couldn't retire obsolete movie thumbnails");
                        }
                        verified = Some(Instant::now());
                    }
                    Ok(()) => {}
                    Err(error) => warn!(%error, "couldn't update movie thumbnails"),
                }
            }
            tokio::time::sleep(Duration::from_secs(60)).await;
        }
    };
    tokio::select! {
        _ = crate::worker_loop::wait_for_shutdown(&mut shutdown) => {}
        _ = work => {}
    }
}

#[derive(sqlx::FromRow)]
struct Poster {
    id: Uuid,
    cache_path: String,
    size_bytes: i64,
    source_mtime_ns: Option<i64>,
    thumb_path: Option<String>,
    thumb_size: Option<i64>,
}

async fn sweep(state: &WorkerState, verify: bool) -> sqlx::Result<()> {
    let mut after = None;
    loop {
        let posters = sqlx::query_as::<_, Poster>(
            "SELECT p.id, p.cache_path, p.size_bytes, d.source_mtime_ns,
                    t.cache_path AS thumb_path, t.size_bytes AS thumb_size
             FROM (SELECT DISTINCT poster_artifact_id FROM media_items
                   WHERE item_kind = 'movie' AND poster_artifact_id IS NOT NULL
                     AND ($1::uuid IS NULL OR poster_artifact_id > $1)) m
             JOIN content_artifacts p ON p.id = m.poster_artifact_id
             LEFT JOIN movie_thumbnails d ON d.poster_id = p.id AND d.recipe = $2
               AND d.source_path = p.cache_path AND d.source_size = p.size_bytes
             LEFT JOIN content_artifacts t ON t.id = d.thumbnail_id AND t.artifact_kind = 'thumb'
               AND t.mime_type = 'image/jpeg'
             WHERE p.artifact_kind IN ('poster', 'picture') AND p.mime_type = 'image/jpeg'
               AND (d.poster_id IS NULL OR d.retry_after <= now()
                    OR ($3 AND d.thumbnail_id IS NOT NULL))
             ORDER BY p.id LIMIT $4",
        )
        .bind(after)
        .bind(RECIPE)
        .bind(verify)
        .bind(BATCH)
        .fetch_all(state.db.pool())
        .await?;
        for poster in &posters {
            if state.jobs_paused.load(Ordering::Relaxed) {
                return Ok(());
            }
            after = Some(poster.id);
            refresh(state, poster).await?;
        }
        if posters.len() < BATCH as usize {
            return Ok(());
        }
    }
}

async fn refresh(state: &WorkerState, poster: &Poster) -> sqlx::Result<()> {
    let path = Path::new(&poster.cache_path);
    let artwork = state.artifacts_dir.join("artwork");
    // Sidecars, provider art and user-uploaded pictures all live directly in artwork/.
    let in_cache = path.parent() == Some(&artwork);
    let mtime = if in_cache {
        tokio::fs::symlink_metadata(path)
            .await
            .ok()
            .filter(|meta| meta.is_file())
            .and_then(|meta| meta.modified().ok())
            .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
            .and_then(|d| i64::try_from(d.as_nanos()).ok())
    } else {
        None
    };
    if let (Some(modified), Some(thumb)) = (mtime, &poster.thumb_path) {
        if Some(modified) == poster.source_mtime_ns
            && tokio::fs::symlink_metadata(thumb)
                .await
                .is_ok_and(|meta| meta.is_file() && Some(meta.len() as i64) == poster.thumb_size)
        {
            return Ok(());
        }
    }

    let result = if in_cache {
        tokio::time::timeout(Duration::from_secs(10), generate(state, path))
            .await
            .ok()
            .flatten()
    } else {
        None
    };
    if result.is_none() {
        tracing::debug!(poster = %poster.id, "movie thumbnail unavailable, retrying in six hours");
    }
    let (id, preview) = result.unzip();
    // A replacement or deletion during rendering wins. Bad inputs stay out of the
    // next sweep, even if the worker restarts.
    sqlx::query(
        "INSERT INTO movie_thumbnails
           (poster_id, recipe, source_path, source_size, source_mtime_ns, thumbnail_id, preview_jpeg, retry_after)
         SELECT id, $2, cache_path, size_bytes, $5, $6, $7,
                CASE WHEN $6::uuid IS NULL THEN now() + interval '6 hours' END
         FROM content_artifacts WHERE id = $1 AND cache_path = $3 AND size_bytes = $4
           AND artifact_kind IN ('poster', 'picture') AND mime_type = 'image/jpeg'
         ON CONFLICT (poster_id) DO UPDATE SET
           recipe = excluded.recipe, source_path = excluded.source_path, source_size = excluded.source_size,
           source_mtime_ns = excluded.source_mtime_ns, thumbnail_id = excluded.thumbnail_id,
           preview_jpeg = excluded.preview_jpeg, retry_after = excluded.retry_after",
    )
    .bind(poster.id)
    .bind(RECIPE)
    .bind(&poster.cache_path)
    .bind(poster.size_bytes)
    .bind(mtime)
    .bind(id)
    .bind(preview)
    .execute(state.db.pool())
    .await?;
    Ok(())
}

async fn generate(state: &WorkerState, path: &Path) -> Option<(Uuid, Vec<u8>)> {
    let path = path.to_owned();
    let bytes = tokio::task::spawn_blocking(move || read_image_file(&path))
        .await
        .ok()??;
    // Provider MIME can be wrong. Keep animation and transparency on the original URL.
    if sniff_image(&bytes) != Some("image/jpeg") {
        return None;
    }
    let jpeg = render_jpeg(&bytes, 360, 540, 4).await?;
    let preview = render_jpeg(&jpeg, 12, 18, 8).await?;
    if preview.len() >= 1024 {
        return None;
    }

    // A new image gets its own immutable URL. Always replace atomically, including
    // repairs where the database still has an artifact but its file disappeared.
    let fingerprint = format!("movie-grid-v{RECIPE}-{}", blake3::hash(&jpeg).to_hex());
    let dir = state.artifacts_dir.join("artwork");
    let dest = dir.join(format!("{fingerprint}.jpg"));
    let size = jpeg.len() as i64;
    let path = dest.to_string_lossy().into_owned();
    tokio::task::spawn_blocking(move || -> std::io::Result<()> {
        let mut file = tempfile::NamedTempFile::new_in(dir)?;
        file.write_all(&jpeg)?;
        file.persist(dest)?;
        Ok(())
    })
    .await
    .ok()?
    .inspect_err(|error| warn!(%error, "couldn't write movie thumbnail"))
    .ok()?;
    let row = catalog::upsert_content_artifact(
        state.db.pool(),
        &fingerprint,
        ArtifactKind::Thumb,
        "image/jpeg",
        None,
        None,
        &path,
        size,
    )
    .await
    .inspect_err(|error| warn!(%error, "couldn't store movie thumbnail"))
    .ok()?;
    Some((row.id, preview))
}

// Artifact foreign keys use ON DELETE SET NULL or CASCADE. A grid image may since
// have been selected as another item's artwork, a playlist cover, an avatar, etc.
const UNUSED_GRID: &str = "
    t.artifact_kind = 'thumb' AND t.mime_type = 'image/jpeg'
    AND t.content_fingerprint ~ '^movie-grid-v[1-9][0-9]*-[0-9a-f]{64}$'
    AND t.cache_path = $1 || t.content_fingerprint || '.jpg'
    AND NOT EXISTS (SELECT FROM movie_thumbnails WHERE thumbnail_id = t.id)
    AND NOT EXISTS (SELECT FROM movie_thumbnails WHERE poster_id = t.id)
    AND NOT EXISTS (SELECT FROM content_artifacts a WHERE a.id <> t.id AND a.cache_path = t.cache_path)
    AND NOT EXISTS (SELECT FROM media_items WHERE t.id IN (poster_artifact_id, backdrop_artifact_id,
                       trickplay_sprite_artifact_id, trickplay_vtt_artifact_id))
    AND NOT EXISTS (SELECT FROM collections WHERE t.id IN (image_artifact_id, poster_artifact_id, backdrop_artifact_id))
    AND NOT EXISTS (SELECT FROM libraries WHERE image_artifact_id = t.id)
    AND NOT EXISTS (SELECT FROM people WHERE avatar_artifact_id = t.id)
    AND NOT EXISTS (SELECT FROM users WHERE avatar_artifact_id = t.id)
    AND NOT EXISTS (SELECT FROM playlists WHERE cover_artifact_id = t.id)";

/// Drop at most one batch of obsolete mappings. Only retire a grid JPEG if it
/// remains unused across two verification passes (15 minutes, longer on restart).
async fn prune(state: &WorkerState, previous: &mut Vec<Uuid>) -> sqlx::Result<()> {
    let pool = state.db.pool();
    sqlx::query(
        "DELETE FROM movie_thumbnails WHERE poster_id IN (
             SELECT d.poster_id FROM movie_thumbnails d
             WHERE NOT EXISTS (
                 SELECT FROM media_items m JOIN content_artifacts p ON p.id = m.poster_artifact_id
                 WHERE m.item_kind = 'movie' AND p.id = d.poster_id
                   AND p.artifact_kind IN ('poster', 'picture') AND p.mime_type = 'image/jpeg'
             ) LIMIT $1
         )",
    )
    .bind(BATCH)
    .execute(pool)
    .await?;

    let dir = state.artifacts_dir.join("artwork");
    if !tokio::fs::symlink_metadata(&dir)
        .await
        .is_ok_and(|m| m.is_dir())
    {
        return Ok(());
    }
    let prefix = dir.join("");
    let mut tx = pool.begin().await?;
    let candidates = sqlx::query_as::<_, (Uuid, String)>(&format!(
        "SELECT t.id, t.content_fingerprint FROM content_artifacts t WHERE {UNUSED_GRID}
         ORDER BY t.id LIMIT $2 FOR UPDATE OF t SKIP LOCKED"
    ))
    .bind(prefix.to_string_lossy().as_ref())
    .bind(BATCH)
    .fetch_all(&mut *tx)
    .await?;

    let mut due = Vec::new();
    for (id, fingerprint) in &candidates {
        if previous.contains(id) {
            let path = dir.join(format!("{fingerprint}.jpg"));
            let digest = fingerprint.rsplit('-').next().unwrap().to_owned();
            let owned =
                tokio::task::spawn_blocking(move || match std::fs::symlink_metadata(&path) {
                    Err(e) => e.kind() == std::io::ErrorKind::NotFound,
                    Ok(_) => read_image_file(&path)
                        .is_some_and(|bytes| blake3::hash(&bytes).to_hex().as_str() == digest),
                })
                .await
                .unwrap_or(false);
            if owned {
                due.push(*id);
            }
        }
    }
    if !due.is_empty() {
        // Check again with a fresh snapshot after taking the row locks. New
        // foreign-key references cannot pass their key-share lock until commit.
        let files = sqlx::query_scalar::<_, String>(&format!(
            "DELETE FROM content_artifacts t WHERE t.id = ANY($2) AND {UNUSED_GRID}
             RETURNING t.content_fingerprint"
        ))
        .bind(prefix.to_string_lossy().as_ref())
        .bind(&due)
        .fetch_all(&mut *tx)
        .await?;
        for fingerprint in files {
            if let Err(error) = tokio::fs::remove_file(dir.join(format!("{fingerprint}.jpg"))).await
            {
                if error.kind() != std::io::ErrorKind::NotFound {
                    return Err(error.into());
                }
            }
        }
    }
    tx.commit().await?;
    *previous = candidates.into_iter().map(|(id, _)| id).collect();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ingest::artwork::cache_inline_artwork;
    use prism_core::WorkerRuntimeConfig;
    use std::fs;

    fn poster(width: u16, height: u16) -> Vec<u8> {
        let output = prism_core::media_tools::ffmpeg()
            .unwrap()
            .args(["-v", "error", "-nostdin", "-f", "lavfi", "-i"])
            .arg(format!("testsrc2=s={width}x{height}"))
            .args([
                "-frames:v",
                "1",
                "-c:v",
                "mjpeg",
                "-f",
                "image2pipe",
                "pipe:1",
            ])
            .output()
            .unwrap();
        assert!(output.status.success());
        output.stdout
    }

    fn dimensions(jpeg: &[u8]) -> (u16, u16) {
        assert!(jpeg.starts_with(&[0xff, 0xd8]) && jpeg.ends_with(&[0xff, 0xd9]));
        let h = jpeg
            .windows(9)
            .find(|h| h.starts_with(&[0xff, 0xc0]))
            .unwrap();
        (
            u16::from_be_bytes([h[7], h[8]]),
            u16::from_be_bytes([h[5], h[6]]),
        )
    }

    async fn artifact(state: &WorkerState, id: Uuid) -> catalog::ContentArtifactRow {
        catalog::get_content_artifact(state.db.pool(), id)
            .await
            .unwrap()
            .unwrap()
    }

    async fn versions(state: &WorkerState) -> Vec<(Uuid, String)> {
        sqlx::query_as("SELECT poster_id, xmin::text FROM movie_thumbnails ORDER BY poster_id")
            .fetch_all(state.db.pool())
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn cached_movies_survive_restart_and_follow_new_assignments() {
        let data = tempfile::tempdir().unwrap();
        let config = WorkerRuntimeConfig {
            data_dir: data.path().to_owned(),
            bind_addr: "127.0.0.1:0".parse().unwrap(),
            ..Default::default()
        };
        let state = WorkerState::initialize(config.clone(), None).await.unwrap();
        let pool = state.db.pool();
        let library = Uuid::new_v4();
        sqlx::query("INSERT INTO libraries (id, name) VALUES ($1, 'Movies')")
            .bind(library)
            .execute(pool)
            .await
            .unwrap();

        let full = poster(780, 1170);
        let mut ids = Vec::new();
        for (name, kind, bytes) in [
            ("shared", ArtifactKind::Poster, full.as_slice()),
            ("missing", ArtifactKind::Poster, &full),
            ("broken", ArtifactKind::Poster, b"\xff\xd8\xffbroken"),
            ("private", ArtifactKind::Trickplay, &full),
            ("private-vtt", ArtifactKind::TrickplayVtt, &full),
        ] {
            ids.push(
                cache_inline_artwork(&state, name, kind, "image/jpeg", bytes)
                    .await
                    .unwrap(),
            );
        }
        let original = ids[0];
        fs::remove_file(artifact(&state, ids[1]).await.cache_path).unwrap();
        ids.push(original);
        sqlx::query("INSERT INTO media_items
                     (id, library_id, item_kind, title, sort_title, metadata_locked, poster_artifact_id)
                     SELECT gen_random_uuid(), $1, 'movie', 'A', 'A', true, poster FROM unnest($2::uuid[]) poster")
            .bind(library).bind(&ids).execute(pool).await.unwrap();
        assert!(for_page(&state, &ids).await.is_empty());
        assert!(versions(&state).await.is_empty());
        sweep(&state, true).await.unwrap();
        let page = for_page(&state, &ids).await;
        assert_eq!(page.len(), 1);
        let (thumb, preview) = &page[&original];
        assert_ne!(*thumb, original);
        assert_eq!(dimensions(preview), (12, 18));
        assert!(preview.len() < 1024);
        let cached = artifact(&state, *thumb).await;
        assert_eq!(cached.artifact_kind, "thumb");
        assert_eq!(cached.mime_type, "image/jpeg");
        let jpeg = fs::read(&cached.cache_path).unwrap();
        assert_eq!(dimensions(&jpeg), (360, 540));
        assert_eq!(
            fs::read(artifact(&state, original).await.cache_path).unwrap(),
            full
        );
        let first = versions(&state).await;
        assert_eq!(first.len(), 3); // One shared success, two failures, nothing private.
        assert_eq!(for_page(&state, &ids).await, page);
        sweep(&state, false).await.unwrap();
        assert_eq!(versions(&state).await, first);
        state.db.shutdown().await;

        let state = WorkerState::initialize(config.clone(), None).await.unwrap();
        let pool = state.db.pool();
        sweep(&state, true).await.unwrap();
        assert_eq!(for_page(&state, &ids).await, page);
        assert_eq!(versions(&state).await, first);
        fs::remove_file(&cached.cache_path).unwrap();
        sweep(&state, true).await.unwrap();
        assert_eq!(fs::read(&cached.cache_path).unwrap(), jpeg);
        assert_eq!(for_page(&state, &ids).await, page);

        // A different file can occupy the same cache path without a catalog change.
        let source = artifact(&state, original).await;
        fs::write(&source.cache_path, poster(800, 400)).unwrap();
        fs::File::options()
            .write(true)
            .open(&source.cache_path)
            .unwrap()
            .set_modified(UNIX_EPOCH + Duration::from_secs(1_000_000_000))
            .unwrap();
        sweep(&state, true).await.unwrap();
        let replaced = for_page(&state, &[original]).await;
        assert_ne!(replaced[&original].0, *thumb);
        let landscape = artifact(&state, replaced[&original].0).await;
        assert_eq!(
            dimensions(&fs::read(landscape.cache_path).unwrap()),
            (360, 180)
        );

        let upload = cache_inline_artwork(
            &state,
            "upload",
            ArtifactKind::Picture,
            "image/jpeg",
            &poster(64, 48),
        )
        .await
        .unwrap();
        sqlx::query("UPDATE media_items SET poster_artifact_id = $1 WHERE poster_artifact_id = $2")
            .bind(upload)
            .bind(ids[1])
            .execute(pool)
            .await
            .unwrap();
        sweep(&state, false).await.unwrap();
        let only_upload = for_page(&state, &[upload]).await;
        assert_eq!(only_upload.len(), 1);
        let small = artifact(&state, only_upload[&upload].0).await;
        assert_eq!(dimensions(&fs::read(small.cache_path).unwrap()), (64, 48));
        assert_eq!(dimensions(&only_upload[&upload].1), (12, 9));

        // A catalog replacement invalidates the mapping even before the next sweep.
        let wide = artifact(&state, upload).await;
        sqlx::query("UPDATE content_artifacts SET cache_path = $2, size_bytes = $3 WHERE id = $1")
            .bind(original)
            .bind(&wide.cache_path)
            .bind(wide.size_bytes)
            .execute(pool)
            .await
            .unwrap();
        assert!(for_page(&state, &[original]).await.is_empty());
        state.db.shutdown().await;

        // Real worker startup backfills without any list request or source registration.
        let worker = crate::PrismWorkerHandle::start(config, None).await.unwrap();
        tokio::time::timeout(Duration::from_secs(10), async {
            while for_page(&worker.state, &[original]).await.is_empty() {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await
        .unwrap();
        let updated = for_page(&worker.state, &[original]).await;
        assert_eq!(updated[&original], only_upload[&upload]);
        worker.shutdown().await;
    }

    #[tokio::test]
    async fn jpeg_only_and_retire_only_unreferenced_grid_files() {
        use base64::Engine;
        let data = tempfile::tempdir().unwrap();
        let state = WorkerState::initialize(
            WorkerRuntimeConfig {
                data_dir: data.path().to_owned(),
                ..Default::default()
            },
            None,
        )
        .await
        .unwrap();
        let pool = state.db.pool();
        let library = Uuid::new_v4();
        sqlx::query("INSERT INTO libraries (id, name) VALUES ($1, 'Movies')")
            .bind(library)
            .execute(pool)
            .await
            .unwrap();

        let full = poster(780, 1170);
        let png = base64::engine::general_purpose::STANDARD.decode(
            "iVBORw0KGgoAAAANSUhEUgAAAyAAAAAECAAAAABTzgQJAAAAGklEQVR4nO3BMQEAAADCoPVPbQsvoAAAAH4GDIQAATw0qxMAAAAASUVORK5CYII="
        ).unwrap();
        let mut ids = Vec::new();
        for (name, mime, bytes) in [
            ("one", "image/jpeg", full.as_slice()),
            ("two", "image/jpeg", &full),
            ("alpha", "image/png", &png),
            ("animated", "image/gif", b"GIF89a"),
            ("wrong-header", "image/jpeg", &png),
        ] {
            ids.push(
                cache_inline_artwork(&state, name, ArtifactKind::Picture, mime, bytes)
                    .await
                    .unwrap(),
            );
        }
        sqlx::query("INSERT INTO media_items (id, library_id, item_kind, title, sort_title, poster_artifact_id)
                     SELECT gen_random_uuid(), $1, 'movie', 'A', 'A', poster FROM unnest($2::uuid[]) poster")
            .bind(library).bind(&ids).execute(pool).await.unwrap();
        sweep(&state, true).await.unwrap();
        let ready = for_page(&state, &ids).await;
        assert_eq!(ready.len(), 2);
        assert_eq!(ready[&ids[0]], ready[&ids[1]]);
        assert_eq!(versions(&state).await.len(), 3); // Mislabeled PNG backed off, other non-JPEGs skipped.
        let thumb = artifact(&state, ready[&ids[0]].0).await;
        let original = artifact(&state, ids[0]).await;
        let unrelated = cache_inline_artwork(
            &state,
            &format!("movie-grid-v{RECIPE}-{}", blake3::hash(&full).to_hex()),
            ArtifactKind::Thumb,
            "image/jpeg",
            &full,
        )
        .await
        .unwrap();

        // A MIME change must suppress an old mapping immediately. The other poster still uses the grid image.
        sqlx::query("UPDATE content_artifacts SET mime_type = 'image/webp' WHERE id = $1")
            .bind(ids[0])
            .execute(pool)
            .await
            .unwrap();
        assert!(for_page(&state, &ids[..1]).await.is_empty());
        let mut previous = Vec::new();
        prune(&state, &mut previous).await.unwrap();
        assert!(previous.is_empty());
        assert_eq!(versions(&state).await.len(), 2);
        assert_eq!(for_page(&state, &[ids[1]]).await[&ids[1]].0, thumb.id);

        // Replace the final poster. Keep the old file through a grace pass, then
        // protect it indefinitely when the user assigns it directly to a library.
        sqlx::query("UPDATE media_items SET poster_artifact_id = $1 WHERE poster_artifact_id = $2")
            .bind(ids[2])
            .bind(ids[1])
            .execute(pool)
            .await
            .unwrap();
        prune(&state, &mut previous).await.unwrap();
        assert_eq!(previous, [thumb.id]);
        assert!(Path::new(&thumb.cache_path).exists());
        sqlx::query("UPDATE libraries SET image_artifact_id = $1 WHERE id = $2")
            .bind(thumb.id)
            .bind(library)
            .execute(pool)
            .await
            .unwrap();
        prune(&state, &mut previous).await.unwrap();
        assert!(previous.is_empty());
        assert_eq!(artifact(&state, thumb.id).await.id, thumb.id);
        sqlx::query("UPDATE libraries SET image_artifact_id = NULL WHERE id = $1")
            .bind(library)
            .execute(pool)
            .await
            .unwrap();
        prune(&state, &mut previous).await.unwrap();
        prune(&state, &mut previous).await.unwrap();
        assert!(catalog::get_content_artifact(pool, thumb.id)
            .await
            .unwrap()
            .is_none());
        assert!(!Path::new(&thumb.cache_path).exists());
        assert_eq!(fs::read(original.cache_path).unwrap(), full);
        assert_eq!(
            fs::read(artifact(&state, unrelated).await.cache_path).unwrap(),
            full
        );
        state.db.shutdown().await;
    }
}
