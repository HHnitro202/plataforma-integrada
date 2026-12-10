use super::{repository as db, storage, Config};
use anyhow::{Context, Result};
use module_esocial::{
    ingestion::{index_source, Progress, SourceDocument},
    model::ErrorCode,
    payroll::ProcessingError,
};
use sha2::{Digest, Sha256};
use sqlx::{PgConnection, PgPool};
use std::{
    io,
    time::{Duration, Instant},
};
use tokio::sync::{mpsc, watch, OwnedSemaphorePermit};

const BATCH: usize = 128;
const SLOT_LOCK: i32 = 21122;

fn status_key(config: &Config) -> i64 {
    let mut hash = Sha256::new();
    hash.update(b"platform/esocial/worker-storage\0");
    hash.update(config.store.root.as_os_str().as_encoded_bytes());
    i64::from_be_bytes(
        hash.finalize()[..8]
            .try_into()
            .expect("SHA-256 contains eight bytes"),
    )
}

pub(super) async fn available(pool: &PgPool, config: &Config) -> sqlx::Result<bool> {
    let key = status_key(config) as u64;
    sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM pg_locks
        WHERE locktype='advisory' AND mode='ShareLock' AND granted AND objsubid=1
          AND database=(SELECT oid FROM pg_database WHERE datname=current_database())
          AND classid::bigint=$1 AND objid::bigint=$2)",
    )
    .bind((key >> 32) as i64)
    .bind((key & u64::from(u32::MAX)) as i64)
    .fetch_one(pool)
    .await
}

pub async fn run(pool: PgPool, config: Config, once: bool) -> Result<()> {
    let (_keep_running, stop) = watch::channel(false);
    run_until(pool, config, once, stop).await
}

pub async fn run_until(
    pool: PgPool,
    mut config: Config,
    once: bool,
    stop: watch::Receiver<bool>,
) -> Result<()> {
    config.worker_scratch = Some(
        config
            .store
            .worker_scratch(config.worker_scratch.as_deref())?,
    );
    if once {
        let mut conn = pool.acquire().await?;
        conn.close_on_drop();
        for slot in 1..=config.concurrency {
            if claim_slot(&mut conn, slot).await? {
                process_next(&mut conn, &config, &stop).await?;
                return Ok(());
            }
        }
        anyhow::bail!("All eSocial worker slots are occupied");
    }
    let mut wait = stop.clone();
    let mut tasks = tokio::task::JoinSet::new();
    for slot in 1..=config.concurrency {
        tasks.spawn(slot_loop(pool.clone(), config.clone(), slot, wait.clone()));
    }

    let mut ticker = tokio::time::interval(Duration::from_secs(3));
    loop {
        tokio::select! {
            biased;
            _ = async { let _ = wait.wait_for(|requested| *requested).await; } => break,
            _ = ticker.tick() => {
                match crate::db::probe(&pool).await {
                    Ok(Some(id)) => println!("Completed probe job {id}"),
                    Ok(None) => {},
                    Err(_) => eprintln!("Worker query failed; retrying"),
                }
            }
        }
    }
    while let Some(result) = tasks.join_next().await {
        result?;
    }
    Ok(())
}

async fn slot_loop(pool: PgPool, config: Config, slot: i32, mut stop: watch::Receiver<bool>) {
    while !*stop.borrow() {
        if let Err(_) = serve_slot(&pool, &config, slot, &mut stop).await {
            eprintln!("eSocial worker connection interrupted");
        }
        if wait_or_stop(&mut stop).await {
            break;
        }
    }
}

async fn wait_or_stop(stop: &mut watch::Receiver<bool>) -> bool {
    if *stop.borrow() {
        return true;
    }
    tokio::select! {
        _=tokio::time::sleep(Duration::from_millis(750))=>false,
        _=stop.changed()=>true,
    }
}

async fn claim_slot(conn: &mut PgConnection, slot: i32) -> Result<bool> {
    Ok(sqlx::query_scalar("SELECT pg_try_advisory_lock($1,$2)")
        .bind(SLOT_LOCK)
        .bind(slot)
        .fetch_one(conn)
        .await?)
}

