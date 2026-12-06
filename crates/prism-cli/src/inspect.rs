//! `prism-cli db inspect`: migrations applied and row counts per table.

use std::path::Path;

use anyhow::Result;
use serde::Serialize;

use crate::pg::Database;

#[derive(Debug, Serialize)]
pub struct Inspection {
    pub database: String,
    pub server_version: String,
    pub migrations: Vec<Migration>,
    pub tables: Vec<TableCount>,
}

#[derive(Debug, Serialize)]
pub struct Migration {
    pub version: i64,
    pub description: String,
    pub success: bool,
}

#[derive(Debug, Serialize)]
pub struct TableCount {
    pub table: String,
    pub rows: i64,
}

pub async fn inspect(data_dir: &Path, database_url: Option<&str>) -> Result<Inspection> {
    let db = Database::open(data_dir, database_url).await?;
    let pool = db.pool().await?;
    let server_version: String = sqlx::query_scalar("SHOW server_version")
        .fetch_one(&pool)
        .await?;
    let migrations = sqlx::query_as::<_, (i64, String, bool)>(
        "SELECT version, description, success FROM _sqlx_migrations ORDER BY version",
    )
    .fetch_all(&pool)
    .await
    .unwrap_or_default()
    .into_iter()
    .map(|(version, description, success)| Migration {
        version,
        description,
        success,
    })
    .collect();
    let names: Vec<String> = sqlx::query_scalar(
        "SELECT tablename::text FROM pg_tables WHERE schemaname = 'public' AND tablename <> '_sqlx_migrations' ORDER BY tablename",
    )
    .fetch_all(&pool)
    .await?;
    let mut tables = Vec::with_capacity(names.len());
    for t in names {
        let quoted = format!("\"{}\"", t.replace('"', "\"\""));
        let rows: i64 = sqlx::query_scalar(&format!("SELECT count(*) FROM {quoted}"))
            .fetch_one(&pool)
            .await?;
        tables.push(TableCount { table: t, rows });
    }
    pool.close().await;
    Ok(Inspection {
        database: db.source.as_str().to_string(),
        server_version,
        migrations,
        tables,
    })
}
