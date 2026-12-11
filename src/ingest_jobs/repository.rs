use crate::auth::{audit_change, Principal};
use module_esocial::{
    import_model::{ImportSummary, Publication},
    ingestion::{Progress, SourceDocument, SourceMode},
};
use sqlx::{types::Json, Connection, FromRow, PgConnection, PgPool, Postgres, QueryBuilder};
use uuid::Uuid;

type Result<T> = std::result::Result<T, sqlx::Error>;

pub(super) const QUOTA_LOCK: i64 = 21121;
const KIND: &str = "esocial.archive";
// Older workers can keep processing ordinary imports during a rolling upgrade.
const ABSENCE_BACKFILL_KIND: &str = "esocial.absence-backfill-v1";
const CADASTRAL_BACKFILL_KIND: &str = "esocial.cadastral-backfill";

pub async fn reserve(
    pool: &PgPool,
    who: &Principal,
    id: Uuid,
    local: Option<&str>,
    size: u64,
    budget: u64,
) -> crate::auth::Result<bool> {
    let mut tx = crate::auth::transaction::begin(pool).await?;
    who.maintenance_tx(&mut tx).await?;
    sqlx::query("SELECT pg_advisory_xact_lock($1)")
        .bind(QUOTA_LOCK)
        .execute(&mut *tx)
        .await?;
    let used: i64 = sqlx::query_scalar(
        "SELECT coalesce(sum(reserved_bytes),0)::bigint FROM esocial.archive_imports",
    )
    .fetch_one(&mut *tx)
    .await?;
    if budget.saturating_sub(used as u64) < size {
        return Ok(false);
    }
    sqlx::query("INSERT INTO esocial.archive_imports(id,source,local_id,reserved_bytes,state) VALUES($1,$2,$3,$4,'receiving')")
        .bind(id).bind(if local.is_some() {"local"} else {"upload"}).bind(local).bind(size as i64).execute(&mut *tx).await?;
    if local.is_some() && enqueue(&mut tx, id, None).await? {
        audit_enqueue(&mut tx, who, id, "submit_local_import").await?;
    }
    tx.commit().await?;
    Ok(true)
}

pub async fn finish_upload(
    pool: &PgPool,
    id: Uuid,
    source: (i64, String),
    who: &Principal,
) -> crate::auth::Result<bool> {
    let mut tx = crate::auth::transaction::begin(pool).await?;
    who.maintenance_tx(&mut tx).await?;
    let queued = enqueue(&mut tx, id, Some(source)).await?;
    if queued {
        audit_enqueue(&mut tx, who, id, "submit_upload").await?;
        tx.commit().await?;
    }
    Ok(queued)
}

async fn audit_enqueue(
    tx: &mut sqlx::Transaction<'_, Postgres>,
    who: &Principal,
    id: Uuid,
    action: &str,
) -> Result<()> {
    let job = sqlx::query_scalar("SELECT job_id FROM esocial.archive_imports WHERE id=$1")
        .bind(id)
        .fetch_one(&mut **tx)
        .await?;
    audit_change(
        tx,
        who,
        action,
        "archive_import",
        Some(id.to_string()),
        None,
        job,
    )
    .await
}

pub(super) async fn enqueue(
    conn: &mut PgConnection,
    id: Uuid,
    source: Option<(i64, String)>,
) -> Result<bool> {
    let receiving:Option<i64>=sqlx::query_scalar("SELECT reserved_bytes FROM esocial.archive_imports WHERE id=$1 AND state='receiving' FOR UPDATE")
        .bind(id).fetch_optional(&mut *conn).await?;
    let Some(reserved) = receiving else {
        return Ok(false);
    };
    let job: i64 = sqlx::query_scalar("INSERT INTO jobs.queue(kind) VALUES($1) RETURNING id")
        .bind(KIND)
        .fetch_one(&mut *conn)
        .await?;
    let (size, hash) = source.map_or((None, None), |(size, hash)| (Some(size), Some(hash)));
    sqlx::query(
        "UPDATE esocial.archive_imports SET job_id=$2,state='queued',available_at=now(),
                 reserved_bytes=coalesce($3,$5),source_bytes=$3,source_hash=$4 WHERE id=$1",
    )
    .bind(id)
    .bind(job)
    .bind(size)
    .bind(hash)
    .bind(reserved)
    .execute(conn)
    .await?;
    Ok(true)
}

