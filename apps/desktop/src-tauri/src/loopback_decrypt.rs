use std::collections::HashMap;
use std::fs::{self, TryLockError};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::extract::{Path as AxumPath, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use futures_util::{StreamExt, TryStreamExt, stream};
use prism_crypto::{
    PRISM_CRYPT_HEADER_LEN, PRISM_CRYPT_TAG_LEN, PrismCryptFileKey, PrismCryptHeader,
    decrypt_chunk, map_plaintext_range_to_ciphertext,
};
use prism_protocol::S3DecryptionParamsDto;
use rand::RngCore;
use tokio::fs::File;
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::{RwLock, watch};
use tokio_util::io::{ReaderStream, StreamReader};
use tower_http::cors::{Any, CorsLayer};

#[derive(Debug, Clone)]
pub struct RegisteredEncryptedStream {
    pub presigned_url: String,
    pub decryption: S3DecryptionParamsDto,
    pub content_type: String,
}

struct Registration {
    stream: RegisteredEncryptedStream,
    // Removing this registration drops the only sender, waking every open read.
    lifetime: watch::Sender<()>,
}

#[derive(Clone)]
struct LoopbackState {
    streams: Arc<RwLock<HashMap<String, Registration>>>,
    cache_dir: PathBuf,
    download_slot: Arc<tokio::sync::Mutex<()>>,
    http: reqwest::Client,
}

pub struct LoopbackDecryptorServer {
    pub local_addr: SocketAddr,
    state: LoopbackState,
    shutdown_tx: watch::Sender<bool>,
    task: tokio::task::JoinHandle<()>,
}

/// Owned by the initiating WebView until it confirms the profile is still
/// active. Removing the resource cancels a read or discards its staged copy.
pub struct OfflineDownload {
    lifetime: watch::Sender<()>,
    ready: std::sync::OnceLock<StagedCopy>,
}

impl tauri::Resource for OfflineDownload {}

impl Default for OfflineDownload {
    fn default() -> Self {
        Self {
            lifetime: watch::channel(()).0,
            ready: std::sync::OnceLock::new(),
        }
    }
}

struct StagedCopy {
    partial: tempfile::TempPath,
    target: PathBuf,
    // Keep the crash-recovery lock until the rename.
    _output: File,
}

impl OfflineDownload {
    pub fn publish(self: Arc<Self>) -> anyhow::Result<PathBuf> {
        let copy = Arc::into_inner(self)
            .and_then(|download| download.ready.into_inner())
            .ok_or_else(|| anyhow::anyhow!("offline download is not complete"))?;
        copy.partial.persist(&copy.target)?;
        Ok(copy.target)
    }
}

impl LoopbackDecryptorServer {
    pub async fn start(cache_dir: PathBuf) -> anyhow::Result<Self> {
        let cache_dir = tokio::task::spawn_blocking(move || prepare_cache(cache_dir)).await??;
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let local_addr = listener.local_addr()?;
        let state = LoopbackState {
            streams: Arc::new(RwLock::new(HashMap::new())),
            cache_dir,
            download_slot: Arc::default(),
            http: reqwest::Client::new(),
        };
        let (shutdown_tx, mut shutdown_rx) = watch::channel(false);

        let router = Router::new()
            .route("/stream/{token}", get(serve_decrypted_stream))
            .layer(
                CorsLayer::new()
                    .allow_origin(Any)
                    .allow_methods(Any)
                    .allow_headers(Any),
            )
            .with_state(state.clone());

        let task = tokio::spawn(async move {
            let _ = axum::serve(listener, router)
                .with_graceful_shutdown(async move {
                    loop {
                        if *shutdown_rx.borrow() {
                            break;
                        }
                        if shutdown_rx.changed().await.is_err() {
                            break;
                        }
                    }
                })
                .await;
        });

        Ok(Self {
            local_addr,
            state,
            shutdown_tx,
            task,
        })
    }

    /// Registers a presigned S3 URL + per-file AES-256-GCM parameters and returns a local
    /// loopback HTTP URL (`http://127.0.0.1:<port>/stream/<token>`) supporting full RFC 9110 Range seeking.
    pub async fn register_stream(
        &self,
        presigned_url: String,
        decryption: S3DecryptionParamsDto,
        content_type: String,
    ) -> String {
        let mut raw = [0u8; 16];
        rand::rngs::OsRng.fill_bytes(&mut raw);
        let token = hex::encode(raw);
        self.state.streams.write().await.insert(
            token.clone(),
            Registration {
                stream: RegisteredEncryptedStream {
                    presigned_url,
                    decryption,
                    content_type,
                },
                lifetime: watch::channel(()).0,
            },
        );
        format!("http://{}/stream/{token}", self.local_addr)
    }

    pub async fn unregister_stream(&self, url: &str) {
        if let Some(token) = url.strip_prefix(&format!("http://{}/stream/", self.local_addr)) {
            self.state.streams.write().await.remove(token);
        }
    }

    pub fn offline_cache_path(&self, source_object_id: uuid::Uuid) -> PathBuf {
        cache_path_for(&self.state.cache_dir, source_object_id)
    }

    /// Observe the copies on disk in one bridge call. An I/O error is not evidence of removal.
    pub async fn offline_copy_sizes(
        &self,
        ids: Vec<uuid::Uuid>,
    ) -> std::io::Result<HashMap<uuid::Uuid, Option<u64>>> {
        let mut sizes = HashMap::with_capacity(ids.len());
        for id in ids {
            let size = match tokio::fs::metadata(self.offline_cache_path(id)).await {
                Ok(meta) if meta.is_file() => Some(meta.len()),
                Ok(_) => return Err(std::io::Error::other("offline copy is not a file")),
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
                Err(err) => return Err(err),
            };
            sizes.insert(id, size);
        }
        Ok(sizes)
    }

    /// Downloads an encrypted object directly from S3, decrypts it in native Rust (AES-256-GCM),
    /// and caches the decrypted plaintext on local disk for offline / zero-latency playback.
    pub async fn download_offline_decrypted(
        &self,
        presigned_url: &str,
        decryption: &S3DecryptionParamsDto,
    ) -> anyhow::Result<PathBuf> {
        let download = Arc::new(OfflineDownload::default());
        self.stage_offline_download(&download, presigned_url, decryption)
            .await?;
        download.publish()
    }

    /// Neither the server lock nor a strong reference to the WebView's
    /// download handle may be held while waiting for the upstream object.
    pub fn stage_offline_download<'a>(
        &self,
        download: &Arc<OfflineDownload>,
        presigned_url: &'a str,
        decryption: &'a S3DecryptionParamsDto,
    ) -> impl Future<Output = anyhow::Result<()>> + Send + use<'a> {
        let state = self.state.clone();
        let mut shutdown = self.shutdown_tx.subscribe();
        let mut cancelled = download.lifetime.subscribe();
        let handle = Arc::downgrade(download);
        async move {
            let copy = tokio::select! {
                biased;
                _ = cancelled.changed() => anyhow::bail!("offline download cancelled"),
                _ = shutdown.changed() => anyhow::bail!("desktop server stopped"),
                result = Self::fetch_offline_copy(&state, presigned_url, decryption) => result?,
            };
            let download = handle
                .upgrade()
                .ok_or_else(|| anyhow::anyhow!("offline download cancelled"))?;
            download
                .ready
                .set(copy)
                .map_err(|_| anyhow::anyhow!("offline download already complete"))
        }
    }

    async fn fetch_offline_copy(
        state: &LoopbackState,
        presigned_url: &str,
        decryption: &S3DecryptionParamsDto,
    ) -> anyhow::Result<StagedCopy> {
        // Keep the existing one-at-a-time policy without blocking playback or quit.
        let _slot = state.download_slot.lock().await;
        let file_key = parse_file_key(decryption)?;

        let response = state
            .http
            .get(presigned_url)
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
            .map_err(reqwest::Error::without_url)?;
        let stream = response
            .bytes_stream()
            .map_err(|err| std::io::Error::other(err.without_url()));
        let mut reader = StreamReader::new(stream);
        let mut raw = [0; PRISM_CRYPT_HEADER_LEN];
        reader.read_exact(&mut raw).await?;
        let header = PrismCryptHeader::parse_and_verify(&raw, &file_key.key)?;
        anyhow::ensure!(
            header.chunk_size == file_key.chunk_size && header.file_salt == file_key.salt,
            "offline object differs from the authorized file"
        );

        // Publish only a complete, authenticated copy. Dropping TempPath on error
        // or cancellation unlinks the partial file, including during an active write.
        let target = cache_path_for(&state.cache_dir, decryption.source_object_id);
        let (file, partial) = start_partial(&state.cache_dir)?;
        let mut output = File::from_std(file);
        let mut remaining = decryption.plaintext_size_bytes;
        let mut consumed = PRISM_CRYPT_HEADER_LEN as u64;
        let mut encrypted = Vec::new();
        let mut index = 0;
        loop {
            // Even an empty file has one final authenticated chunk.
            let len = remaining.min(u64::from(header.chunk_size));
            let chunk_bytes = len + PRISM_CRYPT_TAG_LEN as u64;
            encrypted.clear();
            let read = (&mut reader)
                .take(chunk_bytes)
                .read_to_end(&mut encrypted)
                .await?;
            anyhow::ensure!(read as u64 == chunk_bytes, "incomplete offline download");
            consumed += chunk_bytes;
            remaining -= len;
            let plaintext = decrypt_chunk(&file_key, &header, index, remaining == 0, &encrypted)?;
            output.write_all(&plaintext).await?;
            if remaining == 0 {
                break;
            }
            index += 1;
        }
        anyhow::ensure!(
            consumed == decryption.ciphertext_size_bytes && reader.read(&mut [0]).await? == 0,
            "offline download size differs from the authorized file"
        );
        output.flush().await?;
        output.sync_all().await?;
        Ok(StagedCopy {
            partial,
            target,
            _output: output,
        })
    }

    /// Deletes one decrypted file from the offline cache. Missing is fine.
    pub async fn remove_offline_copy(&self, source_object_id: uuid::Uuid) -> std::io::Result<()> {
        match tokio::fs::remove_file(cache_path_for(&self.state.cache_dir, source_object_id)).await
        {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }

    pub async fn shutdown(self) {
        self.state.streams.write().await.clear();
        let _ = self.shutdown_tx.send(true);
        let _ = self.task.await;
    }
}

