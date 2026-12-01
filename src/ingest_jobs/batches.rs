use super::repository::{enqueue, QUOTA_LOCK};
use crate::auth::{audit_change, Principal};
use serde::Serialize;
use sqlx::{PgConnection, PgPool, Postgres, Transaction};
use uuid::Uuid;

pub const MAX_FILES: usize = 50;

pub struct FileSpec {
    pub name: String,
    pub bytes: u64,
    pub local_id: Option<String>,
}

#[derive(Serialize)]
pub struct Batch {
    pub id: Uuid,
    pub jobs: Vec<Uuid>,
}

pub async fn create(
    pool: &PgPool,
    who: &Principal,
    files: Vec<FileSpec>,
    budget: u64,
    local: bool,
) -> crate::auth::Result<Option<Batch>> {
    let mut tx = crate::auth::transaction::begin(pool).await?;
    who.maintenance_tx(&mut tx).await?;
    sqlx::query("SELECT pg_advisory_xact_lock($1)")
        .bind(QUOTA_LOCK)
        .execute(&mut *tx)
        .await?;
    let reserved: i64 = sqlx::query_scalar(
        "SELECT coalesce(sum(reserved_bytes),0)::bigint FROM esocial.archive_imports",
    )
    .fetch_one(&mut *tx)
    .await?;
    if files.iter().map(|file| file.bytes).sum::<u64>() > budget.saturating_sub(reserved as u64) {
        return Ok(None);
    }
    let id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO esocial.import_batches(id,state,owner_user,owner_session) VALUES($1,$2,$3,$4)",
    )
    .bind(id)
    .bind(if local { "submitted" } else { "draft" })
    .bind(who.user_id)
    .bind(who.session_id)
    .execute(&mut *tx)
    .await?;
    let mut jobs = Vec::with_capacity(files.len());
    for file in files {
        let job = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO esocial.archive_imports
            (id,batch_id,file_name,source,local_id,reserved_bytes,state)
            VALUES($1,$2,$3,$4,$5,$6,'receiving')",
        )
        .bind(job)
        .bind(id)
        .bind(file.name)
        .bind(if local { "local" } else { "upload" })
        .bind(file.local_id)
        .bind(file.bytes as i64)
        .execute(&mut *tx)
        .await?;
        if local {
            enqueue(&mut tx, job, None).await?;
        }
        jobs.push(job);
    }
    audit_change(
        &mut tx,
        who,
        if local {
            "submit_local_batch"
        } else {
            "create_import_draft"
        },
        "import_batch",
        Some(id.to_string()),
        None,
        None,
    )
    .await?;
    tx.commit().await?;
    Ok(Some(Batch { id, jobs }))
}

pub enum Upload<'a> {
    Missing,
    Ready,
    Write {
        transaction: Transaction<'a, Postgres>,
        bytes: u64,
    },
}

pub async fn start_upload(
    pool: &PgPool,
    id: Uuid,
    who: &Principal,
) -> crate::auth::Result<Upload<'static>> {
    let mut tx = crate::auth::transaction::begin(pool).await?;
    who.maintenance_tx(&mut tx).await?;
    // The batch lock serializes staging, submit and cancellation for this selection.
    let Some(state) = sqlx::query_scalar::<_, String>("SELECT b.state FROM esocial.import_batches b
        JOIN esocial.archive_imports i ON i.batch_id=b.id WHERE i.id=$1 AND i.source='upload' AND b.owner_user=$2 AND b.owner_session=$3
        AND b.touched_at>clock_timestamp()-interval '1 hour' FOR UPDATE OF b")
        .bind(id).bind(who.user_id).bind(who.session_id).fetch_optional(&mut *tx).await? else { return Ok(Upload::Missing) };
    let (bytes, hash): (i64, Option<String>) = sqlx::query_as(
        "SELECT reserved_bytes,source_hash
        FROM esocial.archive_imports WHERE id=$1",
    )
    .bind(id)
    .fetch_one(&mut *tx)
    .await?;
    if hash.is_some() && state != "cancelled" {
        return Ok(Upload::Ready);
    }
    if state != "draft" {
        return Ok(Upload::Missing);
    }
    Ok(Upload::Write {
        transaction: tx,
        bytes: bytes as u64,
    })
}