async fn serve_slot(
    pool: &PgPool,
    config: &Config,
    slot: i32,
    stop: &mut watch::Receiver<bool>,
) -> Result<()> {
    let mut conn = pool.acquire().await?;
    conn.close_on_drop();
    if !claim_slot(&mut conn, slot).await? {
        return Ok(());
    }
    // The session marks this storage root online until the connection closes.
    sqlx::query("SELECT pg_advisory_lock_shared($1)")
        .bind(status_key(config))
        .execute(&mut *conn)
        .await?;
    let mut last_cleanup = None;
    loop {
        if *stop.borrow() {
            return Ok(());
        }
        if slot == 1
            && last_cleanup.is_none_or(|last: Instant| last.elapsed() >= Duration::from_secs(60))
        {
            super::batches::expire(&mut conn).await?;
            let expired = db::expired_uploads(&mut conn).await?;
            let store = config.store.clone();
            let cleaned = tokio::task::spawn_blocking(move || {
                expired
                    .into_iter()
                    .filter(|id| store.remove(*id).is_ok())
                    .collect::<Vec<_>>()
            })
            .await?;
            for id in cleaned {
                db::cleanup_upload(pool, id, true, "upload_interrupted").await?;
            }
            last_cleanup = Some(Instant::now());
        }
        if !process_next(&mut conn, config, stop).await? && wait_or_stop(stop).await {
            return Ok(());
        }
    }
}

async fn process_next(
    conn: &mut PgConnection,
    config: &Config,
    stop: &watch::Receiver<bool>,
) -> Result<bool> {
    let allow_directory = config.local_snapshots.available_permits() != 0;
    for (candidate, needs_source) in db::candidates(conn, allow_directory).await? {
        if *stop.borrow() {
            return Ok(false);
        }
        // A busy source directory must leave other directory jobs queued and
        // allow uploads with retained bytes to reach a free slot.
        let permit = if needs_source {
            let Ok(permit) = config.local_snapshots.clone().try_acquire_owned() else {
                continue;
            };
            Some(permit)
        } else {
            None
        };
        // Session locks survive batch commits. They disappear when the worker
        // process or connection dies, making an interrupted job reclaimable.
        let locked: bool = sqlx::query_scalar("SELECT pg_try_advisory_lock($1)")
            .bind(-candidate)
            .fetch_one(&mut *conn)
            .await?;
        if !locked {
            continue;
        }
        if *stop.borrow() {
            sqlx::query("SELECT pg_advisory_unlock($1)")
                .bind(-candidate)
                .execute(&mut *conn)
                .await?;
            return Ok(false);
        }
        let job = db::claim(conn, candidate).await?;
        if let Some(job) = job {
            attempt(conn, config, &job, permit).await?;
        }
        sqlx::query("SELECT pg_advisory_unlock($1)")
            .bind(-candidate)
            .execute(&mut *conn)
            .await?;
        return Ok(true);
    }
    Ok(false)
}

struct AttemptError {
    code: &'static str,
    retry: bool,
}

impl AttemptError {
    fn source(error: anyhow::Error) -> Self {
        match error.to_string().as_str() {
            "source_limit" | "empty_source" => Self {
                code: "source_limit",
                retry: false,
            },
            "source_changed" => Self {
                code: "source_changed",
                retry: false,
            },
            _ => Self {
                code: "source_unavailable",
                retry: true,
            },
        }
    }
    fn parse(error: anyhow::Error) -> Self {
        match error
            .downcast_ref::<ProcessingError>()
            .map(|error| error.code)
        {
            Some(ErrorCode::ArchiveLimit) => Self {
                code: "archive_limit",
                retry: false,
            },
            Some(ErrorCode::InvalidXml) => Self {
                code: "invalid_xml",
                retry: false,
            },
            Some(ErrorCode::InvalidArchive | ErrorCode::UnsupportedFormat) => Self {
                code: "invalid_archive",
                retry: false,
            },
            _ => Self {
                code: "storage_or_read_error",
                retry: true,
            },
        }
    }
    fn database() -> Self {
        Self {
            code: "database_unavailable",
            retry: true,
        }
    }
    fn interruption() -> Self {
        Self {
            code: "interrupted",
            retry: true,
        }
    }
}

