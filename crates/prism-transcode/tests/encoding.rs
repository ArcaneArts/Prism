use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use prism_core::DriverKind;
use prism_protocol::ClientCapabilitiesDto;
use prism_transcode::session::FailureKind;
use prism_transcode::{
    decide_playback, AudioCodec, BitrateLimit, MediaStreamProfile, PlaybackAudio, PlaybackDecision,
    TranscodeInput, TranscodeManager, TranscodePlan, TranscodeRequest, VideoCodec,
};
use tokio::time::{sleep, timeout};

fn output(command: &mut Command) -> String {
    let result = command.output().unwrap();
    assert!(
        result.status.success() && result.stderr.is_empty(),
        "{command:?}: {}",
        String::from_utf8_lossy(&result.stderr)
    );
    String::from_utf8(result.stdout).unwrap()
}

fn movie(dir: &Path, size: &str, rate: &str, audio_rate: u32) -> PathBuf {
    let path = dir.join("input.mp4");
    output(
        Command::new("ffmpeg")
            .args(["-nostdin", "-v", "error", "-f", "lavfi", "-i"])
            .arg(format!("testsrc2=size={size}:rate={rate}:duration=24"))
            .args(["-f", "lavfi", "-i"])
            .arg(format!(
                "sine=frequency=440:sample_rate={audio_rate}:duration=24"
            ))
            .args([
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-pix_fmt",
                "yuv420p",
                "-c:a",
                "aac",
            ])
            .arg(&path),
    );
    path
}

