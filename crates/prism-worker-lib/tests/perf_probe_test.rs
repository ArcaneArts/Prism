//! Timing probe for the worker's hot read paths over a large synthetic library. Ignored by default;
//! run it on demand to get before/after numbers for a performance change:
//!
//! ```sh
//! cargo test -p prism-worker-lib --release --test perf_probe_test -- --ignored --nocapture
//! ```
//!
//! It seeds the catalog straight into the embedded PostgreSQL (thousands of movies, episodes,
//! tracks, audiobooks and books, each with a file, and some listening and watching progress), then
//! calls each endpoint `RUNS` times after a warm-up and prints p50 / p95 / max. It asserts nothing
//! about speed; it only fails if an endpoint fails.

mod common;

use std::time::{Duration, Instant};

use common::{catalog::seed, Harness};
use serde_json::Value;
use uuid::Uuid;

const RUNS: usize = 25;

fn pct(sorted: &[Duration], p: f64) -> f64 {
    let i = ((sorted.len() as f64 - 1.0) * p).round() as usize;
    sorted[i].as_secs_f64() * 1000.0
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "timing probe; run with --ignored --nocapture"]
async fn perf_probe_hot_paths() {
    let media = tempfile::tempdir().unwrap();
    let h = Harness::start(media.path(), None).await;
    let pool = h.worker.state.db.pool().clone();
    let me: Value = h.get("/api/v1/auth/me").await;
    let user = Uuid::parse_str(me["id"].as_str().unwrap()).unwrap();
    let started = Instant::now();
    seed(&pool, h.library.id, h.source.id, user).await;
    let items: i64 = sqlx::query_scalar("SELECT count(*) FROM media_items")
        .fetch_one(&pool)
        .await
        .unwrap();
    println!(
        "seeded {items} items in {:.1}s",
        started.elapsed().as_secs_f64()
    );

    let paths = [
        "/api/v1/watch/home",
        "/api/v1/watch/movies",
        "/api/v1/watch/movies?sort=added&unwatched=true",
        "/api/v1/watch/items?kind=series&limit=200",
        "/api/v1/listen/home",
        "/api/v1/listen/artists",
        "/api/v1/listen/items?kind=album",
        "/api/v1/listen/items?kind=track",
        "/api/v1/listen/items?kind=track&limit=200",
        "/api/v1/listen/items?kind=track&limit=200&offset=7000",
        "/api/v1/read/home",
        "/api/v1/read/items?limit=200",
        "/api/v1/search?q=starlight",
        "/api/v1/search?q=ep",
        "/api/v1/search?q=artist%207",
        "/api/v1/search?q=harbor",
        "/api/v1/car/browse?node=root",
        "/api/v1/car/browse?node=recent",
        "/api/v1/car/browse?node=albums",
    ];
    println!(
        "{:<56} {:>9} {:>9} {:>9} {:>9}",
        "endpoint", "p50 ms", "p95 ms", "max ms", "KiB"
    );
    for path in paths {
        let url = format!("{}{path}", h.base);
        let mut size = 0usize;
        for _ in 0..3 {
            let resp = h.http.get(&url).bearer_auth(&h.token).send().await.unwrap();
            assert!(resp.status().is_success(), "{path}: {}", resp.status());
            size = resp.bytes().await.unwrap().len();
        }
        let mut times = Vec::with_capacity(RUNS);
        for _ in 0..RUNS {
            let t = Instant::now();
            let resp = h.http.get(&url).bearer_auth(&h.token).send().await.unwrap();
            assert!(resp.status().is_success(), "{path}: {}", resp.status());
            resp.bytes().await.unwrap();
            times.push(t.elapsed());
        }
        times.sort();
        println!(
            "{path:<56} {:>9.1} {:>9.1} {:>9.1} {:>9.1}",
            pct(&times, 0.5),
            pct(&times, 0.95),
            pct(&times, 1.0),
            size as f64 / 1024.0
        );
    }
    h.worker.shutdown().await;
}