const PART_PREFIX: &str = ".prism-download-";
const PART_SUFFIX: &str = ".part";

fn start_partial(cache: &Path) -> std::io::Result<(fs::File, tempfile::TempPath)> {
    let temp = tempfile::NamedTempFile::new_in(cache)?;
    // Take the lock before exposing a recoverable name. A second app may be
    // starting against this cache while the first is still writing.
    if let Err(error) = temp.as_file().try_lock() {
        tracing::warn!(%error, "offline download will only be cleaned up on normal exit");
        return Ok(temp.into_parts());
    }
    let name = format!("{PART_PREFIX}{}{PART_SUFFIX}", uuid::Uuid::now_v7());
    let path = cache.join(name);
    match temp.persist_noclobber(&path) {
        Ok(file) => Ok((file, tempfile::TempPath::try_from_path(path)?)),
        Err(error) => {
            tracing::warn!(%error, "could not mark offline download for crash recovery");
            Ok(error.file.into_parts())
        }
    }
}

fn recover_partial(entry: fs::DirEntry) -> std::io::Result<()> {
    let name = entry.file_name();
    let Some(id) = name
        .to_str()
        .and_then(|s| s.strip_prefix(PART_PREFIX)?.strip_suffix(PART_SUFFIX))
    else {
        return Ok(());
    };
    if !uuid::Uuid::parse_str(id)
        .is_ok_and(|uuid| uuid.get_version_num() == 7 && uuid.to_string() == id)
        || !entry.file_type()?.is_file()
    {
        return Ok(());
    }
    let file = fs::File::open(entry.path())?;
    match file.try_lock() {
        Ok(()) => fs::remove_file(entry.path()),
        Err(TryLockError::WouldBlock) => Ok(()),
        Err(TryLockError::Error(error)) => Err(error),
    }
}

