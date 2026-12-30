//! Fill empty movie artwork slots from local siblings. Scans already have all the names;
//! a probe may race the scan or follow an upload, so it lists just its own directory.

use std::collections::{hash_map::Entry, HashMap, HashSet};
use std::fs;
use std::io::Read;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use prism_core::{ArtifactKind, DetectedKind, RelPath};
use prism_db::repos::catalog::SourceObjectRow;
use prism_protocol::ServerEvent;
use prism_storage::{LocalFsDriver, ObjectMeta};
use tokio::io::AsyncWriteExt;
use tokio::process::Command;
use tracing::warn;
use uuid::Uuid;

use crate::ingest::artwork::{cache_inline_artwork, sniff_image, MAX_IMAGE_BYTES};
use crate::state::WorkerState;

#[derive(Default)]
struct Siblings {
    media_count: usize,
    stems: HashMap<String, usize>,
    pictures: HashMap<String, Option<String>>,
}

impl Siblings {
    fn add(&mut self, name: &str) {
        match DetectedKind::from_file_name(name) {
            DetectedKind::Video => {
                self.media_count += 1;
                let stem = crate::ingest::file_stem_title(name).to_ascii_lowercase();
                *self.stems.entry(stem).or_default() += 1;
            }
            DetectedKind::Audio | DetectedKind::Ebook => self.media_count += 1,
            DetectedKind::Artwork => {
                // Case collisions on a case-sensitive share must not depend on listing order.
                self.pictures
                    .entry(name.to_ascii_lowercase())
                    .and_modify(|slot| *slot = None)
                    .or_insert_with(|| Some(name.to_owned()));
            }
            _ => {}
        }
    }

    fn candidates(&self, path: &str, kind: ArtifactKind) -> Vec<&str> {
        let (dir, video) = split(path);
        let stem = crate::ingest::file_stem_title(video).to_ascii_lowercase();
        if self.stems.get(&stem) != Some(&1) {
            return vec![];
        }
        let (suffixes, generic): (&[&str], &[&str]) = match kind {
            ArtifactKind::Poster => (&["poster", "cover"], &["poster", "folder", "cover"]),
            ArtifactKind::Backdrop => (&["backdrop", "fanart"], &["backdrop", "fanart"]),
            _ => return vec![],
        };
        let mut candidates = Vec::new();
        let mut look_up = |base: &str| {
            for ext in ["jpg", "jpeg", "png", "webp"] {
                if let Some(Some(name)) = self.pictures.get(&format!("{base}.{ext}")) {
                    candidates.push(name.as_str());
                }
            }
        };
        for suffix in suffixes {
            look_up(&format!("{stem}-{suffix}"));
        }
        if !dir.is_empty() && self.media_count == 1 {
            for name in generic {
                look_up(name);
            }
        }
        candidates
    }
}

fn split(path: &str) -> (&str, &str) {
    path.rsplit_once('/').unwrap_or(("", path))
}

fn is_extra(path: &str) -> bool {
    super::video::in_extras_folder(path)
        || prism_media::parse_video_filename(split(path).1, Some(path)).looks_like_extra
}

async fn siblings(local: &LocalFsDriver, dir: &str) -> Option<Siblings> {
    let local = local.clone();
    let dir = RelPath::parse(dir).ok()?;
    tokio::task::spawn_blocking(move || {
        let path = local.resolve_existing(&dir).ok()?;
        let mut names = Siblings::default();
        for entry in fs::read_dir(path).ok()? {
            let entry = entry.ok()?;
            if entry.file_type().ok()?.is_file() {
                names.add(&entry.file_name().to_string_lossy());
            }
        }
        Some(names)
    })
    .await
    .ok()?
}

#[derive(sqlx::FromRow)]
struct MovieFile {
    source_object_id: Uuid,
    storage_key: String,
    poster_items: Vec<Uuid>,
    backdrop_items: Vec<Uuid>,
}

