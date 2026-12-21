use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

use prism_transcode::{
    AudioCodec, TranscodeInput, TranscodeManager, TranscodePlan, TranscodeRequest, VideoCodec,
};
use tokio::io::AsyncReadExt;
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
        let result = timeout(Duration::from_secs(1), socket.read(&mut [0]))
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
    let path = dir.join("movie.mp4");
    let result = Command::new("ffmpeg")
        .args(["-loglevel", "error", "-nostdin", "-f", "lavfi", "-i"])
        .arg("testsrc2=size=160x90:rate=10:duration=1")
        .args(["-c:v", "libx264", "-pix_fmt", "yuv420p"])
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
    timeout(Duration::from_secs(5), async {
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
    job.plan = TranscodePlan::video(None, VideoCodec::H264, AudioCodec::Aac, false);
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
    timeout(Duration::from_secs(5), async {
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
    let cleaned = timeout(Duration::from_secs(2), async {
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
    timeout(Duration::from_secs(5), connected)
        .await
        .unwrap()
        .unwrap();
    task.abort();
    assert!(task.await.unwrap_err().is_cancelled());
    timeout(Duration::from_secs(2), async {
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
    timeout(Duration::from_secs(5), connected)
        .await
        .unwrap()
        .unwrap();
    timeout(Duration::from_secs(2), async {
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
    timeout(Duration::from_secs(2), async {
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
    let output = manager.start_session(job).await.unwrap().publish().unwrap();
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
        assert!(manager
            .resolve_segment_path(session_id, invalid, None)
            .await
            .is_err());
    }
    let index = manager
        .resolve_segment_path(session_id, "index.m3u8", None)
        .await
        .unwrap();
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
    assert!(source.is_file() && !output.exists());
    assert!(manager.active_sessions().await.is_empty());
}

#[tokio::test]
async fn reads_extend_idle_deadline_then_release_scratch() {
    let dir = tempfile::tempdir().unwrap();
    let manager =
        TranscodeManager::new(dir.path().into()).with_idle_timeout(Duration::from_secs(2));
    let source = clip(dir.path());
    let job = request(TranscodeInput::Local(source.clone()));
    let session_id = job.session_id;
    let output = manager.start_session(job).await.unwrap().publish().unwrap();
    for asset in ["index.m3u8", "init.mp4", "seg_00000.m4s"] {
        sleep(Duration::from_millis(800)).await;
        assert!(manager
            .resolve_segment_path(session_id, asset, None)
            .await
            .unwrap()
            .is_file());
    }
    timeout(Duration::from_secs(4), async {
        while !manager.active_sessions().await.is_empty() {
            sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("untouched transcode should expire");
    assert!(source.is_file() && !output.exists());
    assert!(manager
        .resolve_segment_path(session_id, "index.m3u8", None)
        .await
        .is_err());
}
