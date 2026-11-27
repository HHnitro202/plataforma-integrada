use anyhow::{Context, Result};
use platform_core::PlatformStatus;
use sqlx::{postgres::PgPoolOptions, PgPool};
use std::{sync::OnceLock, time::Duration};

static POOL: OnceLock<PgPool> = OnceLock::new();

fn database_url() -> Result<String> {
    crate::config::setting("DATABASE_URL")?
        .context("Set DATABASE_URL in the environment or in the project root .env")
}

fn pool_options() -> PgPoolOptions {
    PgPoolOptions::new()
        .max_connections(8)
        .acquire_timeout(Duration::from_secs(5))
}

pub async fn connect() -> Result<PgPool> {
    pool_options()
        .connect(&database_url()?)
        .await
        .context("PostgreSQL connection failed")
}

pub fn connect_lazy() -> Result<PgPool> {
    pool_options()
        .connect_lazy(&database_url()?)
        .context("Invalid PostgreSQL connection settings")
}

pub fn install(pool: PgPool) -> Result<()> {
    POOL.set(pool)
        .map_err(|_| anyhow::anyhow!("database already initialized"))
}

pub fn pool() -> Result<&'static PgPool> {
    POOL.get().context("database is not initialized")
}

pub async fn status() -> Result<PlatformStatus> {
    status_for(pool()?).await
}

pub(crate) async fn status_for(pool: &PgPool) -> Result<PlatformStatus> {
    let (companies, queued, completed): (i64, i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM core.companies), \
         (SELECT count(*) FROM jobs.queue WHERE status = 'queued'), \
         (SELECT count(*) FROM jobs.queue WHERE status = 'done')",
    )
    .fetch_one(pool)
    .await?;
    Ok(PlatformStatus {
        companies,
        queued,
        completed,
    })
}

pub(crate) async fn probe(pool: &PgPool) -> std::result::Result<Option<i64>, sqlx::Error> {
    sqlx::query_scalar(
            "WITH candidate AS (SELECT id FROM jobs.queue WHERE status='queued' AND kind='system.probe' \
             ORDER BY id LIMIT 1 FOR UPDATE SKIP LOCKED) \
             UPDATE jobs.queue q SET status='done', completed_at=now() FROM candidate c \
             WHERE q.id=c.id RETURNING q.id"
        ).fetch_optional(pool).await
}