async fn finished_playlist(dir: &Path, name: &str) -> String {
    timeout(Duration::from_secs(120), async {
        loop {
            let text = fs::read_to_string(dir.join(name)).unwrap();
            if text.trim_end().ends_with("#EXT-X-ENDLIST") {
                return text;
            }
            sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("HLS never finished")
}

fn decode(path: &Path) {
    output(
        Command::new("ffmpeg")
            .args(["-nostdin", "-v", "error", "-xerror", "-i"])
            .arg(path)
            // Decode every rendition. With only the first selected, FFmpeg 9.1
            // discards the low rendition mid-packet and -xerror aborts the read.
            .args(["-map", "0:v", "-map", "0:a", "-f", "null", "-"]),
    );
}

fn timeline(path: &Path, stream: &str) -> (f64, f64) {
    let packets = output(
        Command::new("ffprobe")
            .args([
                "-v",
                "error",
                "-select_streams",
                stream,
                "-show_entries",
                "packet=pts_time,dts_time,duration_time,flags",
                "-of",
                "csv=p=0",
            ])
            .arg(path),
    );
    let mut first = None;
    let mut last_presentation = None;
    let mut last_decode = f64::NEG_INFINITY;
    for line in packets.lines().filter(|line| !line.is_empty()) {
        let mut fields = line.split(',');
        let pts: f64 = fields.next().unwrap().parse().unwrap();
        let dts: f64 = fields.next().unwrap().parse().unwrap();
        let duration = fields.next().unwrap();
        if last_presentation.is_none_or(|(last_pts, _)| pts > last_pts) {
            last_presentation = Some((pts, duration));
        }
        if first.is_none() && stream == "v:0" {
            assert!(
                fields.next().unwrap().contains('K'),
                "not a keyframe: {line}"
            );
        }
        first.get_or_insert(pts);
        assert!(dts > last_decode, "{stream} DTS went backwards: {line}");
        last_decode = dts;
    }
    let (last_pts, duration) = last_presentation.unwrap();
    (first.unwrap(), last_pts + duration.parse::<f64>().unwrap())
}

fn check_budget(dir: &Path, durations: &[f64], limit: i64) {
    let mut total_bits = 0;
    let mut peak = 0.0_f64;
    for (index, duration) in durations.iter().enumerate() {
        let path = dir.join(format!("seg_{index:05}.m4s"));
        let bits = fs::metadata(path).unwrap().len() * 8;
        total_bits += bits;
        if *duration >= 3.95 {
            peak = peak.max(bits as f64 / duration);
        }
    }
    let average = total_bits as f64 / durations.iter().sum::<f64>();
    eprintln!("{limit} bps cap: average {average:.0}, peak full segment {peak:.0} bps");
    assert!(average <= limit as f64 && peak <= limit as f64);
}

fn durations(playlist: &str) -> Vec<f64> {
    playlist
        .lines()
        .filter_map(|line| line.strip_prefix("#EXTINF:"))
        .map(|value| value.split_once(',').unwrap().0.parse().unwrap())
        .collect()
}

async fn check_boundaries(
    rate: &str,
    audio_rate: u32,
    start_ms: i64,
    limit: i64,
    codecs: (&str, &str),
) {
    let scratch = tempfile::tempdir().unwrap();
    let manager = TranscodeManager::new(scratch.path().into());
    let session_id = prism_core::new_id();
    let source = MediaStreamProfile {
        driver_kind: DriverKind::LocalFs,
        is_encrypted_s3: false,
        container: Some("mp4".into()),
        video_codec: Some("h264".into()),
        hdr: None,
        video_long_edge: Some(640),
        audio: PlaybackAudio::Unindexed(Some("aac".into()), None),
        bitrate_bps: Some(8_000_000),
        filename: "input.mp4".into(),
    };
    let caps = ClientCapabilitiesDto {
        requires_sdr: false,
        supports_audio_track_selection: false,
        video_codecs: vec![codecs.0.into()],
        audio_codecs: vec![codecs.1.into()],
        containers: vec!["mp4".into()],
        supports_s3_direct_decrypt: true,
        max_audio_channels: None,
        max_bitrate_bps: Some(limit),
    };
    let PlaybackDecision::WorkerHls { plan, .. } = decide_playback(&source, &caps).unwrap() else {
        panic!("over-budget source was not converted");
    };
    let dir = manager
        .start_session(TranscodeRequest {
            session_id,
            settings: Default::default(),
            input: TranscodeInput::Local(movie(scratch.path(), "640x360", rate, audio_rate)),
            plan,
            start_position_ms: Some(start_ms),
        })
        .await
        .unwrap()
        .publish()
        .unwrap();
    let playlist = finished_playlist(&dir, "index.m3u8").await;
    let actual = output(
        Command::new("ffprobe")
            .args([
                "-v",
                "error",
                "-show_entries",
                "stream=codec_name",
                "-of",
                "csv=p=0",
            ])
            .arg(dir.join("init.mp4")),
    );
    assert_eq!(actual.lines().collect::<Vec<_>>(), [codecs.0, codecs.1]);
    let durations = durations(&playlist);
    check_budget(&dir, &durations, limit);
    let expected = 24.0 - start_ms as f64 / 1000.0;
    eprintln!("{rate} fps, {start_ms} ms: {durations:?}");
    assert_eq!(
        durations.len(),
        (expected / 4.0).ceil() as usize,
        "{playlist}"
    );
    assert!(playlist.contains("#EXT-X-INDEPENDENT-SEGMENTS"));
    let init = fs::read(dir.join("init.mp4")).unwrap();
    let part = scratch.path().join("part.mp4");
    let mut elapsed = 0.0;
    let mut previous_end: Option<f64> = None;
    for (index, duration) in durations.iter().enumerate() {
        elapsed += duration;
        let boundary = (4.0 * (index + 1) as f64).min(expected);
        assert!((elapsed - boundary).abs() < 0.05, "{playlist}");
        let name = format!("seg_{index:05}.m4s");
        assert!(playlist.lines().any(|line| line == name));
        let bytes = manager
            .read_asset(session_id, &name, Some(BitrateLimit::new(limit).unwrap()))
            .await
            .unwrap();
        fs::write(&part, [init.as_slice(), bytes.as_slice()].concat()).unwrap();
        let (start, end) = timeline(&part, "v:0");
        if let Some(last) = previous_end {
            assert!((start - last).abs() < 0.002, "{last} -> {start}");
        }
        previous_end = Some(end);
        decode(&part);
    }
    let path = dir.join("index.m3u8");
    decode(&path);
    let (video_start, video_end) = timeline(&path, "v:0");
    let (audio_start, audio_end) = timeline(&path, "a:0");
    assert!((video_start - audio_start).abs() < 0.05);
    assert!((video_end - audio_end).abs() < 0.05);
    assert!((video_end - video_start - expected).abs() < 0.05);
    manager.stop_session(session_id).await;
    assert!(!dir.exists());
}

#[tokio::test]
async fn full_encode_has_independent_four_second_segments_and_synced_audio() {
    check_boundaries("24", 48_000, 0, 300_000, ("h264", "aac")).await;
    check_boundaries("24000/1001", 44_100, 6_250, 300_000, ("h264", "aac")).await;
    check_boundaries("24", 48_000, 0, 64_000, ("h264", "aac")).await;
}

#[tokio::test]
async fn vp9_opus_clients_get_decodable_segments_within_the_cap() {
    check_boundaries("24", 48_000, 0, 300_000, ("vp9", "opus")).await;
    check_boundaries("24000/1001", 44_100, 6_250, 300_000, ("vp9", "opus")).await;
    check_boundaries("24", 48_000, 0, 64_000, ("vp9", "opus")).await;
}

#[tokio::test]
async fn adaptive_video_switches_at_matching_keyframes_after_a_seek() {
    let scratch = tempfile::tempdir().unwrap();
    let input = movie(scratch.path(), "960x540", "24000/1001", 44_100);
    let manager = TranscodeManager::new(scratch.path().into());
    let limit = BitrateLimit::new(2_000_000).unwrap();
    for (video, audio, codec) in [
        (VideoCodec::H264, AudioCodec::Aac, "avc1"),
        (VideoCodec::Vp9, AudioCodec::Opus, "vp09"),
    ] {
        let session_id = prism_core::new_id();
        let job = manager
            .start_session(TranscodeRequest {
                session_id,
                settings: Default::default(),
                input: TranscodeInput::Local(input.clone()),
                plan: TranscodePlan::video(Some(limit), video, audio, true, None),
                start_position_ms: Some(6_250),
            })
            .await
            .unwrap();
        assert_eq!(job.stream_start_ms, 6_250);
        let status = job.status.clone();
        let dir = job.publish().unwrap();
        let get = |name: &'static str| manager.read_asset(session_id, name, Some(limit));
        let master = String::from_utf8(get("index.m3u8").await.unwrap()).unwrap();
        assert_eq!(master.matches("#EXT-X-STREAM-INF:").count(), 2, "{master}");
        assert_eq!(master.matches(codec).count(), 2, "{master}");
        for size in ["960x540", "480x270"] {
            assert!(master.contains(&format!("RESOLUTION={size}")), "{master}");
        }
        for asset in [
            "main.m3u8",
            "low.m3u8",
            "init_main.mp4",
            "init_low.mp4",
            "seg_main_00000.m4s",
            "seg_low_00000.m4s",
        ] {
            assert!(!get(asset).await.unwrap().is_empty());
        }
        for invalid in [
            "init.mp4",
            "seg_00000.m4s",
            "seg_other_00000.m4s",
            "seg_main_../low.m4s",
            "low.m3u8.tmp",
        ] {
            assert!(matches!(
                get(invalid).await,
                Err(prism_core::PrismError::InvalidPath(_))
            ));
        }
        let main = finished_playlist(&dir, "main.m3u8").await;
        let low = finished_playlist(&dir, "low.m3u8").await;
        let lengths = durations(&main);
        assert_eq!(lengths, durations(&low));
        assert_eq!(lengths.len(), 5);
        assert!((lengths.iter().sum::<f64>() - 17.75).abs() < 0.05);
        decode(&dir.join("index.m3u8"));
        let mut boundaries = Vec::new();
        let mut rates = Vec::new();
        for (quality, playlist) in [("main", main), ("low", low)] {
            let path = dir.join(format!("{quality}.m3u8"));
            decode(&path);
            assert!(playlist.contains("#EXT-X-INDEPENDENT-SEGMENTS"));
            let (start, end) = timeline(&path, "v:0");
            let (audio_start, audio_end) = timeline(&path, "a:0");
            assert!((start - audio_start).abs() < 0.05 && (end - audio_end).abs() < 0.05);
            let init = fs::read(dir.join(format!("init_{quality}.mp4"))).unwrap();
            let part = scratch.path().join("part.mp4");
            let mut bits = 0;
            for index in 0..lengths.len() {
                let name = format!("seg_{quality}_{index:05}.m4s");
                let bytes = manager
                    .read_asset(session_id, &name, Some(limit))
                    .await
                    .unwrap();
                bits += bytes.len() * 8;
                fs::write(&part, [init.as_slice(), &bytes].concat()).unwrap();
                decode(&part);
                let picture = timeline(&part, "v:0");
                let sound = timeline(&part, "a:0");
                if quality == "main" {
                    boundaries.push((picture, sound));
                } else {
                    assert_eq!(boundaries[index], (picture, sound));
                }
            }
            let rate = bits as f64 / lengths.iter().sum::<f64>();
            eprintln!("{codec} {quality} {lengths:?}, {rate:.0} bps");
            assert!(rate <= 2_000_000.0);
            rates.push(rate);
        }
        for pair in boundaries.windows(2) {
            let ((_, video_end), (_, audio_end)) = pair[0];
            let ((video_start, _), (audio_start, _)) = pair[1];
            for (end, next) in [(video_end, video_start), (audio_end, audio_start)] {
                assert!((next - end).abs() < 0.002, "{end} -> {next}");
            }
        }
        assert!(rates[1] < rates[0] / 2.0);
        for (oversize, init_name, alternate) in [
            ("seg_main_00000.m4s", "init_low.mp4", "seg_low_00000.m4s"),
            ("seg_low_00001.m4s", "init_main.mp4", "seg_main_00001.m4s"),
        ] {
            fs::write(dir.join(oversize), vec![0; 1_100_000]).unwrap();
            assert!(matches!(
                get(oversize).await,
                Err(prism_core::PrismError::Conflict(message)) if message.contains("2000000 bps")
            ));
            assert!(status.failure().is_none());
            let part = scratch.path().join("still-available.mp4");
            let init = get(init_name).await.unwrap();
            let segment = get(alternate).await.unwrap();
            fs::write(&part, [init, segment].concat()).unwrap();
            decode(&part);
        }
        assert!(matches!(
            manager
                .read_asset(
                    session_id,
                    "low.m3u8",
                    Some(BitrateLimit::new(1_000_000).unwrap())
                )
                .await,
            Err(prism_core::PrismError::Forbidden(_))
        ));
        fs::write(dir.join("seg_low_00000.m4s"), vec![0; 1_100_000]).unwrap();
        let low_path = dir.join("low.m3u8");
        let published = fs::read_to_string(&low_path).unwrap();
        let (growing, _) = published.split_once("#EXTINF:").unwrap();
        fs::write(&low_path, growing).unwrap();
        assert!(matches!(
            get("seg_main_00000.m4s").await,
            Err(prism_core::PrismError::Conflict(_))
        ));
        assert!(status.failure().is_none());
        fs::write(low_path, published).unwrap();
        assert!(matches!(
            get("seg_low_00000.m4s").await,
            Err(prism_core::PrismError::Transcode(_))
        ));
        assert!(!dir.exists() && manager.active_sessions().await.is_empty());
        assert!(status.failure().unwrap().0.contains("2000000 bps"));
        assert_eq!(status.failure_kind(), Some(FailureKind::EncodeOverLimit));
    }
}

#[tokio::test]
async fn vp9_starts_within_the_profile_limit_on_noisy_video() {
    let scratch = tempfile::tempdir().unwrap();
    let input = scratch.path().join("noise.webm");
    output(
        Command::new("ffmpeg")
            .args(["-nostdin", "-v", "error", "-f", "lavfi", "-i"])
            .arg("testsrc2=size=640x360:rate=24,noise=alls=60:allf=t")
            .args(["-f", "lavfi", "-i", "sine=frequency=520:sample_rate=48000"])
            .args(["-t", "12", "-c:v", "libvpx-vp9", "-b:v", "2M"])
            .args(["-minrate", "2M", "-maxrate", "2M", "-deadline", "realtime"])
            .args(["-cpu-used", "8", "-g", "24"])
            .args(["-c:a", "libopus", "-b:a", "48k"])
            .arg(&input),
    );
    let manager = TranscodeManager::new(scratch.path().into());
    let limit = BitrateLimit::new(500_000).unwrap();
    for seconds in [4, 2] {
        let session_id = prism_core::new_id();
        let mut request = TranscodeRequest {
            session_id,
            settings: Default::default(),
            input: TranscodeInput::Local(input.clone()),
            plan: TranscodePlan::video(Some(limit), VideoCodec::Vp9, AudioCodec::Opus, false, None),
            start_position_ms: None,
        };
        request.settings.hls_segment_duration_secs = seconds;
        let dir = manager
            .start_session(request)
            .await
            .unwrap()
            .publish()
            .unwrap();
        let playlist = finished_playlist(&dir, "index.m3u8").await;
        let lengths = durations(&playlist);
        assert_eq!(lengths.len(), (12 / seconds) as usize);
        for (index, duration) in lengths.iter().enumerate() {
            let name = format!("seg_{index:05}.m4s");
            let rate = fs::metadata(dir.join(&name)).unwrap().len() as f64 * 8.0 / duration;
            eprintln!("VP9 {seconds}s segment {index}: {rate:.0} bps");
            assert!(rate <= 500_000.0, "{name}: {rate} bps");
            manager
                .read_asset(session_id, &name, Some(limit))
                .await
                .unwrap();
        }
        decode(&dir.join("index.m3u8"));
        manager.stop_session(session_id).await;
    }
}

#[tokio::test]
async fn capped_audio_includes_fmp4_overhead() {
    check_audio_budget(AudioCodec::Aac).await;
    check_audio_budget(AudioCodec::Opus).await;
}

async fn check_audio_budget(codec: AudioCodec) {
    let scratch = tempfile::tempdir().unwrap();
    let input = scratch.path().join("noise.flac");
    output(
        Command::new("ffmpeg")
            .args([
                "-nostdin",
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "anoisesrc=duration=16:seed=7",
                "-ac",
                "2",
            ])
            .arg(&input),
    );
    let manager = TranscodeManager::new(scratch.path().into());
    let session_id = prism_core::new_id();
    let pending = manager
        .start_session(TranscodeRequest {
            session_id,
            settings: Default::default(),
            input: TranscodeInput::Local(input),
            plan: TranscodePlan::audio(Some(BitrateLimit::new(64_000).unwrap()), codec),
            start_position_ms: None,
        })
        .await
        .unwrap();
    let status = pending.status.clone();
    let dir = pending.publish().unwrap();
    let playlist = finished_playlist(&dir, "index.m3u8").await;
    let segments = durations(&playlist);
    assert!((segments.iter().sum::<f64>() - 16.0).abs() < 0.05);
    check_budget(&dir, &segments, 64_000);
    for index in 0..segments.len() {
        manager
            .read_asset(session_id, &format!("seg_{index:05}.m4s"), None)
            .await
            .unwrap();
    }
    output(
        Command::new("ffmpeg")
            .args(["-nostdin", "-v", "error", "-xerror", "-i"])
            .arg(dir.join("index.m3u8"))
            .args(["-map", "0:a:0", "-f", "null", "-"]),
    );
    let oversize = "seg_00001.m4s";
    fs::write(dir.join(oversize), vec![0; 48_000]).unwrap();
    let failure = manager
        .read_asset(session_id, oversize, None)
        .await
        .unwrap_err();
    assert!(failure.to_string().contains("64000 bps"), "{failure}");
    assert!(status.failure().unwrap().0.contains("64000 bps"));
    assert_eq!(status.failure_kind(), Some(FailureKind::EncodeOverLimit));
    assert!(!dir.exists() && manager.active_sessions().await.is_empty());
    assert!(matches!(
        manager.read_asset(session_id, oversize, None).await,
        Err(prism_core::PrismError::NotFound(_))
    ));
}