fn prepare_cache(cache: PathBuf) -> std::io::Result<PathBuf> {
    fs::create_dir_all(&cache)?;
    let entries = match fs::read_dir(&cache) {
        Ok(entries) => entries,
        Err(error) => {
            tracing::warn!(%error, "could not inspect interrupted offline downloads");
            return Ok(cache);
        }
    };
    for entry in entries {
        if let Err(error) = entry.and_then(recover_partial)
            && error.kind() != std::io::ErrorKind::NotFound
        {
            tracing::warn!(%error, "could not clean up an interrupted offline download");
        }
    }
    Ok(cache)
}

fn cache_path_for(cache_dir: &Path, source_object_id: uuid::Uuid) -> PathBuf {
    cache_dir.join(format!("{source_object_id}.bin"))
}

async fn serve_decrypted_stream(
    State(state): State<LoopbackState>,
    AxumPath(token): AxumPath<String>,
    headers: HeaderMap,
) -> Response {
    let entry = {
        let map = state.streams.read().await;
        map.get(&token)
            .map(|r| (r.stream.clone(), r.lifetime.subscribe()))
    };
    let Some((entry, mut lifetime)) = entry else {
        return (StatusCode::NOT_FOUND, "unknown loopback stream token").into_response();
    };

    let total_size = entry.decryption.plaintext_size_bytes;
    let range_hdr = headers.get(header::RANGE).and_then(|v| v.to_str().ok());
    let (start, end, is_partial) = match parse_byte_range(range_hdr, total_size) {
        Ok(r) => r,
        Err(status) => {
            return Response::builder()
                .status(status)
                .header(header::CONTENT_RANGE, format!("bytes */{total_size}"))
                .body(Body::empty())
                .unwrap_or_else(|_| StatusCode::RANGE_NOT_SATISFIABLE.into_response());
        }
    };

    let cached_path = cache_path_for(&state.cache_dir, entry.decryption.source_object_id);
    let body = if total_size == 0 {
        Body::empty()
    } else if let Ok(mut file) = File::open(cached_path).await
        && file
            .metadata()
            .await
            .is_ok_and(|m| m.is_file() && m.len() == total_size)
        && file.seek(std::io::SeekFrom::Start(start)).await.is_ok()
    {
        Body::from_stream(ReaderStream::new(file.take(end - start + 1)))
    } else {
        // Players often ask for bytes=N-. Authenticate the first window before
        // committing headers, then let the player drive each subsequent read.
        let windows = stream::try_unfold(
            (state.http, entry.clone(), start),
            move |(http, entry, pos)| async move {
                if pos > end {
                    return Ok::<_, anyhow::Error>(None);
                }
                let chunk = u64::from(entry.decryption.chunk_size_bytes);
                anyhow::ensure!(chunk > 0, "invalid chunk size");
                let last = end.min(pos.saturating_add(16 * chunk - pos % chunk - 1));
                let data = fetch_and_decrypt_range(&http, &entry, pos, last).await?;
                Ok(Some((data, (http, entry, last + 1))))
            },
        );
        let mut windows = windows.boxed();
        let first = tokio::select! {
            biased;
            _ = lifetime.changed() => return StatusCode::NOT_FOUND.into_response(),
            first = windows.try_next() => first,
        };
        let Ok(Some(first)) = first else {
            return (StatusCode::BAD_GATEWAY, "loopback read failed").into_response();
        };
        Body::from_stream(stream::once(async move { Ok(first) }).chain(windows))
    };
    let body = Body::from_stream(body.into_data_stream().take_until(async move {
        let _ = lifetime.changed().await;
    }));
    build_range_response(
        body,
        start,
        end,
        total_size,
        is_partial,
        &entry.content_type,
    )
}