async fn missing_artwork(
    state: &WorkerState,
    videos: &[SourceObjectRow],
) -> sqlx::Result<Vec<MovieFile>> {
    // One lookup per scan. Read each missing slot once even when libraries share a source.
    let ids: Vec<_> = videos.iter().map(|video| video.id).collect();
    sqlx::query_as::<_, MovieFile>(
        "SELECT f.source_object_id, f.storage_key,
                COALESCE(array_agg(i.id) FILTER (WHERE i.poster_artifact_id IS NULL), '{}') AS poster_items,
                COALESCE(array_agg(i.id) FILTER (WHERE i.backdrop_artifact_id IS NULL), '{}') AS backdrop_items
         FROM attached_media_files f JOIN media_items i ON i.id = f.item_id
         WHERE f.source_object_id = ANY($1) AND f.role IN ('primary', 'version')
           AND i.item_kind = 'movie' AND i.identification_state = 'matched' AND NOT i.metadata_locked
           AND (i.poster_artifact_id IS NULL OR i.backdrop_artifact_id IS NULL)
         GROUP BY f.source_object_id, f.storage_key
         ORDER BY bool_or(f.role = 'primary') DESC, f.storage_key",
    )
    .bind(ids)
    .fetch_all(state.db.pool())
    .await
}

pub(crate) async fn attach(
    state: &WorkerState,
    local: &LocalFsDriver,
    videos: &[SourceObjectRow],
    listing: Option<&[ObjectMeta]>,
) {
    if videos.is_empty() {
        return;
    }
    let movies = match missing_artwork(state, videos).await {
        Ok(movies) if movies.is_empty() => return,
        Ok(movies) => movies,
        Err(error) => {
            warn!(%error, "couldn't check for missing movie artwork");
            return;
        }
    };
    let mut folders = HashMap::new();
    if let Some(objects) = listing {
        for movie in &movies {
            folders
                .entry(split(&movie.storage_key).0)
                .or_insert_with(Siblings::default);
        }
        for object in objects {
            let (dir, name) = split(object.relative_path.as_str());
            if let Some(names) = folders.get_mut(dir) {
                names.add(name);
            }
        }
    }
    // The primary gets first choice. Only read a version's image if an item still needs it.
    let mut filled = HashSet::new();
    for movie in &movies {
        let path = &movie.storage_key;
        let poster = movie
            .poster_items
            .iter()
            .any(|id| !filled.contains(&(*id, ArtifactKind::Poster)));
        let backdrop = movie
            .backdrop_items
            .iter()
            .any(|id| !filled.contains(&(*id, ArtifactKind::Backdrop)));
        if (!poster && !backdrop) || is_extra(path) {
            continue;
        }
        let dir = split(path).0;
        let folder = match folders.entry(dir) {
            Entry::Occupied(entry) => entry.into_mut(),
            Entry::Vacant(entry) => {
                let Some(found) = siblings(local, dir).await else {
                    continue;
                };
                entry.insert(found)
            }
        };
        let (poster, backdrop) = tokio::join!(
            load(state, local, folder, path, ArtifactKind::Poster, poster),
            load(state, local, folder, path, ArtifactKind::Backdrop, backdrop),
        );
        if poster.is_none() && backdrop.is_none() {
            continue;
        }

        // Recheck attachment and curation after I/O. A concurrent edit always wins.
        let changed = sqlx::query_as::<_, (Uuid, Uuid, String)>(
            "UPDATE media_items i SET poster_artifact_id = COALESCE(i.poster_artifact_id, $3),
                 backdrop_artifact_id = COALESCE(i.backdrop_artifact_id, $4), updated_at = NOW()
             FROM attached_media_files f
             WHERE f.item_id = i.id AND f.source_object_id = $1 AND f.storage_key = $2
               AND f.role IN ('primary', 'version') AND i.item_kind = 'movie'
               AND i.identification_state = 'matched' AND NOT i.metadata_locked
               AND ((i.poster_artifact_id IS NULL AND $3::uuid IS NOT NULL)
                 OR (i.backdrop_artifact_id IS NULL AND $4::uuid IS NOT NULL))
             RETURNING i.id, i.library_id, i.title",
        )
        .bind(movie.source_object_id)
        .bind(path)
        .bind(poster)
        .bind(backdrop)
        .fetch_all(state.db.pool())
        .await;
        match changed {
            Ok(items) => {
                for (item_id, library_id, title) in items {
                    if poster.is_some() {
                        filled.insert((item_id, ArtifactKind::Poster));
                    }
                    if backdrop.is_some() {
                        filled.insert((item_id, ArtifactKind::Backdrop));
                    }
                    state.emit(ServerEvent::ItemIdentified {
                        item_id,
                        library_id,
                        title,
                    });
                }
            }
            Err(error) => warn!(%error, "couldn't attach local movie artwork"),
        }
    }
}

