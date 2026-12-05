use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant};

use prism_core::{PrismError, Result};
use tokio::process::{Child, Command};
use tokio::sync::Mutex;
use tracing::{info, warn};
use uuid::Uuid;

use crate::decision::TranscodeMode;
use crate::hwaccel::HwAccelBackend;

#[derive(Debug, Clone)]
pub struct TranscodeRequest {
    pub session_id: Uuid,
    pub input_path: PathBuf,
    pub cleanup_input_on_stop: bool,
    pub mode: TranscodeMode,
    pub start_position_ms: Option<i64>,
    pub max_bitrate_bps: Option<i64>,
}

struct ActiveTranscode {
    output_dir: PathBuf,
    cleanup_input_path: Option<PathBuf>,
    child: Child,
    last_accessed: Instant,
}

#[derive(Clone)]
pub struct TranscodeManager {
    base_dir: PathBuf,
    sessions: Arc<Mutex<HashMap<Uuid, ActiveTranscode>>>,
}

impl TranscodeManager {
    pub fn new(base_dir: PathBuf) -> Self {
        Self {
            base_dir,
            sessions: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub async fn start_session(&self, req: TranscodeRequest) -> Result<PathBuf> {
        let output_dir = self.base_dir.join(req.session_id.to_string());
        tokio::fs::create_dir_all(&output_dir)
            .await
            .map_err(|e| PrismError::Transcode(format!("create transcode dir failed: {e}")))?;

        let playlist_path = output_dir.join("index.m3u8");
        let seg_pattern = output_dir.join("seg_%05d.m4s");

        let mut cmd = Command::new("ffmpeg");
        cmd.arg("-y")
            .arg("-hide_banner")
            .arg("-loglevel")
            .arg("error");

        if let Some(start_ms) = req.start_position_ms.filter(|&ms| ms > 0) {
            let secs = (start_ms as f64) / 1000.0;
            cmd.arg("-ss").arg(format!("{secs:.3}"));
        }

        cmd.arg("-i").arg(&req.input_path);

        match req.mode {
            TranscodeMode::Remux => {
                cmd.arg("-c:v").arg("copy").arg("-c:a").arg("copy");
            }
            TranscodeMode::AudioOnly => {
                cmd.arg("-c:v")
                    .arg("copy")
                    .arg("-c:a")
                    .arg("aac")
                    .arg("-b:a")
                    .arg("192k")
                    .arg("-ac")
                    .arg("2");
            }
            TranscodeMode::FullVideo => {
                // Use reliable software libx264 (veryfast) for deterministic compatibility across
                // all resolutions/containers; HW accel encoder selection can be opted in via settings.
                let video_bitrate = req
                    .max_bitrate_bps
                    .map(|b| format!("{}k", (b / 1000).clamp(500, 12_000)))
                    .unwrap_or_else(|| "4000k".to_string());
                cmd.arg("-c:v")
                    .arg(HwAccelBackend::Software.h264_encoder_name())
                    .arg("-preset")
                    .arg("veryfast")
                    .arg("-pix_fmt")
                    .arg("yuv420p")
                    .arg("-b:v")
                    .arg(&video_bitrate)
                    .arg("-c:a")
                    .arg("aac")
                    .arg("-b:a")
                    .arg("160k")
                    .arg("-ac")
                    .arg("2");
            }
        }

        cmd.arg("-f")
            .arg("hls")
            .arg("-hls_time")
            .arg("4")
            .arg("-hls_list_size")
            .arg("0")
            .arg("-hls_playlist_type")
            .arg("event")
            .arg("-hls_segment_type")
            .arg("fmp4")
            .arg("-hls_fmp4_init_filename")
            .arg("init.mp4")
            .arg("-hls_segment_filename")
            .arg(&seg_pattern)
            .arg(&playlist_path)
            .stdout(Stdio::null())
            .stderr(Stdio::piped());

        info!(session_id = %req.session_id, mode = ?req.mode, "starting FFmpeg fMP4 HLS session");
        let child = cmd
            .spawn()
            .map_err(|e| PrismError::Transcode(format!("failed to spawn ffmpeg: {e}")))?;

        let cleanup_input_path = if req.cleanup_input_on_stop {
            Some(req.input_path.clone())
        } else {
            None
        };

        {
            let mut map = self.sessions.lock().await;
            map.insert(
                req.session_id,
                ActiveTranscode {
                    output_dir: output_dir.clone(),
                    cleanup_input_path,
                    child,
                    last_accessed: Instant::now(),
                },
            );
        }

        // Wait until index.m3u8 and init.mp4 appear (up to 15s) so client never hits 404 on start.
        let deadline = Instant::now() + Duration::from_secs(15);
        while Instant::now() < deadline {
            if playlist_path.exists() && output_dir.join("init.mp4").exists() {
                return Ok(output_dir);
            }
            {
                let mut map = self.sessions.lock().await;
                if let Some(sess) = map.get_mut(&req.session_id) {
                    if let Ok(Some(status)) = sess.child.try_wait() {
                        if playlist_path.exists() {
                            return Ok(output_dir);
                        }
                        let _ = map.remove(&req.session_id);
                        let _ = tokio::fs::remove_dir_all(&output_dir).await;
                        return Err(PrismError::Transcode(format!(
                            "ffmpeg exited with {status} before generating HLS playlist"
                        )));
                    }
                }
            }
            tokio::time::sleep(Duration::from_millis(80)).await;
        }

        self.stop_session(req.session_id).await;
        Err(PrismError::Transcode(
            "timed out waiting for FFmpeg HLS playlist generation".into(),
        ))
    }

    pub async fn resolve_segment_path(&self, session_id: Uuid, filename: &str) -> Result<PathBuf> {
        if filename.contains('/') || filename.contains('\\') || filename.contains("..") {
            return Err(PrismError::InvalidPath(
                "invalid HLS segment filename".into(),
            ));
        }
        let mut map = self.sessions.lock().await;
        let sess = map
            .get_mut(&session_id)
            .ok_or_else(|| PrismError::NotFound("transcode session not found".into()))?;
        sess.last_accessed = Instant::now();
        let path = sess.output_dir.join(filename);
        drop(map);

        // Wait briefly if segment is still being finalized by FFmpeg.
        let deadline = Instant::now() + Duration::from_secs(5);
        while !path.exists() && Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        if !path.exists() {
            return Err(PrismError::NotFound(format!(
                "HLS asset '{filename}' not found"
            )));
        }
        Ok(path)
    }

    pub async fn stop_session(&self, session_id: Uuid) {
        let removed = {
            let mut map = self.sessions.lock().await;
            map.remove(&session_id)
        };
        if let Some(mut sess) = removed {
            let _ = sess.child.kill().await;
            let _ = sess.child.wait().await;
            if let Err(e) = tokio::fs::remove_dir_all(&sess.output_dir).await {
                warn!(error = %e, dir = %sess.output_dir.display(), "failed to clean transcode dir");
            }
            if let Some(tmp_in) = sess.cleanup_input_path {
                let _ = tokio::fs::remove_file(tmp_in).await;
            }
        }
    }

    pub async fn reap_idle_sessions(&self, max_idle: Duration) {
        let expired: Vec<Uuid> = {
            let map = self.sessions.lock().await;
            map.iter()
                .filter(|(_, s)| s.last_accessed.elapsed() > max_idle)
                .map(|(id, _)| *id)
                .collect()
        };
        for id in expired {
            info!(session_id = %id, "reaping idle transcode session");
            self.stop_session(id).await;
        }
    }

    pub async fn shutdown_all(&self) {
        let ids: Vec<Uuid> = {
            let map = self.sessions.lock().await;
            map.keys().copied().collect()
        };
        for id in ids {
            self.stop_session(id).await;
        }
    }

    /// Live sessions, with how long ago a player last fetched from each.
    pub async fn active_sessions(&self) -> Vec<(Uuid, Duration)> {
        let map = self.sessions.lock().await;
        map.iter()
            .map(|(id, s)| (*id, s.last_accessed.elapsed()))
            .collect()
    }

    pub fn base_dir(&self) -> &Path {
        &self.base_dir
    }
}
