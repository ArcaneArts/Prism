use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use prism_transcode::{TranscodeManager, TranscodeMode, TranscodeRequest};
use tokio::time::{sleep, timeout};

fn request(input_path: PathBuf, staged: bool) -> TranscodeRequest {
    TranscodeRequest {
        session_id: prism_core::new_id(),
        input_path,
        cleanup_input_on_stop: staged,
        mode: TranscodeMode::Remux,
        start_position_ms: None,
        max_bitrate_bps: None,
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

#[tokio::test]
async fn failed_start_removes_decrypted_input_and_output_but_not_originals() {
    let dir = tempfile::tempdir().unwrap();
    let manager = TranscodeManager::new(dir.path().into());
    for staged in [false, true] {
        let path = dir.path().join("private-filename.mkv");
        std::fs::write(&path, b"not media").unwrap();
        let job = request(path.clone(), staged);
        let output = dir.path().join(job.session_id.to_string());
        let error = manager.start_session(job).await.unwrap_err().to_string();
        assert!(!error.contains("private-filename"), "{error}");
        assert!(manager.active_sessions().await.is_empty());
        assert!(!output.exists());
        assert_eq!(path.exists(), !staged, "staged={staged}");
    }
}

#[tokio::test]
async fn empty_playlist_is_not_playable() {
    let dir = tempfile::tempdir().unwrap();
    let manager = TranscodeManager::new(dir.path().into());
    let mut job = request(clip(dir.path()), false);
    job.mode = TranscodeMode::FullVideo;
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
    tokio::task::JoinHandle<prism_core::Result<PathBuf>>,
) {
    let pipe = manager.base_dir().join("blocked.mp4");
    assert!(Command::new("mkfifo")
        .arg(&pipe)
        .status()
        .unwrap()
        .success());
    let job = request(pipe.clone(), true);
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
        while !manager.active_sessions().await.is_empty() || output.exists() || pipe.exists() {
            sleep(Duration::from_millis(10)).await;
        }
    })
    .await;
    manager.shutdown_all().await;
    cleaned.expect("cancelled startup left a running job or private scratch files");
}

#[cfg(unix)]
#[tokio::test]
async fn shutdown_interrupts_open_and_prevents_late_starts() {
    let dir = tempfile::tempdir().unwrap();
    let manager = TranscodeManager::new(dir.path().into());
    let (pipe, output, task) = blocked_open(&manager).await;
    let session_id = manager.active_sessions().await[0].0;
    timeout(Duration::from_secs(2), async {
        tokio::join!(manager.shutdown_all(), manager.stop_session(session_id));
        assert!(task.await.unwrap().is_err());
    })
    .await
    .expect("shutdown must not wait for the startup timeout");
    assert!(!pipe.exists() && !output.exists());
    let staged = clip(dir.path());
    assert!(manager
        .start_session(request(staged.clone(), true))
        .await
        .is_err());
    assert!(!staged.exists());
    assert!(manager.active_sessions().await.is_empty());
}

#[tokio::test]
async fn failed_directory_creation_does_not_remove_existing_files() {
    let dir = tempfile::tempdir().unwrap();
    let manager = TranscodeManager::new(dir.path().into());
    let staged = clip(dir.path());
    let job = request(staged.clone(), true);
    let occupied = dir.path().join(job.session_id.to_string());
    std::fs::create_dir(&occupied).unwrap();
    std::fs::write(occupied.join("keep"), b"untouched").unwrap();
    assert!(manager.start_session(job).await.is_err());
    assert_eq!(std::fs::read(occupied.join("keep")).unwrap(), b"untouched");
    assert!(!staged.exists());
    assert!(manager.active_sessions().await.is_empty());
}

#[tokio::test]
async fn finished_output_decodes_until_stop_and_duplicate_open_cannot_replace_it() {
    let dir = tempfile::tempdir().unwrap();
    let manager = TranscodeManager::new(dir.path().into());
    let source = clip(dir.path());
    let job = request(source.clone(), false);
    let session_id = job.session_id;
    let output = manager.start_session(job.clone()).await.unwrap();
    assert!(manager.start_session(job).await.is_err());
    for invalid in [
        "seg_00000.m4s.tmp",
        "../movie.mp4",
        "index.m3u8.tmp",
        "secret",
    ] {
        assert!(manager
            .resolve_segment_path(session_id, invalid)
            .await
            .is_err());
    }
    let index = manager
        .resolve_segment_path(session_id, "index.m3u8")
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
    let staged = clip(dir.path());
    let job = request(staged.clone(), true);
    let session_id = job.session_id;
    let output = manager.start_session(job).await.unwrap();
    for asset in ["index.m3u8", "init.mp4", "seg_00000.m4s"] {
        sleep(Duration::from_millis(800)).await;
        assert!(manager
            .resolve_segment_path(session_id, asset)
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
    assert!(!staged.exists() && !output.exists());
    assert!(manager
        .resolve_segment_path(session_id, "index.m3u8")
        .await
        .is_err());
}
