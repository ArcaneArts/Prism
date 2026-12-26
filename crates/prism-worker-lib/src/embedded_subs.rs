//! Text captions stored inside a video file, offered next to its sidecar subtitles.
//!
//! Browsers and Cast receivers cannot read them from the file, so the worker reads the chosen
//! track out as WebVTT. That can mean reading the whole film. Everyone who wants a track shares
//! one read, few run at once and apart from conversions, and a read ends soon after the last
//! viewer leaves. The result stays in a small private cache, keyed by the file's current version.
//! mpv reads these tracks itself, and image captions (PGS, VobSub) are not listed.

use std::collections::{HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use bytes::Bytes;
use futures::future::{BoxFuture, FutureExt, Shared, WeakShared};
use prism_core::{PrismError, RelPath, Result};
use prism_db::repos::catalog::MediaFileJoinedRow;
use prism_db::repos::storage as storage_repo;
use prism_media::SubtitleStreamInfo;
use prism_protocol::SubtitleTrackDto;
use tokio::sync::{watch, Semaphore};
use tokio::time::timeout;
use tracing::warn;
use uuid::Uuid;

use crate::sidecar_subs::{parse_tags, track_label, track_language};
use crate::state::WorkerState;

const READS_AT_ONCE: usize = 2;
const READ_LIMIT: Duration = Duration::from_secs(20 * 60);
/// How long a read outlives its last viewer, who may be changing the soundtrack or asking again.
/// If it fails meanwhile the failure is kept as long, so that viewer hears about it.
const LINGER: Duration = Duration::from_secs(10);
const CACHE_BYTES: u64 = 64 * 1024 * 1024;
const CACHE_AGE: Duration = Duration::from_secs(30 * 24 * 3600);
const JOB_PREFIX: &str = "job-";

pub(crate) struct EmbeddedTrack {
    /// The same for this stream in every session, so a player can keep it selected.
    pub id: Uuid,
    pub stream_index: i32,
    styled: bool,
    language: Option<String>,
    title: Option<String>,
    forced: bool,
    sdh: bool,
    default: bool,
}

impl EmbeddedTrack {
    fn new(file: Uuid, stream: SubtitleStreamInfo, default: bool) -> Self {
        let mut hash = blake3::Hasher::new();
        hash.update(b"embedded subtitle");
        hash.update(file.as_bytes());
        hash.update(&stream.index.to_be_bytes());
        let mut id = [0; 16];
        id.copy_from_slice(&hash.finalize().as_bytes()[..16]);
        // Many files say "SDH" or "Forced" only in the track's title.
        let tags = parse_tags(stream.title.as_deref().unwrap_or_default());
        Self {
            id: uuid::Builder::from_custom_bytes(id).into_uuid(),
            stream_index: stream.index,
            styled: matches!(stream.codec.as_str(), "ass" | "ssa"),
            language: stream.language.as_deref().and_then(track_language),
            title: stream.title,
            forced: stream.is_forced || tags.forced,
            sdh: stream.is_sdh || tags.sdh,
            default,
        }
    }

    fn label(&self) -> String {
        let unknown = self.title.as_deref().unwrap_or("Unknown language");
        track_label(self.language.as_deref(), self.forced, self.sdh, unknown)
    }
}

/// The text tracks inside a video file, in file order.
pub(crate) fn tracks(file: &MediaFileJoinedRow) -> Vec<EmbeddedTrack> {
    let streams = prism_media::probe::subtitle_streams(&file.probe_data);
    // Matroska's default flag is on unless a file turns it off. One on every track says nothing.
    let flagged = streams.iter().filter(|stream| stream.is_default).count();
    streams
        .into_iter()
        .filter(|stream| {
            matches!(
                stream.codec.as_str(),
                "subrip" | "srt" | "mov_text" | "webvtt" | "ass" | "ssa" | "text"
            )
        })
        .map(|stream| {
            let default = stream.is_default && flagged == 1;
            EmbeddedTrack::new(file.id, stream, default)
        })
        .collect()
}

pub(crate) fn find(file: &MediaFileJoinedRow, id: Uuid) -> Result<EmbeddedTrack> {
    tracks(file)
        .into_iter()
        .find(|track| track.id == id)
        .ok_or_else(|| PrismError::NotFound("subtitle track not found".into()))
}

/// Adds a video's own text tracks after its sidecars. Tracks that would share a name also show
/// their title, or a number.
pub(crate) fn list(
    subtitles: &mut Vec<SubtitleTrackDto>,
    file: &MediaFileJoinedRow,
    url: impl Fn(&EmbeddedTrack) -> String,
) {
    let tracks = tracks(file);
    let mut uses: HashMap<String, usize> = HashMap::new();
    for label in subtitles.iter().map(|sidecar| sidecar.label.clone()) {
        *uses.entry(label).or_default() += 1;
    }
    for track in &tracks {
        *uses.entry(track.label()).or_default() += 1;
    }
    let mut taken: HashSet<String> = subtitles.iter().map(|sub| sub.label.clone()).collect();
    for track in tracks {
        let mut label = track.label();
        if uses[&label] > 1 {
            if let Some(title) = track
                .title
                .as_deref()
                .filter(|title| !label.contains(title))
            {
                label = format!("{label} · {title}");
            }
        }
        let mut unique = label.clone();
        let mut number = 2;
        while !taken.insert(unique.clone()) {
            unique = format!("{label} {number}");
            number += 1;
        }
        subtitles.push(SubtitleTrackDto {
            id: track.id,
            label: unique,
            language: track.language.clone(),
            format: "vtt".into(),
            url: url(&track),
            is_default: track.default,
            is_forced: track.forced,
            stream_index: Some(track.stream_index),
        });
    }
}

type Job = BoxFuture<'static, std::result::Result<Bytes, Arc<str>>>;
type Reading = Shared<Job>;

/// Someone waiting for a read. The read runs only while one of these, or its afterglow, exists.
struct Viewer(Reading);

impl Drop for Viewer {
    fn drop(&mut self) {
        // Whoever saw the end of it starts afresh on the next try.
        if self.0.peek().is_some() {
            return;
        }
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            let reading = self.0.clone();
            runtime.spawn(async move {
                if let Ok(Err(_)) = timeout(LINGER, reading.clone()).await {
                    tokio::time::sleep(LINGER).await;
                }
                drop(reading);
            });
        }
    }
}

