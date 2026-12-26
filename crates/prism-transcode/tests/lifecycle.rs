use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

use prism_transcode::session::TranscodeStatus;
use prism_transcode::{
    AudioCodec, TranscodeInput, TranscodeManager, TranscodePlan, TranscodeRequest, VideoCodec,
};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{oneshot, Barrier};
use tokio::task::JoinSet;
use tokio::time::{sleep, timeout};

fn request(input: TranscodeInput) -> TranscodeRequest {
    TranscodeRequest {
        session_id: prism_core::new_id(),
        settings: Default::default(),
        input,
        plan: TranscodePlan::remux(None),
        start_position_ms: None,
    }
}

async fn remote_input(
    response: impl std::future::Future<Output = prism_core::Result<()>> + Send + 'static,
) -> (
    TranscodeRequest,
    std::net::SocketAddr,
    oneshot::Receiver<()>,
) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let (signal, connected) = oneshot::channel();
    let job = request(TranscodeInput::Loopback {
        url: format!("http://{address}/private-token"),
        serve: Box::pin(async move {
            let (_socket, _) = listener.accept().await.unwrap();
            let _ = signal.send(());
            response.await
        }),
    });
    (job, address, connected)
}

async fn blocked_remote() -> (
    TranscodeRequest,
    std::net::SocketAddr,
    oneshot::Receiver<()>,
) {
    remote_input(std::future::pending()).await
}

async fn assert_input_closed(address: std::net::SocketAddr) {
    if let Ok(mut socket) = TcpStream::connect(address).await {
        let result = timeout(Duration::from_secs(10), socket.read(&mut [0]))
            .await
            .expect("connection remained open after input was dropped");
        match result {
            Ok(count) => assert_eq!(count, 0),
            Err(error) => assert_eq!(error.kind(), std::io::ErrorKind::ConnectionReset),
        }
        assert!(TcpStream::connect(address).await.is_err());
    }
}

fn clip(dir: &Path) -> PathBuf {
    movie(dir.join("movie.mp4"), 1, &["-pix_fmt", "yuv420p"])
}

fn faststart_movie(dir: &Path) -> PathBuf {
    movie(
        dir.join("private-movie.mp4"),
        24,
        &["-g", "20", "-bf", "0", "-movflags", "+faststart"],
    )
}

fn movie(path: PathBuf, seconds: u32, args: &[&str]) -> PathBuf {
    let result = Command::new("ffmpeg")
        .args(["-loglevel", "error", "-nostdin", "-f", "lavfi", "-i"])
        .arg(format!("testsrc2=size=160x90:rate=10:duration={seconds}"))
        .args(["-c:v", "libx264"])
        .args(args)
        .arg(&path)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    path
}

async fn interrupted_input(
    source: PathBuf,
) -> (TranscodeRequest, std::net::SocketAddr, oneshot::Sender<()>) {
    let bytes = std::fs::read(source).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let (finish, paused) = oneshot::channel();
    let mut job = request(TranscodeInput::Loopback {
        url: format!("http://{address}/private-token"),
        serve: Box::pin(async move {
            let (socket, _) = listener.accept().await.unwrap();
            let mut reader = BufReader::new(socket);
            let mut line = String::new();
            while reader.read_line(&mut line).await.unwrap() > 2 {
                line.clear();
            }
            let mut socket = reader.into_inner();
            let header = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                bytes.len()
            );
            socket.write_all(header.as_bytes()).await.unwrap();
            let (first, last) = bytes.split_at(bytes.len() * 2 / 3);
            socket.write_all(first).await.unwrap();
            if paused.await.is_ok() {
                socket.write_all(last).await.unwrap();
            }
            socket.shutdown().await.unwrap();
            std::future::pending().await
        }),
    });
    job.settings.max_concurrent_transcodes = 1;
    job.settings.hls_segment_duration_secs = 2;
    (job, address, finish)
}

