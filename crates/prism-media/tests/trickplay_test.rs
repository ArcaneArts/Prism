use std::path::Path;
use std::process::Command;

use prism_media::generate_trickplay_for_local_file;

fn movie(destination: &Path, scenes: &[(&str, &str)], fps: u32) {
    let mut command = Command::new("ffmpeg");
    command.args(["-nostdin", "-v", "error"]);
    for (color, duration) in scenes {
        command
            .args(["-f", "lavfi", "-i"])
            .arg(format!("color=c={color}:s=96x54:r={fps}:d={duration}"));
    }
    let status = command
        .arg("-filter_complex")
        .arg(format!("concat=n={}:v=1:a=0", scenes.len()))
        .args([
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-threads",
            "1",
            "-g",
            "10",
        ])
        .arg(destination)
        .status()
        .unwrap();
    assert!(status.success());
}

fn tile_colors(sprite: &Path, rows: usize) -> Vec<[u8; 3]> {
    let output = Command::new("ffmpeg")
        .args(["-nostdin", "-v", "error", "-i"])
        .arg(sprite)
        .arg("-vf")
        .arg(format!("scale=5:{rows}:flags=area"))
        .args(["-pix_fmt", "rgb24", "-f", "rawvideo", "pipe:1"])
        .output()
        .unwrap();
    assert!(output.status.success());
    assert_eq!(output.stdout.len(), 5 * rows * 3);
    output
        .stdout
        .chunks_exact(3)
        .map(|rgb| rgb.try_into().unwrap())
        .collect()
}

#[tokio::test]
async fn full_length_previews_replace_an_old_truncated_sheet() {
    let temp = tempfile::tempdir().unwrap();
    let video = temp.path().join("long movie.mp4");
    movie(
        &video,
        &[("red", "2400"), ("lime", "2400"), ("blue", "2400")],
        1,
    );
    let cache = temp.path().join("trickplay");
    std::fs::create_dir(&cache).unwrap();
    std::fs::write(cache.join("long.vtt"), "00:04:00.000 --> 00:04:10.000").unwrap();
    std::fs::write(cache.join("long.jpg"), b"old sheet").unwrap();
    let output =
        generate_trickplay_for_local_file(&video, temp.path(), "long", 7_200_000, "/sprite")
            .await
            .unwrap();
    let vtt = std::fs::read_to_string(&output.vtt_path).unwrap();
    let cues: Vec<_> = vtt.lines().filter(|line| line.contains(" --> ")).collect();
    assert_eq!(cues.len(), 25);
    assert_eq!(cues[0], "00:00:00.000 --> 00:04:48.000");
    assert_eq!(cues[24], "01:55:12.000 --> 02:00:00.000");
    for pair in cues.windows(2) {
        assert_eq!(
            pair[0].split_once(" --> ").unwrap().1,
            pair[1].split_once(" --> ").unwrap().0
        );
    }
    assert!(vtt.ends_with("/sprite#xywh=640,360,160,90\n\n"));
    let colors = tile_colors(&output.sprite_path, 5);
    for (index, color) in colors.iter().enumerate() {
        let expected = index * 3 / 25;
        assert!(color[expected] > 210, "tile {index} has color {color:?}");
    }
    assert_eq!(output.vtt_size, vtt.len() as u64);
    assert_eq!(
        output.sprite_size,
        output.sprite_path.metadata().unwrap().len()
    );
}

#[tokio::test]
async fn nonintegral_sampling_intervals_match_the_image_on_both_paths() {
    for (first, end, duration_ms, expected_start) in [
        ("27.875", "1.25", 29_125, "00:00:27.960"),
        ("120", "5.125", 125_125, "00:02:00.120"),
    ] {
        let temp = tempfile::tempdir().unwrap();
        let video = temp.path().join("scene.mp4");
        movie(&video, &[("red", first), ("blue", end)], 24);
        let output =
            generate_trickplay_for_local_file(&video, temp.path(), "scene", duration_ms, "/sprite")
                .await
                .unwrap();
        let vtt = std::fs::read_to_string(output.vtt_path).unwrap();
        assert!(vtt.contains(&format!("{expected_start} --> ")), "{vtt}");
        let colors = tile_colors(&output.sprite_path, 5);
        assert!(
            colors[..24].iter().all(|color| color[0] > 210),
            "{colors:?}"
        );
        assert!(colors[24][2] > 210, "{colors:?}");
    }
}

#[tokio::test]
async fn fractional_last_cue_has_a_real_frame() {
    let temp = tempfile::tempdir().unwrap();
    let video = temp.path().join("tail.mp4");
    movie(&video, &[("red", "2"), ("blue", "0.2")], 10);
    let output = generate_trickplay_for_local_file(&video, temp.path(), "tail", 2200, "/sprite")
        .await
        .unwrap();
    let vtt = std::fs::read_to_string(output.vtt_path).unwrap();
    assert!(vtt.ends_with("00:00:02.000 --> 00:00:02.200\n/sprite#xywh=320,0,160,90\n\n"));
    let colors = tile_colors(&output.sprite_path, 1);
    assert!(
        colors[0][0] > 210 && colors[1][0] > 210 && colors[2][2] > 210,
        "{colors:?}"
    );
}

#[tokio::test]
async fn subsecond_preview_ends_with_the_clip_and_survives_a_failed_refresh() {
    let temp = tempfile::tempdir().unwrap();
    let video = temp.path().join("blink.mp4");
    movie(&video, &[("lime", "0.2")], 10);
    let output = generate_trickplay_for_local_file(&video, temp.path(), "blink", 200, "/sprite")
        .await
        .unwrap();
    let vtt = std::fs::read_to_string(&output.vtt_path).unwrap();
    assert!(vtt.contains("00:00:00.000 --> 00:00:00.200"), "{vtt}");
    assert!(tile_colors(&output.sprite_path, 1)[0][1] > 210);
    let jpeg = std::fs::read(&output.sprite_path).unwrap();
    std::fs::remove_file(&video).unwrap();
    let error = generate_trickplay_for_local_file(&video, temp.path(), "blink", 200, "/new")
        .await
        .unwrap_err()
        .to_string();
    assert!(error.contains("ffmpeg"), "{error}");
    assert!(!error.contains("blink.mp4"), "{error}");
    assert_eq!(std::fs::read(output.sprite_path).unwrap(), jpeg);
    assert_eq!(std::fs::read_to_string(output.vtt_path).unwrap(), vtt);
    assert_eq!(
        std::fs::read_dir(temp.path().join("trickplay"))
            .unwrap()
            .count(),
        2
    );
}
