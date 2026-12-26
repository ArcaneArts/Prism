use std::convert::Infallible;
use std::ops::Range;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::Body;
use axum::http::{header, Method, Request, StatusCode};
use axum::response::{IntoResponse, Response};
use bytes::Bytes;
use futures::stream::{self, FuturesUnordered, StreamExt};
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper_util::rt::{TokioIo, TokioTimer};
use prism_core::{PrismError, RelPath, Result};
use prism_crypto::{generate_opaque_token, plaintext_size_for_ciphertext};
use prism_db::repos::catalog::MediaFileJoinedRow;
use prism_storage::encrypted_s3::EncryptedS3Reader;
use prism_storage::{EncryptedS3Driver, S3Driver, StorageDriver};
use prism_transcode::{Mp4Input, PendingOpen, TranscodeInput, TranscodePlan, TranscodeRequest};
use tokio::net::TcpListener;
use tokio::sync::mpsc;

use crate::routes::catalog::parse_byte_range;
use crate::routes::playback::load_file_key;
use crate::state::{ResolvedDriver, WorkerState};

const WINDOW: u64 = 512 * 1024;
const CONNECTIONS: usize = 4;

/// A file on S3 that the worker reads, and decrypts, in ranges.
pub(crate) enum RemoteFile {
    Raw(S3Driver, RelPath),
    Encrypted(Box<EncryptedS3Reader>),
}

impl RemoteFile {
    /// The file and its size as a player sees it.
    pub(crate) async fn open(
        state: &WorkerState,
        file: &MediaFileJoinedRow,
        driver: S3Driver,
    ) -> Result<(Self, u64)> {
        let path = RelPath::parse(&file.storage_key)?;
        if !file.is_encrypted_s3 {
            return Ok((Self::Raw(driver, path), file.size_bytes.max(0) as u64));
        }
        let key = load_file_key(state, file.source_object_id).await?;
        let ciphertext_size = file.ciphertext_size_bytes.unwrap_or(file.size_bytes).max(0) as u64;
        let size = plaintext_size_for_ciphertext(ciphertext_size, key.chunk_size)?;
        let reader = EncryptedS3Driver::new(driver).reader(path, key, ciphertext_size);
        Ok((Self::Encrypted(Box::new(reader)), size))
    }

    pub(crate) async fn read(&self, range: Range<u64>) -> Result<Bytes> {
        let length = range.end - range.start;
        let bytes = match self {
            Self::Raw(driver, path) => driver.read_range(path, range).await?,
            Self::Encrypted(reader) => reader.read_range(range).await?,
        };
        if bytes.len() as u64 != length {
            return Err(PrismError::Storage("short read from remote input".into()));
        }
        Ok(bytes)
    }
}

pub(crate) async fn start(
    state: &WorkerState,
    file: &MediaFileJoinedRow,
    driver: ResolvedDriver,
    session_id: uuid::Uuid,
    plan: TranscodePlan,
    start_position_ms: Option<i64>,
) -> Result<PendingOpen> {
    let input = open(state, file, driver).await?;
    let settings = prism_db::repos::worker::transcode_settings(state.db.pool()).await?;
    state
        .transcoder
        .start_session(TranscodeRequest {
            session_id,
            settings,
            input,
            plan,
            start_position_ms,
        })
        .await
}

pub(crate) async fn open(
    state: &WorkerState,
    file: &MediaFileJoinedRow,
    driver: ResolvedDriver,
) -> Result<TranscodeInput> {
    match driver {
        ResolvedDriver::Local(local) => {
            let path = RelPath::parse(&file.storage_key)?;
            Ok(TranscodeInput::Local(local.resolve_existing(&path)?))
        }
        ResolvedDriver::S3(driver) => {
            let (remote, size) = RemoteFile::open(state, file, driver).await?;
            loopback(remote, size).await
        }
    }
}

fn listener_error(error: std::io::Error) -> PrismError {
    PrismError::Transcode(format!("local FFmpeg input connection failed: {error}"))
}

async fn loopback(remote: RemoteFile, size: u64) -> Result<TranscodeInput> {
    let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
        .await
        .map_err(listener_error)?;
    let address = listener.local_addr().map_err(listener_error)?;
    let path = format!("/{}", generate_opaque_token());
    let url = format!("http://{address}{path}");
    let (failed, mut failures) = mpsc::channel(1);
    let input = Arc::new(Input {
        path,
        size,
        remote,
        mp4: Mutex::new(Mp4Input::new(size)),
        failed,
    });
    let serve = async move {
        let mut connections = FuturesUnordered::new();
        let mut http = http1::Builder::new();
        http.keep_alive(false)
            .timer(TokioTimer::new())
            .header_read_timeout(Duration::from_secs(5));
        loop {
            tokio::select! {
                Some(error) = failures.recv() => return Err(error),
                Some(_) = connections.next() => {},
                accepted = listener.accept(), if connections.len() < CONNECTIONS => {
                    let (socket, _) = accepted.map_err(listener_error)?;
                    let input = input.clone();
                    let service = service_fn(move |request| {
                        std::future::ready(Ok::<_, Infallible>(input.response(request)))
                    });
                    connections.push(http.serve_connection(TokioIo::new(socket), service));
                }
            }
        }
    };
    Ok(TranscodeInput::Loopback {
        url,
        serve: Box::pin(serve),
    })
}

struct Input {
    path: String,
    size: u64,
    remote: RemoteFile,
    mp4: Mutex<Mp4Input>,
    failed: mpsc::Sender<PrismError>,
}