async fn load(
    state: &WorkerState,
    local: &LocalFsDriver,
    folder: &Siblings,
    path: &str,
    kind: ArtifactKind,
    missing: bool,
) -> Option<Uuid> {
    if !missing {
        return None;
    }
    let dir = RelPath::parse(split(path).0).ok()?;
    for name in folder.candidates(path, kind) {
        let key = dir.join(&RelPath::parse(name).ok()?);
        if let Some(artifact) = cache_sidecar(state, local, key, kind).await {
            return Some(artifact);
        }
    }
    None
}

async fn cache_sidecar(
    state: &WorkerState,
    local: &LocalFsDriver,
    key: RelPath,
    kind: ArtifactKind,
) -> Option<Uuid> {
    crate::activity::step(Some("Reading local movie artwork"));
    let local = local.clone();
    let jpeg = tokio::time::timeout(Duration::from_secs(10), async move {
        let bytes = tokio::task::spawn_blocking(move || read_picture(&local, &key))
            .await
            .ok()??;
        render(&bytes, kind).await
    })
    .await
    .ok()??;
    let fingerprint = format!("movie-art:{}", blake3::hash(&jpeg).to_hex());
    cache_inline_artwork(state, &fingerprint, kind, "image/jpeg", &jpeg)
        .await
        .inspect_err(|error| warn!(%error, "couldn't cache local movie artwork"))
        .ok()
}

fn read_picture(local: &LocalFsDriver, key: &RelPath) -> Option<Vec<u8>> {
    let path = local.resolve_existing(key).ok()?;
    if path != key.to_path_buf(local.root()) {
        return None;
    }
    read_image_file(&path)
}

pub(crate) fn read_image_file(path: &Path) -> Option<Vec<u8>> {
    let meta = fs::symlink_metadata(path).ok()?;
    if !meta.is_file() || !(1..=MAX_IMAGE_BYTES as u64).contains(&meta.len()) {
        return None;
    }
    if crate::cloud_files::is_cloud_only(path) {
        return None;
    }
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    fs::File::open(path)
        .ok()?
        .take(MAX_IMAGE_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() <= MAX_IMAGE_BYTES).then_some(bytes)
}

async fn render(bytes: &[u8], kind: ArtifactKind) -> Option<Vec<u8>> {
    let (width, height) = match kind {
        ArtifactKind::Poster => (780, 1170),
        ArtifactKind::Backdrop => (1920, 1080),
        _ => return None,
    };
    render_jpeg(bytes, width, height, 3).await
}