fn parse_file_key(dec: &S3DecryptionParamsDto) -> anyhow::Result<PrismCryptFileKey> {
    let key_vec = STANDARD.decode(&dec.file_key_b64)?;
    let key: [u8; 32] = key_vec
        .try_into()
        .map_err(|_| anyhow::anyhow!("invalid 32-byte AES-256 file key"))?;
    let salt_vec = STANDARD.decode(&dec.file_salt_b64)?;
    let salt: [u8; 32] = salt_vec
        .try_into()
        .map_err(|_| anyhow::anyhow!("invalid 32-byte PrismCrypt file salt"))?;
    PrismCryptFileKey::from_parts(key, salt, dec.chunk_size_bytes)
        .map_err(|e| anyhow::anyhow!("invalid PrismCrypt file key: {e}"))
}

async fn fetch_and_decrypt_range(
    http: &reqwest::Client,
    entry: &RegisteredEncryptedStream,
    start: u64,
    end: u64,
) -> anyhow::Result<Vec<u8>> {
    let dec = &entry.decryption;
    if dec.plaintext_size_bytes == 0 {
        return Ok(Vec::new());
    }
    let file_key = parse_file_key(dec)?;
    let header = file_key.header();

    let plan = map_plaintext_range_to_ciphertext(
        start..(end + 1),
        dec.chunk_size_bytes,
        dec.ciphertext_size_bytes,
    )
    .map_err(|e| anyhow::anyhow!("range plan error: {e}"))?;

    let range = &plan.ciphertext_range;
    let offsets = format!("{}-{}", range.start, range.end - 1);
    let mut resp = http
        .get(&entry.presigned_url)
        .header(header::RANGE, format!("bytes={offsets}"))
        .header(header::ACCEPT_ENCODING, "identity")
        .send()
        .await
        .map_err(reqwest::Error::without_url)?;
    let expected = usize::try_from(range.end - range.start)?;
    let content_range = format!("bytes {offsets}/{}", dec.ciphertext_size_bytes);
    anyhow::ensure!(
        resp.status() == StatusCode::PARTIAL_CONTENT
            && resp
                .headers()
                .get(header::CONTENT_RANGE)
                .is_some_and(|h| h == &content_range)
            && resp
                .content_length()
                .is_none_or(|length| length == expected as u64),
        "storage did not return the requested range"
    );
    let mut ct_slice = Vec::with_capacity(expected);
    while let Some(bytes) = resp.chunk().await.map_err(reqwest::Error::without_url)? {
        anyhow::ensure!(
            bytes.len() <= expected - ct_slice.len(),
            "oversized storage response"
        );
        ct_slice.extend_from_slice(&bytes);
    }
    anyhow::ensure!(ct_slice.len() == expected, "incomplete storage response");

    let chunk_size = dec.chunk_size_bytes as usize;
    let encrypted_chunk_stride = chunk_size + PRISM_CRYPT_TAG_LEN;

    let mut decrypted_chunks = Vec::with_capacity(plan.expected_plaintext_len + chunk_size);
    let mut cursor = 0usize;

    for chunk_idx in plan.first_chunk..=plan.last_chunk {
        let is_final = chunk_idx + 1 == plan.total_chunks;
        let expected_plain_len = if is_final {
            let rem = (dec.plaintext_size_bytes % dec.chunk_size_bytes as u64) as usize;
            if rem == 0 { chunk_size } else { rem }
        } else {
            chunk_size
        };
        let expected_ct_len = expected_plain_len + PRISM_CRYPT_TAG_LEN;
        if cursor + expected_ct_len > ct_slice.len() {
            anyhow::bail!(
                "short S3 ciphertext slice at chunk {chunk_idx}: need {}, have {}",
                cursor + expected_ct_len,
                ct_slice.len()
            );
        }
        let chunk_ct = &ct_slice[cursor..cursor + expected_ct_len];
        let pt = decrypt_chunk(&file_key, &header, chunk_idx, is_final, chunk_ct)
            .map_err(|e| anyhow::anyhow!("chunk {chunk_idx} decrypt failed: {e}"))?;
        decrypted_chunks.extend_from_slice(&pt);
        cursor += encrypted_chunk_stride.min(expected_ct_len);
    }

    let slice_start = plan.leading_plaintext_offset;
    let slice_end = slice_start + plan.expected_plaintext_len;
    if slice_end > decrypted_chunks.len() {
        anyhow::bail!("decrypted buffer shorter than requested range");
    }
    Ok(decrypted_chunks[slice_start..slice_end].to_vec())
}