pub struct EmbeddedSubtitles {
    dir: PathBuf,
    readings: Mutex<HashMap<String, WeakShared<Job>>>,
    slots: Semaphore,
    closing: watch::Sender<bool>,
}

impl EmbeddedSubtitles {
    pub(crate) async fn new(data_dir: &Path) -> Arc<Self> {
        let subtitles = Self {
            dir: data_dir.join("tmp/subtitles"),
            readings: Mutex::default(),
            slots: Semaphore::new(READS_AT_ONCE),
            closing: watch::Sender::new(false),
        };
        prune(subtitles.dir.clone()).await;
        Arc::new(subtitles)
    }

    /// Ends running reads and answers everyone waiting for one.
    pub(crate) fn close(&self) {
        self.closing.send_replace(true);
    }

    fn reading(&self, key: String, start: impl FnOnce() -> Reading) -> Viewer {
        let mut readings = self
            .readings
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if let Some(reading) = readings.get(&key).and_then(WeakShared::upgrade) {
            return Viewer(reading);
        }
        readings.retain(|_, reading| reading.upgrade().is_some());
        let reading = start();
        if let Some(weak) = reading.downgrade() {
            readings.insert(key, weak);
        }
        Viewer(reading)
    }
}

/// The track as WebVTT, or `None` when it is still being read after `patience`: ask again.
pub(crate) async fn read(
    state: &WorkerState,
    file: &MediaFileJoinedRow,
    track: &EmbeddedTrack,
    patience: Duration,
) -> Result<Option<Bytes>> {
    let source = storage_repo::get_source(state.db.pool(), file.source_id)
        .await?
        .ok_or_else(|| PrismError::NotFound("source not found".into()))?;
    let driver = state.resolve_source_driver(&source).await?;
    // Ask the storage rather than the catalog, which only learns of a replaced file on a scan.
    let current = driver
        .as_driver()
        .stat(&RelPath::parse(&file.storage_key)?)
        .await?;
    let version = format!(
        "1\n{}\n{}\n{}\n{}",
        file.source_object_id,
        track.stream_index,
        current.size_bytes,
        current.etag_or_mtime.unwrap_or_default()
    );
    let key = blake3::hash(version.as_bytes()).to_hex().to_string();
    let cached = state.embedded_subs.dir.join(format!("{key}.vtt"));
    if let Some(bytes) = open_cached(cached.clone()).await {
        return Ok(Some(bytes));
    }
    let viewer = state.embedded_subs.reading(key, || {
        let (state, file) = (state.clone(), file.clone());
        let (stream_index, styled) = (track.stream_index, track.styled);
        async move {
            let mut closing = state.embedded_subs.closing.subscribe();
            let closed = async {
                let _ = closing.wait_for(|closing| *closing).await;
            };
            let work = async {
                let _slot = state.embedded_subs.slots.acquire().await;
                // The read before this one may have finished between the two checks.
                if let Some(bytes) = open_cached(cached.clone()).await {
                    return Ok(bytes);
                }
                let input = crate::transcode_input::open(&state, &file, driver).await?;
                let job = job_directory(&state.embedded_subs.dir).await?;
                let reading = prism_transcode::extract_subtitle(input, stream_index, job.path());
                let vtt = timeout(READ_LIMIT, reading).await.map_err(|_| {
                    PrismError::Transcode("Reading these captions took too long.".into())
                })??;
                let vtt = if styled { plain_cues(&vtt) } else { vtt };
                let bytes = Bytes::from(vtt);
                if let Err(error) = store(job, cached, bytes.clone()).await {
                    warn!(%error, "could not cache extracted captions");
                }
                prune(state.embedded_subs.dir.clone()).await;
                Ok::<_, PrismError>(bytes)
            };
            let result: Result<Bytes> = tokio::select! {
                _ = closed => {
                    Err(PrismError::Transcode("The worker is shutting down.".into()))
                }
                result = work => result,
            };
            result.map_err(|error| {
                warn!(file_id = %file.id, stream_index, %error, "could not read embedded captions");
                match error {
                    PrismError::Transcode(reason) => reason.into(),
                    _ => "The worker could not read this file.".into(),
                }
            })
        }
        .boxed()
        .shared()
    });
    match timeout(patience, viewer.0.clone()).await {
        Ok(Ok(vtt)) => Ok(Some(vtt)),
        Ok(Err(reason)) => Err(PrismError::Transcode(reason.to_string())),
        Err(_) => Ok(None),
    }
}

