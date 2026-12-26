//! Shutdown drops a running job. Whatever FFmpeg or ffprobe it was waiting for must end with it,
//! even one stuck reading a slow mount.
#![cfg(unix)]

use std::future::Future;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use prism_media::{generate_trickplay_for_local_file, intro, keyframes, probe};

fn alive(pid: &str) -> bool {
    Command::new("kill")
        .args(["-0", pid])
        .stderr(Stdio::null())
        .status()
        .unwrap()
        .success()
}

/// Drops `work` once its tool is running, and returns whether the tool outlived it.
async fn outlives<T>(work: impl Future<Output = T>, started: &Path) -> bool {
    let running = async {
        loop {
            match std::fs::read_to_string(started) {
                Ok(pid) if pid.ends_with('\n') => return pid.trim().to_owned(),
                _ => tokio::time::sleep(Duration::from_millis(10)).await,
            }
        }
    };
    let pid = tokio::select! {
        _ = work => panic!("the tool ended by itself"),
        pid = tokio::time::timeout(Duration::from_secs(60), running) => pid.expect("the tool to start"),
    };
    std::fs::remove_file(started).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while alive(&pid) {
        if Instant::now() > deadline {
            let _ = Command::new("kill").args(["-9", &pid]).status();
            return true;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    false
}

#[tokio::test]
async fn dropping_a_job_ends_the_tool_it_was_waiting_for() {
    let temp = tempfile::tempdir().unwrap();
    let started = temp.path().join("started");
    for tool in ["ffmpeg", "ffprobe"] {
        let path = temp.path().join(tool);
        let script = format!(
            "#!/bin/sh\necho $$ > '{}'\nexec sleep 600\n",
            started.display()
        );
        std::fs::write(&path, script).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    std::env::set_var("PRISM_MEDIA_TOOLS_DIR", temp.path());
    let video = temp.path().join("film.mkv");
    let previews = temp.path().join("previews");

    let mut left = Vec::new();
    if outlives(probe::probe_local_file(&video), &started).await {
        left.push("probe");
    }
    if outlives(intro::probe_chapters(&video), &started).await {
        left.push("chapters");
    }
    if outlives(intro::decode_mono_pcm(&video, 0, 60_000), &started).await {
        left.push("intro audio");
    }
    if outlives(keyframes::grab_gray_frame(&video, 0), &started).await {
        left.push("keyframe");
    }
    if outlives(
        generate_trickplay_for_local_file(&video, &previews, "film", 60_000, "film.jpg"),
        &started,
    )
    .await
    {
        left.push("previews");
    }
    assert!(left.is_empty(), "still running: {left:?}");
}