async fn attempt(
    conn: &mut PgConnection,
    config: &Config,
    job: &db::Job,
    permit: Option<OwnedSemaphorePermit>,
) -> Result<()> {
    let started = Instant::now();
    let mut database = Duration::ZERO;
    let outcome = import(conn, config, job, &mut database, permit).await;
    if let Err(error) = outcome {
        db::fail(conn, job, error.code, error.retry).await?;
    }
    let _ = db::metrics(
        conn,
        job.id,
        started.elapsed().as_millis() as i64,
        database.as_millis() as i64,
    )
    .await;
    Ok(())
}

async fn import(
    conn: &mut PgConnection,
    config: &Config,
    job: &db::Job,
    database: &mut Duration,
    permit: Option<OwnedSemaphorePermit>,
) -> std::result::Result<(), AttemptError> {
    let store = config.store.clone();
    let local = config.local.clone();
    let limit = config
        .max_bytes
        .min(job.source_bytes.unwrap_or(job.reserved_bytes) as u64);
    let id = job.id;
    let object = job.retained_source_id.unwrap_or(id);
    let local_id = job.local_id.clone();
    let known = job.source_bytes.zip(job.source_hash.clone());
    let from_directory = known.is_none();
    let scratch = config
        .worker_scratch
        .clone()
        .expect("worker scratch is initialized");
    let snapshot_dir = scratch.clone();
    let source = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        let snapshot = if let Some(known) = known {
            known
        } else {
            let local_id = local_id.context("missing local source")?;
            let local = local.context("local source disabled")?;
            store.snapshot(
                id,
                || {
                    let local = crate::esocial_http::local::LocalDirectory::open(&local)?;
                    local.file(&local_id).map_err(|_| {
                        io::Error::new(io::ErrorKind::NotFound, "local source unavailable")
                    })
                },
                limit,
            )?
        };
        let verified =
            storage::verified_snapshot(store.read(object)?, limit, &snapshot, &snapshot_dir)?;
        Ok::<_, anyhow::Error>((verified, snapshot))
    });
    let source = if from_directory {
        tokio::time::timeout(Duration::from_secs(120), source)
            .await
            .map_err(|_| AttemptError::source(anyhow::anyhow!("local source timed out")))?
    } else {
        source.await
    }
    .map_err(|_| AttemptError::interruption())?
    .map_err(AttemptError::source)?;

    let (file, (size, hash)) = source;
    if job.source_hash.is_none() {
        let at = Instant::now();
        db::snapshot(conn, id, size, &hash)
            .await
            .map_err(|_| AttemptError::database())?;
        *database += at.elapsed();
    }
    let cadastral_only = job.cadastral_only;
    let (send, mut receive) = mpsc::channel::<(Vec<SourceDocument>, Progress)>(2);
    let parse = tokio::task::spawn_blocking(move || {
        let mut buffer = Vec::with_capacity(BATCH);
        let mut buffered_bytes = 0;
        let progress = index_source(
            file,
            limit,
            &scratch,
            cadastral_only,
            |document, progress| {
                buffered_bytes += document.xml_bytes as usize;
                buffer.push(document);
                if buffer.len() >= BATCH || buffered_bytes >= 2 * 1024 * 1024 {
                    send.blocking_send((
                        std::mem::replace(&mut buffer, Vec::with_capacity(BATCH)),
                        progress,
                    ))
                    .map_err(|_| anyhow::anyhow!("import receiver stopped"))?;
                    buffered_bytes = 0;
                }
                Ok(())
            },
        )?;
        if !buffer.is_empty() {
            send.blocking_send((buffer, progress))
                .map_err(|_| anyhow::anyhow!("import receiver stopped"))?;
        }
        Ok::<_, anyhow::Error>(progress)
    });
    while let Some((batch, progress)) = receive.recv().await {
        let at = Instant::now();
        if db::batch(conn, id, batch, progress).await.is_err() {
            drop(receive);
            let _ = parse.await;
            return Err(AttemptError::database());
        }
        *database += at.elapsed();
    }
    let progress = parse
        .await
        .map_err(|_| AttemptError::interruption())?
        .map_err(AttemptError::parse)?;
    let at = Instant::now();
    db::complete(conn, job, progress).await.map_err(|error| {
        if error.to_string() == "cadastral_reconciliation_limit" {
            AttemptError {
                code: "cadastral_reconciliation_limit",
                retry: false,
            }
        } else {
            AttemptError::database()
        }
    })?;
    *database += at.elapsed();
    Ok(())
}