async fn assert_reaped(manager: &TranscodeManager, output: &Path) {
    timeout(Duration::from_secs(10), async {
        while !manager.active_sessions().await.is_empty() {
            sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("an incomplete stream must not remain available for replay");
    assert!(!output.exists());
    let mut next = request(TranscodeInput::Local(clip(manager.base_dir())));
    next.settings.max_concurrent_transcodes = 1;
    manager.start_session(next).await.unwrap().cancel().await;
}

#[tokio::test]
async fn incomplete_movie_cannot_publish_a_shorter_endlist() {
    let dir = tempfile::tempdir().unwrap();
    let source = faststart_movie(dir.path());
    let probe = Command::new("ffprobe")
        .args(["-v", "error", "-show_entries", "packet=pos"])
        .args(["-of", "csv=p=0"])
        .arg(&source)
        .output()
        .unwrap();
    assert!(probe.status.success());
    let positions = String::from_utf8(probe.stdout).unwrap();
    let offset: usize = positions.lines().nth(160).unwrap().parse().unwrap();
    let original = std::fs::read(source).unwrap();
    for end in [offset - 1, offset] {
        assert_incomplete_input(&original[..end]).await;
    }
}

async fn assert_incomplete_input(partial: &[u8]) {
    let dir = tempfile::tempdir().unwrap();
    let manager = TranscodeManager::new(dir.path().into());
    let path = dir.path().join("unfinished.mp4");
    std::fs::write(&path, partial).unwrap();
    let mut job = request(TranscodeInput::Local(path.clone()));
    job.settings.max_concurrent_transcodes = 1;
    let output = dir.path().join(job.session_id.to_string());
    match manager.start_session(job).await {
        Ok(open) => assert_eq!(open.publish().unwrap(), output),
        Err(error) => {
            let reason = error.to_string();
            assert!(reason.contains("damaged media input"), "{reason}");
            assert!(!reason.contains("unfinished.mp4"), "{reason}");
        }
    }
    assert_reaped(&manager, &output).await;
    assert_eq!(std::fs::read(path).unwrap(), partial);
}

#[tokio::test]
async fn unfinished_segment_over_limit_releases_the_remote_input_and_slot() {
    let dir = tempfile::tempdir().unwrap();
    let manager = TranscodeManager::new(dir.path().into());
    let (mut job, address, connected) = blocked_remote().await;
    job.settings.max_concurrent_transcodes = 1;
    job.settings.max_output_mib = 1;
    let output = dir.path().join(job.session_id.to_string());
    let opener = manager.clone();
    let task = tokio::spawn(async move { opener.start_session(job).await });
    timeout(Duration::from_secs(10), connected)
        .await
        .unwrap()
        .unwrap();
    std::fs::write(output.join("seg_00000.m4s.tmp"), vec![0; 1024 * 1024 + 1]).unwrap();
    let error = timeout(Duration::from_secs(10), task)
        .await
        .unwrap()
        .unwrap()
        .unwrap_err();
    assert!(error.to_string().contains("1 MiB"), "{error}");
    assert_reaped(&manager, &output).await;
    assert_input_closed(address).await;
}

#[tokio::test]
async fn published_remote_remux_reaching_the_limit_cannot_be_replayed() {
    let dir = tempfile::tempdir().unwrap();
    let manager = TranscodeManager::new(dir.path().into());
    let source = movie(
        dir.path().join("larger.mp4"),
        24,
        &[
            "-g",
            "20",
            "-bf",
            "0",
            "-movflags",
            "+faststart",
            "-b:v",
            "460k",
            "-minrate",
            "460k",
            "-maxrate",
            "460k",
            "-bufsize",
            "460k",
            "-x264-params",
            "nal-hrd=cbr",
        ],
    );
    let (mut job, address, finish) = interrupted_input(source).await;
    job.settings.max_output_mib = 1;
    let pending = manager.start_session(job).await.unwrap();
    let status = pending.status.clone();
    let output = pending.publish().unwrap();
    assert!(output.join("seg_00000.m4s").is_file());
    finish.send(()).unwrap();
    assert_reaped(&manager, &output).await;
    assert_input_closed(address).await;
    assert!(status.failure().unwrap().0.contains("1 MiB"));
}

#[tokio::test]
async fn only_a_verified_replay_serves_the_end_marker() {
    let dir = tempfile::tempdir().unwrap();
    let manager = TranscodeManager::new(dir.path().into());
    let completed = request(TranscodeInput::Local(clip(dir.path())));
    let replay = completed.session_id;
    let output = manager
        .start_session(completed)
        .await
        .unwrap()
        .publish()
        .unwrap();
    let playlist = "index.m3u8";
    let full = std::fs::read(output.join(playlist)).unwrap();
    let open = full
        .trim_ascii_end()
        .strip_suffix(b"#EXT-X-ENDLIST")
        .unwrap();
    assert_eq!(
        manager.read_asset(replay, playlist, None).await.unwrap(),
        full
    );
    manager.stop_session(replay).await;

    // Serve the same bytes from an unverified job. Hold its input before
    // the first packet so FFmpeg cannot replace the playlist under test.
    let (job, address, connected) = blocked_remote().await;
    let session = job.session_id;
    let opener = manager.clone();
    let task = tokio::spawn(async move { opener.start_session(job).await });
    timeout(Duration::from_secs(10), connected)
        .await
        .unwrap()
        .unwrap();
    let pending = dir.path().join(session.to_string()).join(playlist);
    std::fs::write(&pending, &full).unwrap();
    assert_eq!(
        manager.read_asset(session, playlist, None).await.unwrap(),
        open
    );
    assert_eq!(std::fs::read(&pending).unwrap(), full);
    manager.stop_session(session).await;
    assert!(task.await.unwrap().is_err());
    assert!(!pending.exists());
    assert_input_closed(address).await;
}

#[tokio::test]
async fn lost_segment_invalidates_a_finished_stream() {
    damage_before_finish(|path| std::fs::remove_file(path).unwrap()).await;
    damage_before_finish(|path| {
        let file = std::fs::OpenOptions::new().write(true).open(path).unwrap();
        file.set_len(file.metadata().unwrap().len() - 1).unwrap();
    })
    .await;
}

async fn damage_before_finish(damage: impl FnOnce(&Path)) {
    let dir = tempfile::tempdir().unwrap();
    let manager = TranscodeManager::new(dir.path().into());
    let (job, address, finish) = interrupted_input(faststart_movie(dir.path())).await;
    let session = job.session_id;
    let pending = manager.start_session(job).await.unwrap();
    let status = pending.status.clone();
    let output = pending.publish().unwrap();
    assert!(status.failure().is_none());
    // Opening only guarantees the first fragment. Wait until the live
    // playlist actually advertises the fragment we are about to damage.
    timeout(Duration::from_secs(60), async {
        loop {
            let bytes = manager
                .read_asset(session, "index.m3u8", None)
                .await
                .unwrap();
            let index = std::str::from_utf8(&bytes).unwrap();
            assert!(!index.contains("#EXT-X-ENDLIST"));
            if index.lines().any(|line| line == "seg_00001.m4s") {
                break;
            }
            sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("second fragment was never published");
    let second = output.join("seg_00001.m4s");
    let bytes = manager
        .read_asset(session, "seg_00001.m4s", None)
        .await
        .unwrap();
    assert_eq!(bytes, std::fs::read(&second).unwrap());
    damage(&second);
    finish.send(()).unwrap();
    assert_reaped(&manager, &output).await;
    let (message, _) = status.failure().unwrap();
    assert!(message.contains("transcode disk"), "{message}");
    assert!(!message.contains("private-token"));
    manager.stop_session(session).await;
    assert_eq!(status.failure().unwrap().0, message);
    assert_input_closed(address).await;
}

#[tokio::test]
async fn stalled_input_releases_the_running_encoder_despite_playlist_reads() {
    let dir = tempfile::tempdir().unwrap();
    let manager = TranscodeManager::new(dir.path().into());
    let (job, address, mut finish) = interrupted_input(faststart_movie(dir.path())).await;
    let session = job.session_id;
    let pending = manager.start_session(job).await.unwrap();
    let status = pending.status.clone();
    let output = pending.publish().unwrap();
    let read_index = || manager.read_asset(session, "index.m3u8", None);
    let index = read_index().await.unwrap();
    let playlist = std::str::from_utf8(&index).unwrap();
    assert!(playlist.contains("seg_00000.m4s") && !playlist.contains("#EXT-X-ENDLIST"));
    let started = tokio::time::Instant::now();
    for _ in 0..7 {
        tokio::time::pause();
        tokio::time::advance(Duration::from_secs(30)).await;
        tokio::time::resume();
        if timeout(Duration::from_secs(1), finish.closed())
            .await
            .is_ok()
        {
            assert!(started.elapsed() >= Duration::from_secs(120));
            break;
        }
        let bytes = read_index().await.unwrap();
        assert!(bytes.starts_with(&index));
    }
    assert_reaped(&manager, &output).await;
    assert_input_closed(address).await;
    assert!(status.failure().unwrap().0.contains("no new segments"));
    assert!(finish.is_closed());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn simultaneous_starts_reserve_one_slot_until_stop_or_failure() {
    let dir = tempfile::tempdir().unwrap();
    let manager = TranscodeManager::new(dir.path().into());
    let barrier = Arc::new(Barrier::new(6));
    let mut starts = JoinSet::new();
    let mut inputs = Vec::new();
    for _ in 0..6 {
        let (mut job, address, connected) = blocked_remote().await;
        job.settings.max_concurrent_transcodes = 1;
        inputs.push((job.session_id, address, connected));
        let start = barrier.clone();
        let opener = manager.clone();
        starts.spawn(async move {
            start.wait().await;
            opener.start_session(job).await
        });
    }
    timeout(Duration::from_secs(10), async {
        for _ in 0..5 {
            assert!(matches!(
                starts.join_next().await.unwrap().unwrap(),
                Err(prism_core::PrismError::RateLimited(_))
            ));
        }
        let sessions = manager.active_sessions().await;
        assert_eq!(sessions.len(), 1);
        let winner = sessions[0].0;
        for (session, address, connected) in inputs {
            assert_eq!(connected.await.is_ok(), session == winner);
            if session == winner {
                manager.stop_session(session).await;
            }
            assert_input_closed(address).await;
        }
        assert!(starts.join_next().await.unwrap().unwrap().is_err());
    })
    .await
    .expect("only one FFmpeg process should reach its input");
    assert!(manager.active_sessions().await.is_empty());
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    let mut invalid = request(TranscodeInput::Local(dir.path().join("missing.mp4")));
    invalid.settings.max_concurrent_transcodes = 1;
    assert!(matches!(
        manager.start_session(invalid).await,
        Err(prism_core::PrismError::Transcode(_))
    ));
    let mut next = request(TranscodeInput::Local(clip(dir.path())));
    next.settings.max_concurrent_transcodes = 1;
    manager
        .start_session(next)
        .await
        .unwrap()
        .publish()
        .unwrap();
    manager.shutdown_all().await;
}

#[tokio::test]
async fn failed_start_releases_remote_input_and_output_but_not_originals() {
    let dir = tempfile::tempdir().unwrap();
    let manager = TranscodeManager::new(dir.path().into());
    let path = dir.path().join("private-filename.mkv");
    std::fs::write(&path, b"not media").unwrap();
    let (remote, address, _) =
        remote_input(async { Err(prism_core::PrismError::Transcode("input failed".into())) }).await;
    for job in [request(TranscodeInput::Local(path.clone())), remote] {
        let output = dir.path().join(job.session_id.to_string());
        let error = manager.start_session(job).await.unwrap_err().to_string();
        assert!(!error.contains("private-"), "{error}");
        assert!(manager.active_sessions().await.is_empty());
        assert!(!output.exists());
        assert_eq!(std::fs::read(&path).unwrap(), b"not media");
    }
    assert_input_closed(address).await;
}

#[tokio::test]
async fn empty_playlist_is_not_playable() {
    let dir = tempfile::tempdir().unwrap();
    let manager = TranscodeManager::new(dir.path().into());
    let mut job = request(TranscodeInput::Local(clip(dir.path())));
    job.plan = TranscodePlan::video(None, VideoCodec::H264, AudioCodec::Aac, false, None);
    job.start_position_ms = Some(90_000);
    let result = manager.start_session(job).await;
    manager.shutdown_all().await;
    assert!(result.is_err(), "a seek past EOF has no playable media");
}

#[cfg(unix)]
async fn blocked_open(
    manager: &TranscodeManager,
) -> (
    PathBuf,
    PathBuf,
    tokio::task::JoinHandle<prism_core::Result<prism_transcode::PendingOpen>>,
) {
    let pipe = manager.base_dir().join("blocked.mp4");
    assert!(Command::new("mkfifo")
        .arg(&pipe)
        .status()
        .unwrap()
        .success());
    let job = request(TranscodeInput::Local(pipe.clone()));
    let output = manager.base_dir().join(job.session_id.to_string());
    let opener = manager.clone();
    let task = tokio::spawn(async move { opener.start_session(job).await });
    timeout(Duration::from_secs(10), async {
        while manager.active_sessions().await.is_empty() || !output.exists() {
            sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    (pipe, output, task)
}

#[cfg(unix)]
#[tokio::test]
async fn cancelling_a_blocked_open_reaps_the_session() {
    let dir = tempfile::tempdir().unwrap();
    let manager = TranscodeManager::new(dir.path().into());
    let (pipe, output, task) = blocked_open(&manager).await;
    task.abort();
    assert!(task.await.unwrap_err().is_cancelled());
    let cleaned = timeout(Duration::from_secs(10), async {
        while !manager.active_sessions().await.is_empty() || output.exists() {
            sleep(Duration::from_millis(10)).await;
        }
    })
    .await;
    manager.shutdown_all().await;
    cleaned.expect("cancelled startup left a running job or private scratch files");
    assert!(pipe.exists());
}

#[tokio::test]
async fn cancelling_remote_start_closes_the_listener_and_socket() {
    let dir = tempfile::tempdir().unwrap();
    let manager = TranscodeManager::new(dir.path().into());
    let (job, address, connected) = blocked_remote().await;
    let session_id = job.session_id;
    let opener = manager.clone();
    let task = tokio::spawn(async move { opener.start_session(job).await });
    timeout(Duration::from_secs(10), connected)
        .await
        .unwrap()
        .unwrap();
    task.abort();
    assert!(task.await.unwrap_err().is_cancelled());
    timeout(Duration::from_secs(10), async {
        while dir.path().join(session_id.to_string()).exists()
            || TcpStream::connect(address).await.is_ok()
        {
            sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert!(manager.active_sessions().await.is_empty());
}

#[tokio::test]
async fn shutdown_interrupts_open_and_prevents_late_starts() {
    let dir = tempfile::tempdir().unwrap();
    let manager = TranscodeManager::new(dir.path().into());
    let (job, address, connected) = blocked_remote().await;
    let session_id = job.session_id;
    let output = dir.path().join(session_id.to_string());
    let opener = manager.clone();
    let task = tokio::spawn(async move { opener.start_session(job).await });
    timeout(Duration::from_secs(10), connected)
        .await
        .unwrap()
        .unwrap();
    timeout(Duration::from_secs(10), async {
        tokio::join!(manager.shutdown_all(), manager.stop_session(session_id));
        assert!(task.await.unwrap().is_err());
    })
    .await
    .expect("shutdown must not wait for the startup timeout");
    assert_input_closed(address).await;
    assert!(!output.exists());
    let (late, address, mut connected) = blocked_remote().await;
    assert!(manager.start_session(late).await.is_err());
    assert_eq!(
        connected.try_recv(),
        Err(oneshot::error::TryRecvError::Closed)
    );
    assert_input_closed(address).await;
    assert!(manager.active_sessions().await.is_empty());
}

#[tokio::test]
async fn failed_directory_creation_does_not_remove_existing_files() {
    let dir = tempfile::tempdir().unwrap();
    let manager = TranscodeManager::new(dir.path().into());
    let (job, address, mut connected) = blocked_remote().await;
    let occupied = dir.path().join(job.session_id.to_string());
    std::fs::create_dir(&occupied).unwrap();
    std::fs::write(occupied.join("keep"), b"untouched").unwrap();
    assert!(manager.start_session(job).await.is_err());
    assert_eq!(std::fs::read(occupied.join("keep")).unwrap(), b"untouched");
    assert_eq!(
        connected.try_recv(),
        Err(oneshot::error::TryRecvError::Closed)
    );
    assert_input_closed(address).await;
    assert!(manager.active_sessions().await.is_empty());
}

#[tokio::test]
async fn cancelling_a_ready_but_unpublished_open_removes_its_output() {
    let dir = tempfile::tempdir().unwrap();
    let manager = TranscodeManager::new(dir.path().into());
    let source = clip(dir.path());
    let job = request(TranscodeInput::Local(source.clone()));
    let output = dir.path().join(job.session_id.to_string());
    let pending = manager.start_session(job).await.unwrap();
    assert!(output.join("index.m3u8").is_file());
    drop(pending);
    timeout(Duration::from_secs(10), async {
        while output.exists() || !manager.active_sessions().await.is_empty() {
            sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("dropping an open after readiness should release its scratch");
    let pending = manager
        .start_session(request(TranscodeInput::Local(source.clone())))
        .await
        .unwrap();
    manager.shutdown_all().await;
    assert!(pending.publish().is_err());
    assert!(source.is_file());
}

#[tokio::test]
async fn finished_output_decodes_until_stop_and_duplicate_open_cannot_replace_it() {
    let dir = tempfile::tempdir().unwrap();
    let manager = TranscodeManager::new(dir.path().into());
    let source = clip(dir.path());
    let job = request(TranscodeInput::Local(source.clone()));
    let session_id = job.session_id;
    let pending = manager.start_session(job).await.unwrap();
    let status = pending.status.clone();
    let output = pending.publish().unwrap();
    let (mut duplicate, address, mut connected) = blocked_remote().await;
    duplicate.session_id = session_id;
    assert!(manager.start_session(duplicate).await.is_err());
    assert_eq!(
        connected.try_recv(),
        Err(oneshot::error::TryRecvError::Closed)
    );
    assert_input_closed(address).await;
    for invalid in [
        "seg_00000.m4s.tmp",
        "../movie.mp4",
        "index.m3u8.tmp",
        "secret",
    ] {
        assert!(manager.read_asset(session_id, invalid, None).await.is_err());
    }
    let index = output.join("index.m3u8");
    let bytes = manager
        .read_asset(session_id, "index.m3u8", None)
        .await
        .unwrap();
    assert_eq!(bytes, std::fs::read(&index).unwrap());
    let probe = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-count_frames",
            "-show_entries",
            "stream=nb_read_frames",
            "-of",
            "csv=p=0",
        ])
        .arg(&index)
        .output()
        .unwrap();
    assert!(
        probe.status.success(),
        "{}",
        String::from_utf8_lossy(&probe.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&probe.stdout).lines().next(),
        Some("10")
    );
    let decoded = Command::new("ffmpeg")
        .args(["-nostdin", "-v", "error", "-xerror", "-i"])
        .arg(index)
        .args(["-f", "null", "-"])
        .output()
        .unwrap();
    assert!(
        decoded.status.success() && decoded.stderr.is_empty(),
        "{}",
        String::from_utf8_lossy(&decoded.stderr)
    );
    manager.stop_session(session_id).await;
    manager.stop_session(session_id).await;
    // Someone stopped it, so a player must not take it for a stream that merely expired.
    assert!(status.failure().is_none() && !status.expired());
    assert!(source.is_file() && !output.exists());
    assert!(manager.active_sessions().await.is_empty());
}

#[tokio::test]
async fn reads_extend_idle_deadline_then_release_scratch() {
    let dir = tempfile::tempdir().unwrap();
    let manager = TranscodeManager::new(dir.path().into());
    let source = clip(dir.path());
    let mut job = request(TranscodeInput::Local(source.clone()));
    job.settings.idle_timeout_minutes = 1;
    let session_id = job.session_id;
    let pending = manager.start_session(job).await.unwrap();
    let status = pending.status.clone();
    let output = pending.publish().unwrap();
    for asset in ["index.m3u8", "init.mp4", "seg_00000.m4s"] {
        tokio::time::pause();
        tokio::time::advance(Duration::from_secs(40)).await;
        tokio::time::resume();
        let bytes = manager.read_asset(session_id, asset, None).await.unwrap();
        assert_eq!(bytes, std::fs::read(output.join(asset)).unwrap());
    }
    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(40)).await;
    tokio::time::resume();
    assert!(manager
        .read_asset(session_id, ".prism-hls", None)
        .await
        .is_err());
    assert!(output.is_dir() && !status.expired());
    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(21)).await;
    tokio::time::resume();
    timeout(Duration::from_secs(10), async {
        while !manager.active_sessions().await.is_empty() {
            sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("untouched transcode should expire");
    assert!(status.expired() && status.failure().is_none());
    assert!(source.is_file() && !output.exists());
    assert!(manager
        .read_asset(session_id, "index.m3u8", None)
        .await
        .is_err());
}

fn listed(playlist: &[u8]) -> u64 {
    let text = std::str::from_utf8(playlist).unwrap();
    text.lines()
        .filter(|line| line.starts_with("#EXTINF:"))
        .count() as u64
}

/// A conversion whose input has stopped arriving, and how many segments it got to.
async fn paused_conversion(
    dir: &Path,
    manager: &TranscodeManager,
) -> (uuid::Uuid, TranscodeStatus, u64, oneshot::Sender<()>) {
    let (mut job, _, finish) = interrupted_input(faststart_movie(dir)).await;
    job.settings.idle_timeout_minutes = 1;
    let session = job.session_id;
    let pending = manager.start_session(job).await.unwrap();
    let status = pending.status.clone();
    pending.publish().unwrap();
    let mut count = 0;
    loop {
        let index = manager.read_asset(session, "index.m3u8", None).await;
        let now = listed(&index.unwrap());
        if now > 1 && now == count {
            return (session, status, count, finish);
        }
        count = now;
        sleep(Duration::from_secs(1)).await;
    }
}

#[tokio::test]
async fn a_reload_waits_for_the_next_segment_without_counting_as_longer_use() {
    let dir = tempfile::tempdir().unwrap();
    let manager = TranscodeManager::new(dir.path().into());
    let (session, status, count, finish) = paused_conversion(dir.path(), &manager).await;
    let reload = |segment| manager.reload_asset(session, "index.m3u8", None, Some(segment));

    // A segment that is already listed only waits long enough to pick up others with it.
    let index = timeout(Duration::from_secs(5), reload(count - 1))
        .await
        .expect("a listed segment must not be waited for")
        .unwrap();
    assert_eq!(listed(&index), count);

    let next = reload(count);
    tokio::pin!(next);
    assert!(timeout(Duration::from_millis(1500), &mut next)
        .await
        .is_err());
    let [(_, idle)] = manager.active_sessions().await[..] else {
        panic!("one conversion");
    };
    assert!(idle >= Duration::from_millis(1400), "{idle:?}");
    finish.send(()).unwrap();
    let index = timeout(Duration::from_secs(5), next)
        .await
        .expect("the next segment ends the wait")
        .unwrap();
    assert!(listed(&index) > count && status.failure().is_none());

    // Once finished the playlist is complete, whatever the player asks for.
    timeout(Duration::from_secs(5), async {
        while !reload(count + 100)
            .await
            .unwrap()
            .ends_with(b"#EXT-X-ENDLIST\n")
        {}
    })
    .await
    .expect("a finished playlist must not be waited for");
    manager.shutdown_all().await;
}

#[tokio::test]
async fn a_conversion_holds_few_reloads_and_ends_them_when_it_ends() {
    let dir = tempfile::tempdir().unwrap();
    for end in ["stop", "shutdown", "failure"] {
        let root = dir.path().join(end);
        std::fs::create_dir(&root).unwrap();
        let manager = TranscodeManager::new(root.clone());
        let (session, status, count, finish) = paused_conversion(&root, &manager).await;
        let mut held = JoinSet::new();
        let reload = || {
            let manager = manager.clone();
            async move {
                manager
                    .reload_asset(session, "index.m3u8", None, Some(count + 100))
                    .await
            }
        };
        for _ in 0..4 {
            held.spawn(reload());
        }
        assert!(timeout(Duration::from_secs(1), held.join_next())
            .await
            .is_err());
        // Another one is answered as if it had not asked to wait.
        let extra = timeout(Duration::from_secs(4), reload()).await;
        assert_eq!(
            listed(&extra.expect("a fifth reload waited").unwrap()),
            count
        );
        // A player that goes away makes room.
        held.abort_all();
        while held.join_next().await.is_some() {}
        held.spawn(reload());
        assert!(timeout(Duration::from_secs(1), held.join_next())
            .await
            .is_err());
        let ended = async {
            let result = held.join_next().await.unwrap().unwrap();
            assert!(matches!(result, Err(prism_core::PrismError::NotFound(_))));
        };
        let ending = async {
            match end {
                "stop" => manager.stop_session(session).await,
                "shutdown" => manager.shutdown_all().await,
                _ => {
                    let segment = root.join(session.to_string()).join("seg_00001.m4s");
                    std::fs::remove_file(segment).unwrap();
                    finish.send(()).unwrap();
                }
            }
        };
        timeout(Duration::from_secs(6), async {
            tokio::join!(ended, ending)
        })
        .await
        .unwrap_or_else(|_| panic!("a reload outlived the {end}"));
        assert_eq!(status.failure().is_some(), end == "failure", "{end}");
        manager.shutdown_all().await;
    }
}