fn build_range_response(
    body: Body,
    start: u64,
    end: u64,
    total_size: u64,
    is_partial: bool,
    content_type: &str,
) -> Response {
    let mut builder = Response::builder()
        .status(if is_partial {
            StatusCode::PARTIAL_CONTENT
        } else {
            StatusCode::OK
        })
        .header(header::CONTENT_TYPE, content_type)
        .header(header::CACHE_CONTROL, "no-store")
        .header(header::ACCEPT_RANGES, "bytes")
        .header(
            header::CONTENT_LENGTH,
            if total_size == 0 { 0 } else { end - start + 1 },
        );
    if is_partial {
        builder = builder.header(
            header::CONTENT_RANGE,
            format!("bytes {start}-{end}/{total_size}"),
        );
    }
    builder
        .body(body)
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

fn parse_byte_range(
    range_hdr: Option<&str>,
    total_size: u64,
) -> Result<(u64, u64, bool), StatusCode> {
    if total_size == 0 {
        return Ok((0, 0, false));
    }
    let Some(raw) = range_hdr else {
        return Ok((0, total_size - 1, false));
    };
    let Some(spec) = raw.trim().strip_prefix("bytes=") else {
        return Err(StatusCode::RANGE_NOT_SATISFIABLE);
    };
    let first_range = spec.split(',').next().unwrap_or("").trim();
    let Some((start_str, end_str)) = first_range.split_once('-') else {
        return Err(StatusCode::RANGE_NOT_SATISFIABLE);
    };
    let (start, end) = if start_str.is_empty() {
        let suffix: u64 = end_str
            .parse()
            .map_err(|_| StatusCode::RANGE_NOT_SATISFIABLE)?;
        if suffix == 0 {
            return Err(StatusCode::RANGE_NOT_SATISFIABLE);
        }
        (total_size.saturating_sub(suffix), total_size - 1)
    } else {
        let s: u64 = start_str
            .parse()
            .map_err(|_| StatusCode::RANGE_NOT_SATISFIABLE)?;
        let e: u64 = if end_str.is_empty() {
            total_size - 1
        } else {
            end_str
                .parse::<u64>()
                .map_err(|_| StatusCode::RANGE_NOT_SATISFIABLE)?
                .min(total_size - 1)
        };
        (s, e)
    };
    if start > end || start >= total_size {
        return Err(StatusCode::RANGE_NOT_SATISFIABLE);
    }
    Ok((start, end, true))
}
