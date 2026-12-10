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
        .after_connect(|conn, _| Box::pin(async move {
            monitor_disconnect(conn).await?;
            let restricted: bool = sqlx::query_scalar(
                "SELECT session_user='platform_app' AND current_user=session_user
                    AND current_setting('server_version_num')::int >= 170000
                    AND NOT (rolsuper OR rolcreaterole OR rolcreatedb OR rolbypassrls)
                 FROM pg_roles WHERE rolname=current_user",
            ).fetch_one(conn).await?;
            if !restricted {
                return Err(sqlx::Error::Configuration(
                    "The web service requires PostgreSQL 17+ and the restricted platform_app login".into(),
                ));
            }
            Ok(())
        }))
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

pub async fn worker_connection() -> Result<PgPool> {
    optional_worker_connection()
        .await?
        .context("Configure PLATFORM_WORKER_DATABASE_URL for the restricted platform_worker login")
}

pub async fn optional_worker_connection() -> Result<Option<PgPool>> {
    let url = if let Some(directory) = std::env::var_os("CREDENTIALS_DIRECTORY") {
        let path = std::path::PathBuf::from(directory).join("worker-database-url");
        match tokio::fs::read_to_string(path).await {
            Ok(url) => Some(url),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => return Err(error).context("Cannot read the worker database credential"),
        }
    } else {
        crate::config::setting("PLATFORM_WORKER_DATABASE_URL")?
    };
    let Some(url) = url.filter(|url| !url.trim().is_empty()) else {
        return Ok(None);
    };
    let pool = pool_options()
        .after_connect(|conn, _| Box::pin(monitor_disconnect(conn)))
        .connect(url.trim())
        .await
        .map_err(|_| anyhow::anyhow!("Worker PostgreSQL connection failed"))?;
    let allowed: bool = sqlx::query_scalar(
        "SELECT session_user='platform_worker' AND current_user=session_user
        AND NOT (rolsuper OR rolcreaterole OR rolcreatedb OR rolbypassrls)
        AND NOT has_schema_privilege(current_user,'auth','USAGE')
        AND NOT has_schema_privilege(current_user,'audit','USAGE')
        FROM pg_roles WHERE rolname=current_user",
    )
    .fetch_one(&pool)
    .await?;
    anyhow::ensure!(
        allowed,
        "Worker requires the separate platform_worker role with no auth or audit access"
    );
    Ok(Some(pool))
}

// PostgreSQL can remain blocked on a lock after a client process has exited.
// Enable the server-side socket check so abandoned transactions release locks.
async fn monitor_disconnect(conn: &mut sqlx::PgConnection) -> sqlx::Result<()> {
    sqlx::query("SET client_connection_check_interval = '1s'")
        .execute(conn)
        .await?;
    Ok(())
}
