//! A media file, or a range of one, as a reply body that is read while it is sent. The reply starts
//! at once on a slow disk, holds one piece in memory, and stops reading when the client leaves.

use std::io;
use std::ops::Range;

use axum::body::Body;
use bytes::{BufMut, Bytes, BytesMut};
use futures::stream::{self, Stream, StreamExt, TryStreamExt};
use prism_core::{RelPath, Result};
use prism_db::repos::catalog::MediaFileJoinedRow;
use tokio::io::{AsyncRead, AsyncReadExt};

use crate::state::{ResolvedDriver, WorkerState};
use crate::transcode_input::RemoteFile;

const LOCAL_PIECE: u64 = 256 * 1024;
/// Each piece from S3 is a request.
const REMOTE_PIECE: u64 = 1024 * 1024;
/// Read from S3 before the reply starts, so a missing object or a wrong key is still an error reply.
const REMOTE_START: u64 = 64 * 1024;

pub(crate) async fn open(
    state: &WorkerState,
    file: &MediaFileJoinedRow,
    driver: ResolvedDriver,
    range: Range<u64>,
) -> Result<Body> {
    let file_id = file.id;
    let pieces = match driver {
        ResolvedDriver::Local(local) => {
            let path = RelPath::parse(&file.storage_key)?;
            let source = local.open_range(&path, &range).await?;
            local_pieces(source, range.end - range.start).boxed()
        }
        ResolvedDriver::S3(s3) => {
            let (source, _) = RemoteFile::open(state, file, s3).await?;
            remote_pieces(source, range).await?.boxed()
        }
    };
    Ok(Body::from_stream(pieces.inspect_err(move |error| {
        tracing::warn!(%file_id, %error, "a file reply ended early");
    })))
}

fn local_pieces(
    source: impl AsyncRead + Unpin + Send + 'static,
    length: u64,
) -> impl Stream<Item = io::Result<Bytes>> {
    stream::try_unfold((source, length), |(mut source, left)| async move {
        if left == 0 {
            return Ok(None);
        }
        let size = left.min(LOCAL_PIECE) as usize;
        let mut piece = BytesMut::with_capacity(size).limit(size);
        let read = source.read_buf(&mut piece).await?;
        if read == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        Ok(Some((
            piece.into_inner().freeze(),
            (source, left - read as u64),
        )))
    })
}

async fn remote_pieces(
    source: RemoteFile,
    range: Range<u64>,
) -> Result<impl Stream<Item = io::Result<Bytes>>> {
    let next = move |offset: u64, size: u64| (offset + size - offset % size).min(range.end);
    let begun = if range.end - range.start <= REMOTE_PIECE {
        range.end
    } else {
        next(range.start, REMOTE_START)
    };
    let first = source.read(range.start..begun).await?;
    let rest = stream::try_unfold((source, begun), move |(source, offset)| async move {
        if offset >= range.end {
            return Ok(None);
        }
        let until = next(offset, REMOTE_PIECE);
        let piece = source.read(offset..until).await;
        let piece = piece.map_err(|error| io::Error::other(error.error_code()))?;
        Ok(Some((piece, (source, until))))
    });
    Ok(stream::once(std::future::ready(Ok(first))).chain(rest))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;
    use tokio::io::AsyncWriteExt;

    /// The disk side of a file that is read as slowly as the test likes, and the reply to a client.
    async fn slow_reply(length: u64) -> (tokio::io::DuplexStream, reqwest::Response) {
        let (disk, source) = tokio::io::duplex(1024);
        let source = Arc::new(Mutex::new(Some(source)));
        let app = axum::Router::new().fallback(move || {
            let source = source.lock().unwrap().take().unwrap();
            let body = Body::from_stream(local_pieces(source, length));
            std::future::ready(([("content-length", length.to_string())], body))
        });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let reply = tokio::time::timeout(Duration::from_secs(60), reqwest::get(url))
            .await
            .expect("the reply waited for the disk")
            .unwrap();
        (disk, reply)
    }

    #[tokio::test]
    async fn a_slow_disk_delays_neither_the_reply_nor_the_bytes_it_has_read() {
        let (mut disk, mut reply) = slow_reply(9).await;
        assert_eq!(reply.content_length(), Some(9));
        for word in ["one", "two", "end and more"] {
            disk.write_all(word.as_bytes()).await.unwrap();
            let mut got = Vec::new();
            while got.len() < 3 {
                got.extend(reply.chunk().await.unwrap().unwrap());
            }
            assert_eq!(got, &word.as_bytes()[..3]);
        }
        assert!(reply.chunk().await.unwrap().is_none());
    }

    #[tokio::test]
    async fn a_file_that_shrinks_breaks_the_reply_and_a_client_that_leaves_ends_the_read() {
        let (mut disk, mut reply) = slow_reply(9).await;
        disk.write_all(b"half").await.unwrap();
        drop(disk);
        let mut outcome = Ok(Some(Bytes::new()));
        while let Ok(Some(_)) = outcome {
            outcome = reply.chunk().await;
        }
        assert!(outcome.is_err(), "a short file looked complete");

        let (mut disk, reply) = slow_reply(1 << 30).await;
        drop(reply);
        let left = async { while disk.write_all(&[0; 1024]).await.is_ok() {} };
        tokio::time::timeout(Duration::from_secs(60), left)
            .await
            .expect("the file is still being read");
    }
}
