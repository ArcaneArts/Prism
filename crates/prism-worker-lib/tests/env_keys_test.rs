//! API keys from the environment are stored as if saved in Settings.

mod common;

use common::Harness;
use prism_worker_lib::env_keys::{self, EnvKeys};
use serde_json::{json, Value};

#[tokio::test]
async fn keys_from_the_environment_are_stored_on_start() {
    let media = tempfile::tempdir().unwrap();
    let h = Harness::start(media.path(), None).await;
    let state = &h.worker.state;

    let keys = EnvKeys {
        tmdb_api_key: Some(" tmdb-token ".into()),
        acoustid_api_key: Some("acoustkey1".into()),
    };
    env_keys::apply(state, &keys).await.unwrap();

    let providers: Value = h.get("/api/v1/admin/settings/providers").await;
    assert_eq!(providers["tmdb_configured"], true);
    assert_eq!(
        state
            .load_provider_secrets()
            .await
            .unwrap()
            .tmdb_api_key
            .as_deref(),
        Some("tmdb-token")
    );
    let features: Value = h.get("/api/v1/admin/settings/features").await;
    assert_eq!(features["acoustid_key_configured"], true);
    assert_eq!(features["acoustid_enabled"], true);

    // Turned off in Settings, it stays off while the key in the environment is the same one.
    let resp = h
        .http
        .put(format!("{}/api/v1/admin/settings/features", h.base))
        .bearer_auth(&h.token)
        .json(&json!({ "acoustid_enabled": false }))
        .send()
        .await
        .unwrap();
    assert!(resp.status().is_success());
    env_keys::apply(state, &keys).await.unwrap();
    let features: Value = h.get("/api/v1/admin/settings/features").await;
    assert_eq!(features["acoustid_enabled"], false);

    // Keys missing or blank in the environment leave the stored ones alone.
    env_keys::apply(
        state,
        &EnvKeys {
            tmdb_api_key: Some("  ".into()),
            acoustid_api_key: None,
        },
    )
    .await
    .unwrap();
    assert_eq!(
        state
            .load_provider_secrets()
            .await
            .unwrap()
            .tmdb_api_key
            .as_deref(),
        Some("tmdb-token")
    );
    let features: Value = h.get("/api/v1/admin/settings/features").await;
    assert_eq!(features["acoustid_key_configured"], true);

    h.worker.shutdown().await;
}