pub(crate) fn response(vtt: Option<Bytes>) -> Response {
    let private = (header::CACHE_CONTROL, "private, no-store");
    match vtt {
        Some(vtt) => {
            let vtt_type = (header::CONTENT_TYPE, "text/vtt; charset=utf-8");
            ([vtt_type, private], vtt).into_response()
        }
        None => {
            let again = (header::RETRY_AFTER, "1");
            (StatusCode::ACCEPTED, [again, private]).into_response()
        }
    }
}

/// ASS files draw shapes and repeat a line per layer. Only its words belong in plain captions.
fn plain_cues(vtt: &str) -> String {
    let mut seen = HashSet::new();
    let mut plain = String::with_capacity(vtt.len());
    for block in vtt.split("\n\n").map(str::trim).filter(|b| !b.is_empty()) {
        let text = block.split_once('\n').map_or("", |(_, text)| text);
        if block.contains("-->") && (text.trim().is_empty() || is_drawing(text)) {
            continue;
        }
        if seen.insert(block) {
            plain.push_str(block);
            plain.push_str("\n\n");
        }
    }
    plain
}

/// `m 0 0 l 100 0 100 100`: ASS drawing commands and their coordinates, and nothing else.
fn is_drawing(text: &str) -> bool {
    let mut words = text.split_whitespace();
    words.next() == Some("m")
        && words.clone().count() >= 2
        && words.all(|word| {
            matches!(word, "m" | "n" | "l" | "b" | "s" | "p" | "c") || word.parse::<f64>().is_ok()
        })
}