pub async fn stage(
    mut tx: Transaction<'_, Postgres>,
    id: Uuid,
    size: i64,
    hash: String,
) -> sqlx::Result<()> {
    let batch: Uuid = sqlx::query_scalar(
        "UPDATE esocial.archive_imports SET source_bytes=$2,source_hash=$3
        WHERE id=$1 RETURNING batch_id",
    )
    .bind(id)
    .bind(size)
    .bind(hash)
    .fetch_one(&mut *tx)
    .await?;
    sqlx::query("UPDATE esocial.import_batches SET touched_at=now() WHERE id=$1")
        .bind(batch)
        .execute(&mut *tx)
        .await?;
    tx.commit().await
}

pub async fn submit(pool: &PgPool, batch: Uuid, who: &Principal) -> crate::auth::Result<bool> {
    let mut tx = crate::auth::transaction::begin(pool).await?;
    who.maintenance_tx(&mut tx).await?;
    let state: Option<String> =
        sqlx::query_scalar("SELECT state FROM esocial.import_batches WHERE id=$1 AND owner_user=$2 AND owner_session=$3 AND touched_at>clock_timestamp()-interval '1 hour' FOR UPDATE")
            .bind(batch).bind(who.user_id).bind(who.session_id)
            .fetch_optional(&mut *tx)
            .await?;
    match state.as_deref() {
        Some("submitted") => return Ok(true),
        Some("draft") => {}
        _ => return Ok(false),
    }
    let rows: Vec<(Uuid, Option<i64>, Option<String>)> = sqlx::query_as(
        "SELECT id,source_bytes,source_hash
        FROM esocial.archive_imports WHERE batch_id=$1 ORDER BY id",
    )
    .bind(batch)
    .fetch_all(&mut *tx)
    .await?;
    if rows.is_empty()
        || rows
            .iter()
            .any(|(_, bytes, hash)| bytes.is_none() || hash.is_none())
    {
        return Ok(false);
    }
    for (id, bytes, hash) in rows {
        enqueue(&mut tx, id, bytes.zip(hash)).await?;
    }
    sqlx::query("UPDATE esocial.import_batches SET state='submitted',touched_at=now() WHERE id=$1")
        .bind(batch)
        .execute(&mut *tx)
        .await?;
    audit_change(
        &mut tx,
        who,
        "submit_import_batch",
        "import_batch",
        Some(batch.to_string()),
        None,
        None,
    )
    .await?;
    tx.commit().await?;
    Ok(true)
}

pub async fn cancel(
    pool: &PgPool,
    batch: Uuid,
    who: &Principal,
) -> crate::auth::Result<Option<Vec<Uuid>>> {
    let mut tx = crate::auth::transaction::begin(pool).await?;
    who.maintenance_tx(&mut tx).await?;
    let changed = sqlx::query(
        "UPDATE esocial.import_batches SET state='cancelled' WHERE id=$1 AND owner_user=$2 AND owner_session=$3 AND state='draft'
          AND touched_at>clock_timestamp()-interval '1 hour'",
    )
    .bind(batch).bind(who.user_id).bind(who.session_id)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if changed == 0 {
        return Ok(None);
    }
    let files = mark_cancelled(&mut tx, batch, "batch_cancelled").await?;
    audit_change(
        &mut tx,
        who,
        "cancel_import_draft",
        "import_batch",
        Some(batch.to_string()),
        None,
        None,
    )
    .await?;
    tx.commit().await?;
    Ok(Some(files))
}

pub async fn expire(conn: &mut PgConnection) -> sqlx::Result<()> {
    use sqlx::Connection;
    let mut tx = conn.begin().await?;
    let expired: Vec<Uuid> = sqlx::query_scalar("WITH stale AS (
          SELECT id FROM esocial.import_batches WHERE state='draft' AND touched_at<now()-interval '1 hour'
          LIMIT 25 FOR UPDATE SKIP LOCKED
        ) UPDATE esocial.import_batches b SET state='cancelled' FROM stale s WHERE b.id=s.id RETURNING b.id")
        .fetch_all(&mut *tx).await?;
    for batch in expired {
        mark_cancelled(&mut tx, batch, "upload_interrupted").await?;
    }
    tx.commit().await
}

async fn mark_cancelled(
    conn: &mut PgConnection,
    batch: Uuid,
    code: &str,
) -> sqlx::Result<Vec<Uuid>> {
    sqlx::query_scalar(
        "UPDATE esocial.archive_imports
        SET state='failed',error_code=$2,finished_at=now(),source_hash=NULL,source_bytes=NULL
        WHERE batch_id=$1 AND job_id IS NULL RETURNING id",
    )
    .bind(batch)
    .bind(code)
    .fetch_all(conn)
    .await
}