// Force an image demuxer and pipe the bytes. FFmpeg never sees a media path or a playlist.
// Decode just one bounded frame; only the resized JPEG goes into the artifact store.
pub(crate) async fn render_jpeg(
    bytes: &[u8],
    width: u16,
    height: u16,
    quality: u8,
) -> Option<Vec<u8>> {
    let format = match sniff_image(bytes)? {
        "image/jpeg" => "jpeg_pipe",
        "image/png" => "png_pipe",
        "image/webp" => "webp_pipe",
        "image/gif" => "gif_pipe",
        _ => return None,
    };
    let scale =
        format!("scale='min({width},iw)':'min({height},ih)':force_original_aspect_ratio=decrease");
    let mut child = Command::from(prism_core::media_tools::ffmpeg().ok()?)
        .args(["-nostdin", "-v", "error", "-xerror"])
        .args(["-max_alloc", "134217728", "-max_pixels", "20000000"])
        .args(["-threads", "1", "-filter_threads", "1"])
        .args(["-err_detect", "explode", "-protocol_whitelist", "pipe"])
        .args(["-f", format, "-i", "pipe:0"])
        .args(["-frames:v", "1", "-vf", &scale])
        .args(["-threads", "1", "-q:v", &quality.to_string()])
        .args(["-c:v", "mjpeg", "-f", "image2pipe", "pipe:1"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .inspect_err(|error| warn!(%error, "couldn't start FFmpeg for local movie artwork"))
        .ok()?;
    let mut stdin = child.stdin.take()?;
    let write = async move { stdin.write_all(bytes).await };
    let (_, output) = tokio::try_join!(write, child.wait_with_output()).ok()?;
    (output.status.success() && sniff_image(&output.stdout) == Some("image/jpeg"))
        .then_some(output.stdout)
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine;
    use ArtifactKind::{Backdrop, Poster};

    fn folder(names: &[&str]) -> Siblings {
        let mut siblings = Siblings::default();
        for name in names {
            siblings.add(name);
        }
        siblings
    }

    #[test]
    fn full_stem_wins_over_folder_art_and_never_matches_other_editions() {
        let video = "Films/Alien.1979 - Director's Cut - 2160p.mkv";
        let exact = "Alien.1979 - Director's Cut - 2160p-poster.jpg";
        let background = "Alien.1979 - Director's Cut - 2160p-backdrop.JPG";
        let mut names = folder(&[
            split(video).1,
            exact,
            background,
            "Alien.1979-poster.jpg",
            "poster.png",
            "folder.jpg",
            "backdrop.jpeg",
            "Alien.1979 - Director's Cut - 2160p-landscape.jpg",
        ]);
        assert_eq!(
            names.candidates(video, Poster),
            [exact, "poster.png", "folder.jpg"]
        );
        assert_eq!(
            names.candidates(video, Backdrop),
            [background, "backdrop.jpeg"]
        );
        names.add("Alien.1979 - 1080p.mp4");
        assert_eq!(names.candidates(video, Poster), [exact]);
        assert!(names
            .candidates("Films/Alien.1979 - 1080p.mp4", Poster)
            .is_empty());
        assert!(names
            .candidates("Films/Alien.1979 - 1080p.mp4", Backdrop)
            .is_empty());
    }

    #[test]
    fn generic_names_require_a_dedicated_folder_and_collisions_are_skipped() {
        let mut names = folder(&["Film.mkv", "folder.jpg", "fanart.webp"]);
        assert!(names.candidates("Film.mkv", Poster).is_empty());
        assert!(names.candidates("Film.mkv", Backdrop).is_empty());
        assert_eq!(names.candidates("Film/Film.mkv", Poster), ["folder.jpg"]);
        assert_eq!(names.candidates("Film/Film.mkv", Backdrop), ["fanart.webp"]);
        names.add("book.epub");
        assert!(names.candidates("Film/Film.mkv", Poster).is_empty());
        names.add("Film-poster.jpg");
        assert_eq!(names.candidates("Film.mkv", Poster), ["Film-poster.jpg"]);
        names.add("film-poster.JPG");
        assert!(names.candidates("Film.mkv", Poster).is_empty());
        names.add("Film-backdrop.jpg");
        names.add("Film.mp4");
        assert!(names.candidates("Film.mkv", Backdrop).is_empty());
    }

    #[test]
    fn excludes_bonus_directories_and_trailers() {
        assert!(is_extra("Film/Extras/Alternate Ending.mkv"));
        assert!(is_extra("Film/Film-trailer.mp4"));
        assert!(!is_extra("Film/Film (2001).mkv"));
    }

    #[test]
    fn reads_only_small_regular_files_within_the_source() {
        let dir = tempfile::tempdir().unwrap();
        let local = LocalFsDriver::new(dir.path()).unwrap();
        let read = |name| read_picture(&local, &RelPath::parse(name).unwrap());
        fs::write(dir.path().join("art.jpg"), b"abc").unwrap();
        assert_eq!(read("art.jpg").unwrap(), b"abc");
        assert!(read("missing.jpg").is_none());
        fs::create_dir(dir.path().join("dir.jpg")).unwrap();
        assert!(read("dir.jpg").is_none());
        let file = fs::File::create(dir.path().join("huge.jpg")).unwrap();
        file.set_len(MAX_IMAGE_BYTES as u64 + 1).unwrap();
        assert!(read("huge.jpg").is_none());
        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            symlink("art.jpg", dir.path().join("poster.jpg")).unwrap();
            assert!(read("poster.jpg").is_none());
            let outside = tempfile::NamedTempFile::new().unwrap();
            fs::write(outside.path(), b"abc").unwrap();
            symlink(outside.path(), dir.path().join("folder.jpg")).unwrap();
            assert!(read("folder.jpg").is_none());
        }
    }

    #[tokio::test]
    async fn decodes_and_resizes_only_real_images() {
        assert!(render(b"<svg/>", Poster).await.is_none());
        assert!(render(b"\xff\xd8\xffbroken", Poster).await.is_none());
        let png = base64::engine::general_purpose::STANDARD.decode(
            "iVBORw0KGgoAAAANSUhEUgAAAyAAAAAECAAAAABTzgQJAAAAGklEQVR4nO3BMQEAAADCoPVPbQsvoAAAAH4GDIQAATw0qxMAAAAASUVORK5CYII="
        ).unwrap();
        let jpeg = render(&png, Poster).await.unwrap();
        // Baseline JPEG frame header: precision, height, width. Input is 800 x 4.
        assert!(jpeg
            .windows(9)
            .any(|header| header.starts_with(&[0xff, 0xc0]) && header[5..9] == [0, 4, 3, 12]));
    }
}