impl Input {
    async fn read(&self, range: Range<u64>) -> Result<Bytes> {
        let start = range.start;
        let bytes = self.remote.read(range).await.map_err(|error| {
            let reason = match error {
                PrismError::Crypto(_) => "encrypted media authentication failed",
                _ => "remote media range read failed",
            };
            PrismError::Transcode(reason.into())
        })?;
        self.mp4
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .observe(start, &bytes)?;
        Ok(bytes)
    }

    fn response<Payload>(self: &Arc<Self>, request: Request<Payload>) -> Response {
        if request.uri().path() != self.path
            || !matches!(*request.method(), Method::GET | Method::HEAD)
        {
            return StatusCode::NOT_FOUND.into_response();
        }
        let headers = request.headers();
        let invalid = || {
            (
                StatusCode::RANGE_NOT_SATISFIABLE,
                [(header::CONTENT_RANGE, format!("bytes */{}", self.size))],
            )
                .into_response()
        };
        if headers.get_all(header::RANGE).iter().count() > 1
            || headers
                .get(header::RANGE)
                .is_some_and(|value| value.as_bytes().contains(&b','))
        {
            return invalid();
        }
        let Ok((start, end, partial)) = parse_byte_range(headers, self.size, self.size) else {
            return invalid();
        };
        let mut response = Response::builder()
            .header(header::ACCEPT_RANGES, "bytes")
            .header(header::CONTENT_LENGTH, end - start)
            .header(header::CACHE_CONTROL, "no-store");
        if partial {
            response = response.status(StatusCode::PARTIAL_CONTENT).header(
                header::CONTENT_RANGE,
                format!("bytes {start}-{}/{}", end - 1, self.size),
            );
        }
        let body = if request.method() == Method::HEAD {
            Body::empty()
        } else {
            Body::from_stream(stream::try_unfold(
                (self.clone(), start),
                move |(input, offset)| async move {
                    if offset >= end {
                        return Ok(None);
                    }
                    let next = offset.saturating_add(WINDOW - offset % WINDOW).min(end);
                    let bytes = input.read(offset..next).await.map_err(|error| {
                        let _ = input.failed.try_send(error);
                        std::io::Error::other("remote media unavailable")
                    })?;
                    Ok::<_, std::io::Error>(Some((bytes, (input, next))))
                },
            ))
        };
        response.body(body).expect("valid byte range headers")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::routing::get;
    use prism_storage::{S3Config, S3Credentials};

    #[tokio::test]
    async fn private_ranges_validate_before_reading_and_fail_closed_on_bad_storage() {
        let upstream = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let driver = S3Driver::new(S3Config {
            endpoint_url: Some(format!("http://{}", upstream.local_addr().unwrap())),
            presign_public_endpoint_url: None,
            region: "us-east-1".into(),
            bucket: "media".into(),
            root_prefix: RelPath::root(),
            path_style: true,
            credentials: S3Credentials {
                access_key_id: "test".into(),
                secret_access_key: "test".into(),
            },
        });
        let file = RemoteFile::Raw(driver, RelPath::parse("private.mkv").unwrap());
        let TranscodeInput::Loopback { url, serve } = loopback(file, 10_000_000).await.unwrap()
        else {
            unreachable!()
        };
        let server = tokio::spawn(serve);
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let wrong = format!("{}/other", url.rsplit_once('/').unwrap().0);
        assert_eq!(client.get(wrong).send().await.unwrap().status(), 404);
        assert_eq!(client.post(&url).send().await.unwrap().status(), 404);
        let info = client
            .head(&url)
            .header(header::RANGE, "bytes=1-")
            .send()
            .await
            .unwrap();
        assert_eq!(info.status(), 206);
        assert_eq!(info.headers()[header::CONTENT_LENGTH], "9999999");
        assert_eq!(
            info.headers()[header::CONTENT_RANGE],
            "bytes 1-9999999/10000000"
        );
        assert_eq!(info.headers()[header::ACCEPT_RANGES], "bytes");
        for range in [
            "bad",
            "bytes=1-0",
            "bytes=-0",
            "bytes=10000000-",
            "bytes=1-2,4-6",
            "bytes=18446744073709551615-",
        ] {
            let result = client
                .get(&url)
                .header(header::RANGE, range)
                .send()
                .await
                .unwrap();
            assert_eq!(result.status(), 416, "{range}");
            assert_eq!(result.headers()[header::CONTENT_RANGE], "bytes */10000000");
        }
        let app = axum::Router::new().fallback(get(|headers: axum::http::HeaderMap| async move {
            if headers[header::RANGE] == "bytes=9999998-9999999" {
                (
                    StatusCode::PARTIAL_CONTENT,
                    [(header::CONTENT_RANGE, "bytes 9999998-9999999/10000000")],
                    "ok",
                )
                    .into_response()
            } else {
                "server ignored range".into_response()
            }
        }));
        let mock = tokio::spawn(async move { axum::serve(upstream, app).await.unwrap() });
        let tail = client
            .get(&url)
            .header(header::RANGE, "bytes=-2")
            .send()
            .await
            .unwrap();
        assert_eq!(tail.status(), 206);
        assert_eq!(tail.text().await.unwrap(), "ok");
        let response = client
            .get(&url)
            .header(header::RANGE, "bytes=0-1")
            .send()
            .await;
        if let Ok(response) = response {
            assert!(response.bytes().await.is_err());
        }
        let failure = tokio::time::timeout(Duration::from_secs(2), server)
            .await
            .unwrap()
            .unwrap()
            .unwrap_err();
        assert!(failure
            .to_string()
            .contains("remote media range read failed"));
        assert!(client.get(url).send().await.is_err());
        mock.abort();
        let _ = mock.await;
    }
}