async fn blocking<Output: Send + 'static>(
    work: impl FnOnce() -> io::Result<Output> + Send + 'static,
) -> io::Result<Output> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(io::Error::other)?
}

async fn open_cached(path: PathBuf) -> Option<Bytes> {
    blocking(move || {
        let bytes = std::fs::read(&path)?;
        // The least recently used files leave the cache first.
        let _ = std::fs::File::options()
            .append(true)
            .open(&path)
            .and_then(|file| file.set_modified(SystemTime::now()));
        Ok(Bytes::from(bytes))
    })
    .await
    .ok()
}

async fn job_directory(dir: &Path) -> Result<tempfile::TempDir> {
    let dir = dir.to_owned();
    blocking(move || {
        let mut builder = std::fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        builder.recursive(true).create(&dir)?;
        tempfile::Builder::new().prefix(JOB_PREFIX).tempdir_in(&dir)
    })
    .await
    .map_err(|error| PrismError::Storage(format!("create caption scratch: {error}")))
}

async fn store(job: tempfile::TempDir, cached: PathBuf, bytes: Bytes) -> io::Result<()> {
    blocking(move || {
        let ready = job.path().join("ready.vtt");
        std::fs::write(&ready, bytes)?;
        std::fs::rename(ready, cached)
    })
    .await
}

