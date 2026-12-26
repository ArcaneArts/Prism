#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::process::{Command, Stdio};
use std::time::Duration;

use tokio::time::{sleep, timeout};

#[tokio::test]
async fn an_abandoned_encoder_check_ends_its_ffmpeg() {
    let temp = tempfile::tempdir().unwrap();
    let started = temp.path().join("started");
    let ffmpeg = temp.path().join("ffmpeg");
    let script = format!(
        "#!/bin/sh\necho $$ > '{}'\nexec sleep 600\n",
        started.display()
    );
    std::fs::write(&ffmpeg, script).unwrap();
    std::fs::set_permissions(&ffmpeg, std::fs::Permissions::from_mode(0o700)).unwrap();
    std::env::set_var("PRISM_MEDIA_TOOLS_DIR", temp.path());

    let running = async {
        loop {
            match std::fs::read_to_string(&started) {
                Ok(pid) if pid.ends_with('\n') => return pid.trim().to_owned(),
                _ => sleep(Duration::from_millis(10)).await,
            }
        }
    };
    let pid = tokio::select! {
        _ = prism_transcode::detect_hwaccel_backends() => panic!("the check ended by itself"),
        pid = timeout(Duration::from_secs(60), running) => pid.expect("FFmpeg to start"),
    };
    let ended = timeout(Duration::from_secs(5), async {
        while Command::new("kill")
            .args(["-0", &pid])
            .stderr(Stdio::null())
            .status()
            .unwrap()
            .success()
        {
            sleep(Duration::from_millis(10)).await;
        }
    })
    .await;
    if ended.is_err() {
        let _ = Command::new("kill").args(["-9", &pid]).status();
    }
    assert!(ended.is_ok(), "FFmpeg is still running");
}
