pub mod embedded;
pub mod repos;

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use prism_core::{PrismError, Result};
use sqlx::postgres::PgPoolOptions;
use sqlx::PgPool;

use crate::embedded::EmbeddedPostgres;

#[derive(Clone)]
pub struct PrismDb {
    pool: PgPool,
    embedded: Arc<Mutex<Option<EmbeddedPostgres>>>,
}

impl PrismDb {
    /// Connects to an external PostgreSQL database when `database_url` is `Some`,
    /// or launches a managed local embedded PostgreSQL subprocess inside `data_dir/pgdata`.
    pub async fn connect(data_dir: &Path, database_url: Option<&str>) -> Result<Self> {
        let (embedded_pg, url) = match database_url {
            Some(url) if !url.trim().is_empty() => (None, url.trim().to_string()),
            _ => {
                let (pg, url) = EmbeddedPostgres::start(data_dir).await?;
                (Some(pg), url)
            }
        };

        // Each background job can hold a lock connection while it queries on another; the rest
        // serve the API.
        let pool = PgPoolOptions::new()
            .max_connections((prism_core::background_job_workers() * 2 + 16).min(80) as u32)
            .acquire_timeout(Duration::from_secs(10))
            .connect(&url)
            .await
            .map_err(|e| PrismError::Database(format!("failed to connect to PostgreSQL: {e}")))?;

        sqlx::migrate!("./migrations")
            .run(&pool)
            .await
            .map_err(|e| PrismError::Database(format!("database migration failed: {e}")))?;

        Ok(Self {
            pool,
            embedded: Arc::new(Mutex::new(embedded_pg)),
        })
    }

    pub fn pool(&self) -> &PgPool {
        &self.pool
    }

    pub fn is_embedded(&self) -> bool {
        self.embedded.lock().map(|g| g.is_some()).unwrap_or(false)
    }

    pub async fn shutdown(&self) {
        self.pool.close().await;
        if let Ok(mut guard) = self.embedded.lock() {
            if let Some(mut pg) = guard.take() {
                pg.stop_sync();
            }
        }
    }
}
