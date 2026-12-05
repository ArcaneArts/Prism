//! API keys given in the environment (`PRISM_TMDB_API_KEY`, `PRISM_ACOUSTID_API_KEY`), so a dev
//! setup or a fresh data dir doesn't need them typed into Settings again.
//!
//! On start a key from the environment is stored as if it were saved in Settings: the TMDB key
//! encrypted with the master key, the AcoustID key in the feature settings. The environment wins
//! on every start; a key that isn't set there is left as it is.

use prism_core::Result;
use serde_json::json;
use tracing::info;

use crate::state::WorkerState;

/// Keys to store on start. `None` (or blank) leaves the stored key alone.
#[derive(Debug, Default, Clone)]
pub struct EnvKeys {
    pub tmdb_api_key: Option<String>,
    pub acoustid_api_key: Option<String>,
}

impl EnvKeys {
    pub fn from_env() -> Self {
        let var = |name: &str| std::env::var(name).ok();
        Self {
            tmdb_api_key: var("PRISM_TMDB_API_KEY"),
            acoustid_api_key: var("PRISM_ACOUSTID_API_KEY"),
        }
    }
}

fn given(key: &Option<String>) -> Option<&str> {
    key.as_deref().map(str::trim).filter(|k| !k.is_empty())
}

/// Stores each given key that differs from the stored one. A new AcoustID key also turns
/// AcoustID on; an unchanged one leaves the switch as the admin set it.
pub async fn apply(state: &WorkerState, keys: &EnvKeys) -> Result<()> {
    if let Some(tmdb) = given(&keys.tmdb_api_key) {
        let mut secrets = state.load_provider_secrets().await?;
        if secrets.tmdb_api_key.as_deref() != Some(tmdb) {
            secrets.tmdb_api_key = Some(tmdb.to_string());
            state.save_provider_secrets(&secrets).await?;
            info!("TMDB key set from PRISM_TMDB_API_KEY");
        }
    }
    if let Some(acoustid) = given(&keys.acoustid_api_key) {
        let pool = state.db.pool();
        let stored = prism_db::repos::fingerprints::get_feature_settings(pool).await?;
        if stored.get("acoustid_api_key").and_then(|v| v.as_str()) != Some(acoustid) {
            prism_db::repos::fingerprints::merge_feature_settings(
                pool,
                &json!({ "acoustid_api_key": acoustid, "acoustid_enabled": true }),
            )
            .await?;
            info!("AcoustID key set from PRISM_ACOUSTID_API_KEY");
        }
    }
    Ok(())
}
