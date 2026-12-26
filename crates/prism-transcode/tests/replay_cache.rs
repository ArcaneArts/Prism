use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use prism_core::TranscodeSettings;
use prism_transcode::{TranscodeInput, TranscodeManager, TranscodePlan, TranscodeRequest};
use tokio::time::{advance, pause, resume, sleep, timeout};
use uuid::Uuid;

const MIB: u64 = 1024 * 1024;

fn fixture(root: &Path, seconds: u32) -> PathBuf {
    let source = root.join("movie.mp4");
    assert!(Command::new("ffmpeg")
        .args(["-nostdin", "-v", "error", "-f", "lavfi", "-i"])
        .arg(format!("testsrc2=size=864x486:rate=24:duration={seconds}"))
        .args(["-c:v", "libx264", "-preset", "ultrafast", "-crf", "0"])
        .arg(&source)
        .status()
        .unwrap()
        .success());
    source
}

async fn replay(manager: &TranscodeManager, source: &Path, limit: u64) -> (Uuid, PathBuf) {
    let session_id = prism_core::new_id();
    let job = TranscodeRequest {
        session_id,
        settings: TranscodeSettings {
            temp_cache_max_mb: limit,
            ..Default::default()
        },
        input: TranscodeInput::Local(source.into()),
        plan: TranscodePlan::remux(None),
        start_position_ms: None,
    };
    let output = manager.start_session(job).await.unwrap().publish().unwrap();
    let playlist = std::fs::read_to_string(output.join("index.m3u8")).unwrap();
    assert!(playlist.contains("#EXT-X-ENDLIST"));
    (session_id, output)
}

fn bytes(output: &Path) -> u64 {
    std::fs::read_dir(output)
        .unwrap()
        .map(|entry| entry.unwrap().metadata().unwrap().len())
        .sum()
}

async fn elapse(seconds: u64) {
    pause();
    advance(Duration::from_secs(seconds)).await;
    resume();
    tokio::task::yield_now().await;
}

async fn removed(output: &Path) {
    timeout(Duration::from_secs(10), async {
        while output.exists() {
            sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("over-budget idle replay was not removed");
}

#[tokio::test]
async fn pressure_removes_only_the_least_recently_read_idle_replay() {
    let root = tempfile::tempdir().unwrap();
    let manager = TranscodeManager::new(root.path().join("cache"));
    let source = fixture(root.path(), 1);
    let (first, first_dir) = replay(&manager, &source, 2).await;
    let (second, second_dir) = replay(&manager, &source, 2).await;
    let (_, third_dir) = replay(&manager, &source, 2).await;
    let kept = bytes(&first_dir) + bytes(&third_dir);
    let total = kept + bytes(&second_dir);
    println!("{total} bytes in three replays, {kept} in two");
    assert!(total > 2 * MIB && kept <= 2 * MIB);
    elapse(40).await;
    assert!(first_dir.exists() && second_dir.exists() && third_dir.exists());
    manager
        .read_asset(first, "seg_00000.m4s", None)
        .await
        .unwrap();
    assert!(manager.read_asset(second, "secret", None).await.is_err());
    elapse(21).await;
    removed(&second_dir).await;
    elapse(80).await;
    assert!(first_dir.exists() && third_dir.exists());
    assert_eq!(manager.active_sessions().await.len(), 2);
    manager.shutdown_all().await;
    assert!(source.is_file() && manager.base_dir().read_dir().unwrap().next().is_none());
}

#[tokio::test]
async fn new_budget_trims_an_already_idle_replay_without_waiting_for_another_read() {
    let root = tempfile::tempdir().unwrap();
    let manager = TranscodeManager::new(root.path().join("cache"));
    let source = fixture(root.path(), 1);
    let (_, old) = replay(&manager, &source, 4096).await;
    elapse(90).await;
    assert!(old.is_dir());
    let (_, fresh) = replay(&manager, &source, 1).await;
    assert!(bytes(&fresh) <= MIB);
    removed(&old).await;
    assert!(fresh.is_dir());
    manager.shutdown_all().await;
}

#[tokio::test]
async fn fast_remux_checks_the_output_limit_before_replay() {
    let root = tempfile::tempdir().unwrap();
    let manager = TranscodeManager::new(root.path().join("cache"));
    let source = fixture(root.path(), 2);
    let original = std::fs::read(&source).unwrap();
    let job = |limit| TranscodeRequest {
        session_id: prism_core::new_id(),
        settings: TranscodeSettings {
            max_concurrent_transcodes: 1,
            max_output_mib: limit,
            ..Default::default()
        },
        input: TranscodeInput::Local(source.clone()),
        plan: TranscodePlan::remux(None),
        start_position_ms: None,
    };
    let first = manager
        .start_session(job(2))
        .await
        .unwrap()
        .publish()
        .unwrap();
    let total = bytes(&first);
    assert!(total > MIB && total < 2 * MIB);
    let error = manager.start_session(job(1)).await.unwrap_err();
    assert!(error.to_string().contains("1 MiB"), "{error}");
    assert_eq!(manager.active_sessions().await.len(), 1);
    assert_eq!(manager.base_dir().read_dir().unwrap().count(), 1);
    assert_eq!(bytes(&first), total);
    manager.start_session(job(0)).await.unwrap().cancel().await;
    manager.shutdown_all().await;
    assert_eq!(std::fs::read(source).unwrap(), original);
    assert!(manager.base_dir().read_dir().unwrap().next().is_none());
}

#[tokio::test]
async fn oversized_replay_stays_available_until_reads_stop() {
    let root = tempfile::tempdir().unwrap();
    let manager = TranscodeManager::new(root.path().join("cache"));
    let source = fixture(root.path(), 2);
    let (session, output) = replay(&manager, &source, 1).await;
    assert!(bytes(&output) > MIB);
    for asset in ["index.m3u8", "init.mp4", "seg_00000.m4s"] {
        elapse(50).await;
        let bytes = manager.read_asset(session, asset, None).await.unwrap();
        assert_eq!(bytes, std::fs::read(output.join(asset)).unwrap());
    }
    elapse(61).await;
    removed(&output).await;
    assert!(source.is_file());
    manager.shutdown_all().await;
}