pub async fn cleanup_upload(pool: &PgPool, id: Uuid, release: bool, code: &str) -> Result<()> {
    sqlx::query("UPDATE esocial.archive_imports SET state='failed',error_code=coalesce(error_code,$2),finished_at=coalesce(finished_at,now()),
        reserved_bytes=CASE WHEN $3 THEN 0 ELSE reserved_bytes END
        WHERE id=$1 AND job_id IS NULL AND state IN ('receiving','failed')")
        .bind(id).bind(code).bind(release).execute(pool).await?;
    Ok(())
}

pub async fn expired_uploads(conn: &mut PgConnection) -> Result<Vec<Uuid>> {
    sqlx::query_scalar("WITH expired AS (
        SELECT id FROM esocial.archive_imports WHERE job_id IS NULL AND reserved_bytes>0
          AND ((batch_id IS NULL AND created_at<now()-interval '1 hour')
            OR (batch_id IS NOT NULL AND state='failed')) ORDER BY created_at LIMIT 25 FOR UPDATE SKIP LOCKED
        ) UPDATE esocial.archive_imports i SET state='failed', error_code=coalesce(i.error_code,'upload_interrupted'),
            finished_at=coalesce(i.finished_at,now()) FROM expired WHERE i.id=expired.id RETURNING i.id")
        .fetch_all(conn).await
}

#[derive(FromRow, Debug)]
pub struct Job {
    pub id: Uuid,
    pub job_id: i64,
    pub local_id: Option<String>,
    pub source_bytes: Option<i64>,
    pub reserved_bytes: i64,
    pub source_hash: Option<String>,
    pub attempts: i32,
    pub max_attempts: i32,
    pub retained_source_id: Option<Uuid>,
    pub cadastral_only: bool,
    pub kind: String,
}

impl Job {
    pub(super) fn source_mode(&self) -> SourceMode {
        match self.kind.as_str() {
            ABSENCE_BACKFILL_KIND => SourceMode::Absences,
            _ if self.cadastral_only => SourceMode::Cadastral,
            _ => SourceMode::Full,
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum Recovery {
    Payroll,
    Registry,
    Absences,
}

impl Recovery {
    fn kind(self) -> &'static str {
        match self {
            Self::Payroll => KIND,
            Self::Registry => CADASTRAL_BACKFILL_KIND,
            Self::Absences => ABSENCE_BACKFILL_KIND,
        }
    }

    fn action(self) -> &'static str {
        match self {
            Self::Payroll => "reprocess_import",
            Self::Registry => "cadastral_backfill",
            Self::Absences => "absence_backfill",
        }
    }
}

pub async fn candidates(
    conn: &mut PgConnection,
    allow_directory: bool,
) -> Result<Vec<(i64, bool)>> {
    sqlx::query_as(
        "SELECT q.id, (i.source_bytes IS NULL OR i.source_hash IS NULL)
        FROM jobs.queue q JOIN esocial.archive_imports i ON i.job_id=q.id
        WHERE q.kind IN ($2,$3,$4) AND q.status='queued' AND EXISTS (SELECT FROM jobs.legacy_publication_approvals a WHERE a.job_id=q.id AND a.source_hash=i.source_hash) AND
        (i.state='running' OR (i.state='queued' AND i.available_at<=now()))
        AND ($1 OR (i.source_bytes IS NOT NULL AND i.source_hash IS NOT NULL))
        ORDER BY q.id LIMIT 32",
    )
    .bind(allow_directory)
    .bind(KIND)
    .bind(CADASTRAL_BACKFILL_KIND)
    .bind(ABSENCE_BACKFILL_KIND)
    .fetch_all(conn)
    .await
}

pub async fn claim(conn: &mut PgConnection, job_id: i64) -> Result<Option<Job>> {
    let mut tx = conn.begin().await?;
    let job=sqlx::query_as::<_,Job>("UPDATE esocial.archive_imports SET state='running',
        attempts=attempts+1,started_at=now(),finished_at=NULL,error_code=NULL,entries=0,xml_documents=0,nested_archives=0,
        remuneration_events=0,new_event_documents=0,expanded_bytes=0,worker_ms=0,db_ms=0
        WHERE job_id=$1 AND EXISTS (SELECT FROM jobs.legacy_publication_approvals a WHERE a.job_id=$1 AND a.source_hash=archive_imports.source_hash) AND attempts<max_attempts AND (state='running' OR (state='queued' AND available_at<=now()))
        RETURNING id,job_id,local_id,source_bytes,reserved_bytes,source_hash,attempts,max_attempts,retained_source_id,cadastral_only, (SELECT kind FROM jobs.queue WHERE id=$1) AS kind")
        .bind(job_id).fetch_optional(&mut *tx).await?;
    if let Some(job) = &job {
        sqlx::query("DELETE FROM esocial.archive_import_documents WHERE import_id=$1")
            .bind(job.id)
            .execute(&mut *tx)
            .await?;
    } else {
        let ended=sqlx::query("UPDATE esocial.archive_imports SET state='failed',finished_at=now(),error_code='interrupted'
            WHERE job_id=$1 AND EXISTS (SELECT FROM jobs.legacy_publication_approvals a WHERE a.job_id=$1 AND a.source_hash=archive_imports.source_hash) AND state='running' AND attempts>=max_attempts").bind(job_id).execute(&mut *tx).await?;
        if ended.rows_affected() != 0 {
            finish_queue(&mut tx, job_id).await?;
        }
    }
    tx.commit().await?;
    Ok(job)
}

pub async fn snapshot(conn: &mut PgConnection, id: Uuid, size: i64, hash: &str) -> Result<()> {
    sqlx::query("UPDATE esocial.archive_imports SET source_bytes=$2,reserved_bytes=$2,source_hash=$3 WHERE id=$1")
        .bind(id).bind(size).bind(hash).execute(conn).await?;
    Ok(())
}

pub async fn batch(
    conn: &mut PgConnection,
    id: Uuid,
    documents: Vec<SourceDocument>,
    progress: Progress,
) -> Result<()> {
    let mut tx = conn.begin().await?;
    let mut query=QueryBuilder::<Postgres>::new("INSERT INTO esocial.archive_import_documents (import_id,ordinal,xml_hash,xml_bytes,metadata,business,cadastral) ");
    query.push_values(documents, |mut row, doc| {
        row.push_bind(id)
            .push_bind(doc.ordinal)
            .push_bind(doc.xml_hash)
            .push_bind(doc.xml_bytes)
            .push_bind(doc.metadata.map(Json))
            .push_bind(doc.business.map(Json))
            .push_bind(doc.cadastral.map(Json));
    });
    query.build().execute(&mut *tx).await?;
    persist_progress(&mut tx, id, progress).await?;
    tx.commit().await
}

async fn persist_progress(conn: &mut PgConnection, id: Uuid, p: Progress) -> Result<()> {
    sqlx::query(
        "UPDATE esocial.archive_imports SET entries=$2,xml_documents=$3,nested_archives=$4,
        remuneration_events=$5,expanded_bytes=$6 WHERE id=$1",
    )
    .bind(id)
    .bind(p.entries)
    .bind(p.xml_documents)
    .bind(p.nested_archives)
    .bind(p.remuneration_events)
    .bind(p.expanded_bytes)
    .execute(conn)
    .await?;
    Ok(())
}

async fn hold_without_approval(
    tx: &mut sqlx::Transaction<'_, Postgres>,
    job: &Job,
) -> Result<bool> {
    let approval: Option<i64> = sqlx::query_scalar("SELECT jobs.lock_legacy_approval($1,$2)")
        .bind(job.job_id)
        .bind(&job.source_hash)
        .fetch_one(&mut **tx)
        .await?;
    if approval.is_some() {
        return Ok(false);
    }
    put_on_hold(tx, job).await?;

    Ok(true)
}

async fn put_on_hold(tx: &mut sqlx::Transaction<'_, Postgres>, job: &Job) -> Result<()> {
    sqlx::query(
        "UPDATE esocial.archive_imports SET state='queued',attempts=greatest(0,attempts-1)
        WHERE id=$1 AND state='running'",
    )
    .bind(job.id)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

pub async fn complete(
    conn: &mut PgConnection,
    job: &Job,
    progress: Progress,
) -> anyhow::Result<u64> {
    let mut tx = conn.begin().await?;
    let approved: bool = sqlx::query_scalar("SELECT jobs.begin_legacy_publication($1,$2)")
        .bind(job.job_id)
        .bind(&job.source_hash)
        .fetch_one(&mut *tx)
        .await?;
    if !approved {
        put_on_hold(&mut tx, job).await?;
        tx.commit().await?;
        return Ok(0);
    }
    let cadastral_only = !matches!(job.source_mode(), SourceMode::Full);
    let inserted = if cadastral_only {
        0
    } else {
        super::reconcile_store::lock(&mut tx).await?;
        publish_payroll(&mut tx, job.id).await?
    };
    let cadastral = super::cadastral_store::publish(&mut tx, job.id).await?;
    persist_progress(&mut tx, job.id, progress).await?;
    let publication = if cadastral_only {
        None
    } else {
        Some(Json(
            publication_summary(&mut tx, job.id, inserted as i64).await?,
        ))
    };
    sqlx::query(
        "UPDATE esocial.archive_imports SET state='completed',finished_at=now(),
          new_event_documents=$2,publication_summary=$3,cadastral_summary=$4 WHERE id=$1",
    )
    .bind(job.id)
    .bind(inserted as i64)
    .bind(publication)
    .bind(Json(cadastral))
    .execute(&mut *tx)
    .await?;
    finish_queue(&mut tx, job.job_id).await?;
    tx.commit().await?;
    Ok(inserted)
}

async fn publish_payroll(conn: &mut PgConnection, id: Uuid) -> Result<u64> {
    let inserted = sqlx::query(
        "INSERT INTO esocial.imported_event_documents(xml_hash,metadata)
        SELECT DISTINCT ON (xml_hash) xml_hash,metadata FROM esocial.archive_import_documents
        WHERE import_id=$1 AND metadata IS NOT NULL ORDER BY xml_hash
        ON CONFLICT (xml_hash) DO NOTHING",
    )
    .bind(id)
    .execute(&mut *conn)
    .await?
    .rows_affected();
    sqlx::query("UPDATE esocial.imported_event_documents d
        SET metadata=d.metadata||jsonb_build_object('rubric_evidence',new.metadata->'rubric_evidence')
        FROM esocial.archive_import_documents new
        WHERE new.import_id=$1 AND new.xml_hash=d.xml_hash
          AND new.metadata ? 'rubric_evidence' AND NOT d.metadata ? 'rubric_evidence'")
        .bind(id).execute(&mut *conn).await?;
    super::reconcile_store::publish(conn, id).await?;
    Ok(inserted)
}

pub async fn metrics(conn: &mut PgConnection, id: Uuid, worker_ms: i64, db_ms: i64) -> Result<()> {
    sqlx::query("UPDATE esocial.archive_imports SET worker_ms=$2, db_ms=$3 WHERE id=$1")
        .bind(id)
        .bind(worker_ms)
        .bind(db_ms)
        .execute(conn)
        .await?;
    Ok(())
}

async fn finish_queue(conn: &mut PgConnection, job: i64) -> Result<()> {
    sqlx::query("UPDATE jobs.queue SET status='done',completed_at=now() WHERE id=$1")
        .bind(job)
        .execute(conn)
        .await?;
    Ok(())
}

pub async fn fail(conn: &mut PgConnection, job: &Job, code: &str, retry: bool) -> Result<()> {
    let mut tx = conn.begin().await?;
    if hold_without_approval(&mut tx, job).await? {
        return tx.commit().await;
    }

    if retry && job.attempts < job.max_attempts {
        sqlx::query(
            "UPDATE esocial.archive_imports SET state='queued',error_code=$2,
            available_at=now()+make_interval(secs => 15 * least($3, 10)) WHERE id=$1 AND state='running'",
        )
        .bind(job.id)
        .bind(code)
        .bind(job.attempts)
        .execute(&mut *tx)
        .await?;
    } else {
        let failed = sqlx::query("UPDATE esocial.archive_imports SET state='failed',error_code=$2,finished_at=now() WHERE id=$1 AND state='running'")
            .bind(job.id).bind(code).execute(&mut *tx).await?;
        if failed.rows_affected() > 0 {
            finish_queue(&mut tx, job.job_id).await?;
        }
    }
    tx.commit().await
}

pub async fn retry(pool: &PgPool, id: Uuid, who: &Principal) -> crate::auth::Result<bool> {
    let mut tx = crate::auth::transaction::begin(pool).await?;
    who.maintenance_tx(&mut tx).await?;
    let scope = who.company_scope(&mut *tx, "imports.submit", true).await?;
    if !scope.authorized() || !job_access(&mut *tx, id, who.user_id, &scope.ids, true).await? {
        return Err(crate::auth::Error::Denied);
    }
    let job: Option<i64> = sqlx::query_scalar(
        "UPDATE esocial.archive_imports SET state='queued',
        available_at=now(),finished_at=NULL,max_attempts=attempts+3 WHERE id=$1 AND state='failed'
        AND retained_source_id IS NULL AND job_id IS NOT NULL RETURNING job_id",
    )
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?;
    let Some(job) = job else {
        return Ok(false);
    };
    sqlx::query("SELECT jobs.requeue_failed_archive($1)")
        .bind(job)
        .execute(&mut *tx)
        .await?;
    audit_change(
        &mut tx,
        who,
        "retry_import",
        "archive_import",
        Some(id.to_string()),
        None,
        Some(job),
    )
    .await?;
    tx.commit().await?;
    Ok(true)
}

pub async fn history(
    pool: &PgPool,
    user: Uuid,
    scope: &[i64],
) -> Result<Vec<(Json<ImportSummary>, Option<Uuid>)>> {
    sqlx::query_as(
        "SELECT jsonb_build_object(
        'id',id, 'source',source, 'state',state, 'source_bytes',source_bytes,
        'created_at',created_at, 'finished_at',finished_at,
        'next_attempt',CASE WHEN state='queued' AND attempts>0 THEN available_at END,
        'attempts',attempts,'max_attempts',max_attempts,'error_code',
        CASE WHEN i.state='queued' AND NOT EXISTS (SELECT FROM jobs.legacy_publication_approvals a
            WHERE a.job_id=i.job_id AND a.source_hash=i.source_hash) THEN 'waiting_authorization' ELSE error_code END,
        'entries',entries,'xml_documents',xml_documents,'nested_archives',nested_archives,
        'remuneration_events',remuneration_events,'new_event_documents',new_event_documents,
        'expanded_bytes',expanded_bytes,'worker_ms',worker_ms,'db_ms',db_ms,
        'can_retry',state='failed' AND retained_source_id IS NULL AND job_id IS NOT NULL,
        'reprocess_of',reprocess_of,'batch_id',batch_id,'file_name',file_name,
        'publication',publication_summary - ARRAY['employers','event_types','competences'],
        'retained',false, 'cadastral_only',cadastral_only,'cadastral',cadastral_summary,
        'absence_backfill',coalesce((SELECT q.kind=$3 FROM jobs.queue q WHERE q.id=i.job_id),false)),
        CASE WHEN state IN ('completed','failed') AND source_hash IS NOT NULL
            THEN coalesce(retained_source_id,id) END
        FROM esocial.archive_imports i WHERE
           (i.state <> 'completed' AND EXISTS (SELECT FROM esocial.import_batches b WHERE b.id=i.batch_id AND b.owner_user=$1))
        OR (i.state='completed' AND EXISTS (SELECT FROM auth.published_import_companies v WHERE v.import_id=i.id)
             AND NOT EXISTS (SELECT FROM auth.published_import_companies v WHERE v.import_id=i.id
                 AND (v.company_id IS NULL OR NOT(v.company_id=ANY($2)))))
        OR (EXISTS (SELECT FROM jobs.queue q WHERE q.id=i.job_id AND q.kind=$3)
             AND EXISTS (SELECT FROM auth.published_import_companies v WHERE v.import_id=i.reprocess_of)
             AND NOT EXISTS (SELECT FROM auth.published_import_companies v WHERE v.import_id=i.reprocess_of
                 AND (v.company_id IS NULL OR NOT(v.company_id=ANY($2)))))
        ORDER BY created_at DESC,id DESC LIMIT 100",
    )
    .bind(user).bind(scope).bind(ABSENCE_BACKFILL_KIND)
    .fetch_all(pool)
    .await
}

async fn publication_summary(
    conn: &mut PgConnection,
    import: Uuid,
    new: i64,
) -> Result<Publication> {
    sqlx::query_scalar::<_, Json<Publication>>(include_str!("publication.sql"))
        .bind(import)
        .bind(new)
        .fetch_one(conn)
        .await
        .map(|result| result.0)
}

pub async fn publication(pool: &PgPool, id: Uuid) -> Result<Option<Publication>> {
    let mut tx = pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
        .execute(&mut *tx)
        .await?;
    let Some((saved, new)) = sqlx::query_as::<_, (Option<Json<Publication>>, i64)>(
        "SELECT publication_summary,new_event_documents FROM esocial.archive_imports
         WHERE id=$1 AND state='completed' AND NOT cadastral_only",
    )
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?
    else {
        return Ok(None);
    };
    let result = match saved {
        Some(summary) => summary.0,
        None => publication_summary(&mut tx, id, new).await?,
    };
    tx.commit().await?;
    Ok(Some(result))
}

pub async fn recovery_source(pool: &PgPool, id: Uuid) -> Result<Option<(Uuid, i64)>> {
    sqlx::query_as("SELECT coalesce(retained_source_id,id),source_bytes
        FROM esocial.archive_imports WHERE id=$1 AND source_hash IS NOT NULL AND source_bytes IS NOT NULL
          AND state IN ('completed','failed')")
        .bind(id).fetch_optional(pool).await
}

pub async fn reprocess(
    pool: &PgPool,
    id: Uuid,
    parent: Uuid,
    expected: Uuid,
    recovery: Recovery,
    who: &Principal,
) -> crate::auth::Result<bool> {
    let mut tx = crate::auth::transaction::begin(pool).await?;
    who.maintenance_tx(&mut tx).await?;
    let scope = who.company_scope(&mut *tx, "imports.replay", true).await?;
    if !scope.authorized() || !job_access(&mut *tx, parent, who.user_id, &scope.ids, false).await? {
        return Err(crate::auth::Error::Denied);
    }
    let cadastral_only = !matches!(recovery, Recovery::Payroll);
    let inserted = sqlx::query("INSERT INTO esocial.archive_imports
        (id,source,local_id,reserved_bytes,state,source_bytes,source_hash,reprocess_of,retained_source_id,cadastral_only)
        SELECT $1,source,local_id,0,'queued',source_bytes,source_hash,id,$3,$4
        FROM esocial.archive_imports WHERE id=$2 AND state IN ('completed','failed')
          AND source_hash IS NOT NULL AND source_bytes IS NOT NULL AND coalesce(retained_source_id,id)=$3
          AND (NOT cadastral_only OR $4)
        ON CONFLICT DO NOTHING")
        .bind(id).bind(parent).bind(expected).bind(cadastral_only).execute(&mut *tx).await?;
    if inserted.rows_affected() == 0 {
        return Ok(false);
    }
    let job: i64 = sqlx::query_scalar("INSERT INTO jobs.queue(kind) VALUES($1) RETURNING id")
        .bind(recovery.kind())
        .fetch_one(&mut *tx)
        .await?;
    sqlx::query("UPDATE esocial.archive_imports SET job_id=$2 WHERE id=$1")
        .bind(id)
        .bind(job)
        .execute(&mut *tx)
        .await?;
    audit_change(
        &mut tx,
        who,
        recovery.action(),
        "archive_import",
        Some(id.to_string()),
        None,
        Some(job),
    )
    .await?;
    tx.commit().await?;
    Ok(true)
}

pub async fn job_access<'e>(
    pool: impl sqlx::PgExecutor<'e>,
    id: Uuid,
    user: Uuid,
    scope: &[i64],
    unpublished: bool,
) -> Result<bool> {
    sqlx::query_scalar("SELECT EXISTS(SELECT FROM esocial.archive_imports i WHERE i.id=$1 AND (
        ($4 AND i.state<>'completed' AND EXISTS(SELECT FROM esocial.import_batches b WHERE b.id=i.batch_id AND b.owner_user=$2))
        OR (i.state='completed' AND EXISTS(SELECT FROM auth.published_import_companies v WHERE v.import_id=i.id)
        AND NOT EXISTS(SELECT FROM auth.published_import_companies v WHERE v.import_id=i.id
            AND (v.company_id IS NULL OR NOT(v.company_id=ANY($3)))))))")
        .bind(id).bind(user).bind(scope).bind(unpublished).fetch_one(pool).await
}
