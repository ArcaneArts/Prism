//! Local movie artwork is imported at discovery and when only the sidecars arrive later.

mod common;

use std::{fs, path::Path, process::Command};

use common::Harness;
use prism_protocol::{MediaItemDetailDto, MediaItemSummaryDto, MovieBrowseResponse};
use serde_json::json;
use uuid::Uuid;

fn fixture(path: &Path, source: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let status = Command::new("ffmpeg")
        .args(["-v", "error", "-nostdin", "-f", "lavfi", "-i", source])
        .arg(path)
        .status()
        .unwrap();
    assert!(status.success(), "creating {}", path.display());
}

fn movie(path: &Path) {
    fixture(path, "testsrc2=s=160x90:r=10:d=1");
}

fn pictures(poster: &Path, backdrop: &Path) {
    fixture(poster, "color=red:s=64x96:r=1:d=1");
    fixture(backdrop, "color=blue:s=128x72:r=1:d=1");
}

async fn initial_movies(h: &Harness, count: i64) -> Vec<MediaItemSummaryDto> {
    h.wait_for_initial_scan().await;
    common::wait_for_probes(h, count).await;
    let catalog: MovieBrowseResponse = h.get("/api/v1/watch/movies").await;
    assert_eq!(catalog.total, count);
    catalog.items
}

async fn artwork(h: &Harness, film: &MediaItemSummaryDto) -> (Uuid, Uuid) {
    let poster = film
        .poster_artifact_id
        .unwrap_or_else(|| panic!("missing local poster for {}", film.title));
    let backdrop = film
        .backdrop_artifact_id
        .unwrap_or_else(|| panic!("missing local backdrop for {}", film.title));

    // Decode the served pictures to one pixel so a re-encode is fine, but swapped roles aren't.
    for (id, color) in [(poster, [255, 0, 0]), (backdrop, [0, 0, 255])] {
        let response = h
            .http
            .get(format!("{}/api/v1/artifacts/{id}", h.base))
            .bearer_auth(&h.token)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap();
        assert!(response.headers()["content-type"]
            .to_str()
            .unwrap()
            .starts_with("image/"));
        let image = tempfile::NamedTempFile::new().unwrap();
        fs::write(image.path(), response.bytes().await.unwrap()).unwrap();
        let rgb = Command::new("ffmpeg")
            .args(["-v", "error", "-nostdin", "-i"])
            .arg(image.path())
            .args(["-vf", "scale=1:1", "-pix_fmt", "rgb24"])
            .args(["-f", "rawvideo", "-"])
            .output()
            .unwrap();
        assert!(rgb.status.success(), "decoding artwork {id}");
        let pixel: [u8; 3] = rgb.stdout.try_into().unwrap();
        assert!(
            pixel.iter().zip(color).all(|(a, b)| a.abs_diff(b) < 40),
            "wrong image for {id}: {pixel:?}, expected {color:?}"
        );
    }
    (poster, backdrop)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn initial_scan_matches_full_stems_and_only_uses_folder_art_for_one_movie() {
    let media = tempfile::tempdir().unwrap();
    let root = media.path().join("Movies");
    let orbit = root.join("Orbit (2007)");
    let stem = "Orbit.Again (2007) - Director's Cut - 2160p";
    movie(&orbit.join(format!("{stem}.mp4")));
    pictures(
        &orbit.join(format!("{stem}-poster.jpg")),
        &orbit.join(format!("{stem}-backdrop.jpg")),
    );
    let harbor = root.join("Harbor (2013)");
    movie(&harbor.join("Harbor (2013).mp4"));
    pictures(&harbor.join("folder.jpg"), &harbor.join("backdrop.jpg"));
    let mixed = root.join("Assorted");
    movie(&mixed.join("Cascade (2008).mp4"));
    movie(&mixed.join("Beacon (2010).mp4"));
    pictures(&mixed.join("folder.jpg"), &mixed.join("backdrop.jpg"));

    let h = Harness::start(media.path(), None).await;
    let movies = initial_movies(&h, 4).await;
    let film = |name: &str| movies.iter().find(|i| i.title.contains(name)).unwrap();
    for name in ["Cascade", "Beacon"] {
        assert_eq!(film(name).poster_artifact_id, None, "{name}");
        assert_eq!(film(name).backdrop_artifact_id, None, "{name}");
    }
    artwork(&h, film("Orbit")).await;
    artwork(&h, film("Harbor")).await;
    h.worker.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn rescan_fills_missing_art_without_reprobing_or_replacing_existing_art() {
    let media = tempfile::tempdir().unwrap();
    let dir = media.path().join("Movies/Drift (2017)");
    let video = dir.join("Drift (2017) - 1080p.mp4");
    movie(&video);
    let original = fs::read(&video).unwrap();
    let h = Harness::start(media.path(), None).await;
    let movies = initial_movies(&h, 1).await;
    let film = &movies[0];
    assert_eq!(
        (film.poster_artifact_id, film.backdrop_artifact_id),
        (None, None)
    );
    let id = film.id;
    h.put(
        &format!("/api/v1/progress/{id}"),
        json!({"position_ms": 500, "percent_complete": 0.5, "completed": false}),
    )
    .await;

    let poster = dir.join("Drift (2017) - 1080p-poster.jpg");
    let backdrop = dir.join("Drift (2017) - 1080p-backdrop.jpg");
    pictures(&poster, &backdrop);
    let source = fs::read(&poster).unwrap();
    h.scan().await;
    let item = format!("/api/v1/items/{id}");
    let catalog: MovieBrowseResponse = h.get("/api/v1/watch/movies").await;
    assert_eq!(catalog.total, 1);
    let updated = &catalog.items[0];
    assert_eq!(updated.id, id);
    assert_eq!(updated.progress.as_ref().unwrap().position_ms, 500);
    assert_eq!(common::probe_counts(&h).await, (1, 0));
    let ids = artwork(&h, updated).await;
    assert_eq!(fs::read(&poster).unwrap(), source);

    // Existing artwork survives a new picture on disk, including after a user locks metadata.
    fs::copy(&backdrop, &poster).unwrap();
    for locked in [false, true] {
        if locked {
            h.http
                .patch(format!("{}{item}/metadata", h.base))
                .bearer_auth(&h.token)
                .json(&json!({"locked": true}))
                .send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap();
        }
        h.scan().await;
        let detail: MediaItemDetailDto = h.get(&item).await;
        assert_eq!(detail.metadata_locked, locked);
        assert_eq!(artwork(&h, &detail.summary).await, ids);
        assert_eq!(detail.summary.progress.unwrap().position_ms, 500);
    }
    assert_eq!(common::probe_counts(&h).await, (1, 0));
    assert_eq!(fs::read(&video).unwrap(), original);
    h.worker.shutdown().await;
}