/// Keeps the cache within its size and age, and clears what a crash left behind.
async fn prune(dir: PathBuf) {
    let pruned = blocking(move || {
        let entries = match std::fs::read_dir(&dir) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            entries => entries?,
        };
        let mut cached = Vec::new();
        for entry in entries {
            let entry = entry?;
            let Ok(info) = entry.metadata() else { continue };
            let age = info.modified()?.elapsed().unwrap_or_default();
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if info.is_dir() && name.starts_with(JOB_PREFIX) {
                if age > READ_LIMIT * 2 {
                    std::fs::remove_dir_all(entry.path())?;
                }
            } else if info.is_file() && name.ends_with(".vtt") {
                cached.push((age, info.len(), entry.path()));
            }
        }
        cached.sort_unstable();
        let mut total = 0;
        for (age, size, path) in cached {
            total += size;
            if age > CACHE_AGE || total > CACHE_BYTES {
                std::fs::remove_file(path)?;
            }
        }
        Ok(())
    });
    if let Err(error) = pruned.await {
        warn!(%error, "could not clean up cached captions");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn labels(sidecars: &[&str], streams: serde_json::Value) -> Vec<(String, bool)> {
        let file = Uuid::nil();
        let mut subtitles: Vec<_> = sidecars
            .iter()
            .map(|label| SubtitleTrackDto {
                id: file,
                label: (*label).into(),
                language: None,
                format: "srt".into(),
                url: String::new(),
                is_default: false,
                is_forced: false,
                stream_index: None,
            })
            .collect();
        list(&mut subtitles, &row(json!({ "streams": streams })), |_| {
            String::new()
        });
        subtitles
            .into_iter()
            .map(|track| (track.label, track.is_default))
            .collect()
    }

    fn row(probe_data: serde_json::Value) -> MediaFileJoinedRow {
        MediaFileJoinedRow {
            id: Uuid::nil(),
            item_id: Uuid::nil(),
            source_object_id: Uuid::nil(),
            source_id: Uuid::nil(),
            relative_path: String::new(),
            storage_key: String::new(),
            filename: String::new(),
            role: "primary".into(),
            version_label: None,
            part_index: None,
            size_bytes: 0,
            ciphertext_size_bytes: None,
            is_encrypted_s3: false,
            container: None,
            video_codec: None,
            audio_codec: None,
            channels: None,
            width: None,
            height: None,
            hdr_format: None,
            bitrate_bps: None,
            language: None,
            is_default: false,
            is_forced: false,
            is_sdh: false,
            probe_data,
        }
    }

    fn stream(
        index: i32,
        codec: &str,
        language: &str,
        title: &str,
        default: i32,
    ) -> serde_json::Value {
        json!({"index": index, "codec_type": "subtitle", "codec_name": codec,
            "tags": {"language": language, "title": title}, "disposition": {"default": default}})
    }

    #[test]
    fn labels_never_repeat_and_a_default_flag_on_every_track_is_ignored() {
        let listed = labels(
            &["English"],
            json!([
                stream(2, "subrip", "eng", "", 1),
                stream(3, "subrip", "eng", "Commentary", 1),
                stream(4, "ass", "eng", "SDH", 1),
                stream(5, "subrip", "eng", "English", 1),
                stream(6, "hdmv_pgs_subtitle", "eng", "", 1),
                stream(7, "mov_text", "und", "", 1),
                stream(8, "webvtt", "und", "Songs", 1),
                stream(9, "subrip", "fre", "Parisian", 1),
            ]),
        );
        let names: Vec<_> = listed.iter().map(|(label, _)| label.as_str()).collect();
        assert_eq!(
            names,
            [
                "English",
                "English 2",
                "English · Commentary",
                "English (SDH)",
                "English 3",
                "Unknown language",
                "Songs",
                "French"
            ]
        );
        assert!(listed.iter().all(|(_, default)| !default));
        // An image track holding the flag does not pass it on.
        let listed = labels(
            &[],
            json!([
                stream(2, "dvd_subtitle", "eng", "", 1),
                stream(3, "subrip", "eng", "", 0)
            ]),
        );
        assert_eq!(listed, [("English".to_owned(), false)]);
        let listed = labels(&[], json!([stream(2, "subrip", "eng", "", 1)]));
        assert_eq!(listed, [("English".to_owned(), true)]);
    }

    #[test]
    fn styled_captions_keep_their_words_only() {
        let vtt = "WEBVTT\n\n00:01.000 --> 00:02.000\nTwo\nlines\n\n00:01.000 --> 00:02.000\nTwo\nlines\n\n\
            00:01.000 --> 00:02.000\nm 0 0 l 100 0 100.5 -100 0 100\n\n00:03.000 --> 00:04.000\nm 5\n\n\
            00:05.000 --> 00:06.000\n\n00:07.000 --> 00:08.000\nTwo\nlines\n";
        assert_eq!(
            plain_cues(vtt),
            "WEBVTT\n\n00:01.000 --> 00:02.000\nTwo\nlines\n\n00:03.000 --> 00:04.000\nm 5\n\n\
             00:07.000 --> 00:08.000\nTwo\nlines\n\n"
        );
    }

    #[tokio::test]
    async fn the_cache_drops_old_and_excess_files_and_abandoned_jobs() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("subtitles");
        prune(dir.clone()).await;
        std::fs::create_dir(&dir).unwrap();
        let put = |name: &str, size: u64, age: Duration| {
            let file = std::fs::File::create(dir.join(name)).unwrap();
            file.set_len(size).unwrap();
            file.set_modified(SystemTime::now() - age).unwrap();
        };
        put("new.vtt", 10, Duration::ZERO);
        put("large.vtt", CACHE_BYTES - 100, Duration::from_secs(60));
        put("excess.vtt", 200, Duration::from_secs(120));
        put("unrelated.txt", 200, CACHE_AGE * 2);
        let running = job_directory(&dir).await.unwrap();
        let abandoned = job_directory(&dir).await.unwrap().keep();
        std::fs::File::open(&abandoned)
            .unwrap()
            .set_modified(SystemTime::now() - READ_LIMIT * 3)
            .unwrap();
        let names = || {
            let mut names: Vec<_> = std::fs::read_dir(&dir)
                .unwrap()
                .map(|entry| entry.unwrap().file_name().into_string().unwrap())
                .filter(|name| !name.starts_with(JOB_PREFIX))
                .collect();
            names.sort();
            names
        };
        prune(dir.clone()).await;
        assert_eq!(names(), ["large.vtt", "new.vtt", "unrelated.txt"]);
        assert!(running.path().exists() && !abandoned.exists());
        put("large.vtt", 10, CACHE_AGE * 2);
        prune(dir.clone()).await;
        assert_eq!(names(), ["new.vtt", "unrelated.txt"]);
    }
}
