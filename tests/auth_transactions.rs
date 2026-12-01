#![cfg(feature = "ssr")]

use platform_web::auth::Principal;
#[path = "support/remuneration.rs"]
#[allow(dead_code)]
mod remuneration;
use sha2::{Digest, Sha256};
use sqlx::{postgres::PgConnectOptions, PgPool, Postgres, Transaction};
use std::str::FromStr;
use uuid::Uuid;

async fn pool(var: &str) -> PgPool {
    let options = PgConnectOptions::from_str(&std::env::var(var).unwrap()).unwrap();
    assert!(options
        .get_database()
        .unwrap()
        .starts_with("auth_remediation_test"));
    sqlx::postgres::PgPoolOptions::new()
        .connect_with(options)
        .await
        .unwrap()
}

async fn actor(owner: &PgPool, label: &str, company: i64) -> Principal {
    let user = Uuid::new_v4();
    let session = Uuid::new_v4();
    sqlx::query("INSERT INTO auth.users(id,login) VALUES($1,$2)")
        .bind(user)
        .bind(label)
        .execute(owner)
        .await
        .unwrap();
    sqlx::query("INSERT INTO auth.company_roles VALUES($1,$2,'operator')")
        .bind(user)
        .bind(company)
        .execute(owner)
        .await
        .unwrap();
    sqlx::query("INSERT INTO auth.sessions(id,user_id,digest,csrf_digest,credential_version,idle_until,absolute_until)
      VALUES($1,$2,decode(replace($1::uuid::text,'-','')||replace($1::uuid::text,'-',''),'hex'),decode(repeat('00',32),'hex'),0,now()+interval '1 hour',now()+interval '12 hours')")
        .bind(session).bind(user).execute(owner).await.unwrap();
    sqlx::query_as("SELECT id AS session_id,user_id, 'fixture' AS login,csrf_digest,$2::uuid AS request_id FROM auth.sessions WHERE id=$1")
        .bind(session).bind(Uuid::new_v4()).fetch_one(owner).await.unwrap()
}

async fn authorized_write(
    tx: &mut Transaction<'_, Postgres>,
    who: &Principal,
    company: i64,
    name: &str,
) -> platform_web::auth::Result<()> {
    who.guard(tx, None).await?;
    who.company_tx(tx, "registry.write", company).await?;
    sqlx::query("UPDATE core.companies SET legal_name=$2 WHERE id=$1")
        .bind(company)
        .bind(name)
        .execute(&mut **tx)
        .await?;
    platform_web::auth::audit_change(
        tx,
        who,
        "fixture_write",
        "company",
        Some(company.to_string()),
        Some(company),
        None,
    )
    .await?;
    Ok(())
}

async fn wait_for_lock(db: &PgPool, pid: i32) {
    tokio::time::timeout(std::time::Duration::from_secs(4),async {
        loop {
            let waiting:bool=sqlx::query_scalar("SELECT EXISTS(SELECT FROM pg_locks WHERE pid=$1 AND locktype='advisory' AND NOT granted)")
                .bind(pid).fetch_one(db).await.unwrap();
            if waiting { break; }
            tokio::task::yield_now().await;
        }
    }).await.expect("expected the transaction barrier");
}

#[tokio::test]
#[ignore = "requires empty migrated auth_remediation_test databases"]
async fn auth_ordering_controls_effects_and_audits() {
    let owner = pool("AUTH_TEST_OWNER").await;
    let runtime = pool("AUTH_TEST_URL").await;
    let company: i64 = sqlx::query_scalar(
        "INSERT INTO core.companies(legal_name) VALUES('Original') RETURNING id",
    )
    .fetch_one(&owner)
    .await
    .unwrap();
    for (n,change) in [
        "UPDATE auth.sessions SET revoked_at=clock_timestamp() WHERE id=$1 AND user_id=$2",
        "DELETE FROM auth.company_roles WHERE user_id=$2 AND $1::uuid IS NOT NULL",
        "UPDATE auth.users SET disabled_at=clock_timestamp() WHERE id=$2 AND $1::uuid IS NOT NULL",
        "UPDATE auth.users SET credential_version=credential_version+1 WHERE id=$2 AND $1::uuid IS NOT NULL",
    ].into_iter().enumerate() {
        let who=actor(&owner,&format!("fixture.actor{n}"),company).await;
        let mut revoke=owner.begin().await.unwrap();
        sqlx::query(change).bind(who.session_id).bind(who.user_id).execute(&mut *revoke).await.unwrap();
        let mut writer=runtime.begin().await.unwrap();
        let pid:i32=sqlx::query_scalar("SELECT pg_backend_pid()").fetch_one(&mut *writer).await.unwrap();
        let pending=tokio::spawn(async move {
            let result=authorized_write(&mut writer,&who,company,"Denied").await;
            writer.rollback().await.unwrap();
            result
        });
        wait_for_lock(&owner,pid).await;
        revoke.commit().await.unwrap();
        assert!(pending.await.unwrap().is_err());
    }
    let current = actor(&owner, "fixture.definition", company).await;
    let mut roles = owner.begin().await.unwrap();
    sqlx::query(
        "DELETE FROM auth.role_permissions WHERE role='operator' AND permission='registry.write'",
    )
    .execute(&mut *roles)
    .await
    .unwrap();
    let mut pending_write = runtime.begin().await.unwrap();
    let pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(&mut *pending_write)
        .await
        .unwrap();
    let pending = tokio::spawn(async move {
        let result = authorized_write(&mut pending_write, &current, company, "Denied").await;
        pending_write.rollback().await.unwrap();
        result
    });
    wait_for_lock(&owner, pid).await;
    roles.commit().await.unwrap();
    assert!(pending.await.unwrap().is_err());
    sqlx::query("INSERT INTO auth.role_permissions VALUES('operator','registry.write')")
        .execute(&owner)
        .await
        .unwrap();
    let authorized = actor(&owner, "fixture.authorized", company).await;
    let mut writer = runtime.begin().await.unwrap();
    authorized_write(&mut writer, &authorized, company, "Authorized")
        .await
        .unwrap();
    let mut revoke = owner.begin().await.unwrap();
    let pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(&mut *revoke)
        .await
        .unwrap();
    let waiting = tokio::spawn(async move {
        sqlx::query("UPDATE auth.sessions SET revoked_at=clock_timestamp() WHERE id=$1")
            .bind(authorized.session_id)
            .execute(&mut *revoke)
            .await
            .unwrap();
        revoke.commit().await.unwrap();
    });
    wait_for_lock(&owner, pid).await;
    // Independent actors and resources remain writable under the shared definition guard.
    let other_company: i64 = sqlx::query_scalar(
        "INSERT INTO core.companies(legal_name) VALUES('Independent') RETURNING id",
    )
    .fetch_one(&owner)
    .await
    .unwrap();
    let other = actor(&owner, "fixture.independent", other_company).await;
    let mut independent = runtime.begin().await.unwrap();
    tokio::time::timeout(
        std::time::Duration::from_secs(2),
        authorized_write(
            &mut independent,
            &other,
            other_company,
            "Independent commit",
        ),
    )
    .await
    .unwrap()
    .unwrap();
    independent.commit().await.unwrap();
    writer.commit().await.unwrap();
    waiting.await.unwrap();
    let effects:(String,i64)=sqlx::query_as("SELECT legal_name,(SELECT count(*) FROM audit.events WHERE company_id=$1 AND action='fixture_write') FROM core.companies WHERE id=$1")
        .bind(company).fetch_one(&owner).await.unwrap();
    assert_eq!(effects, ("Authorized".into(), 1));
}

#[tokio::test]
#[ignore = "requires empty migrated auth_remediation_test databases and a private managed directory"]
async fn worker_requires_owner_approval_and_remains_restricted() {
    let owner = pool("AUTH_TEST_OWNER").await;
    let runtime = pool("AUTH_TEST_URL").await;
    let worker = pool("AUTH_TEST_WORKER").await;
    let job: i64 =
        sqlx::query_scalar("INSERT INTO jobs.queue(kind) VALUES ('esocial.archive') RETURNING id")
            .fetch_one(&owner)
            .await
            .unwrap();
    let id = Uuid::new_v4();
    sqlx::query("INSERT INTO esocial.archive_imports(id,job_id,source,reserved_bytes,state,source_bytes,source_hash)
        VALUES($1,$2,'upload',15,'queued',15,repeat('a',64))").bind(id).bind(job).execute(&owner).await.unwrap();
    assert!(sqlx::query("SELECT id FROM auth.users LIMIT 0")
        .execute(&worker)
        .await
        .is_err());
    assert!(sqlx::query("SELECT id FROM audit.events LIMIT 0")
        .execute(&worker)
        .await
        .is_err());
    assert!(sqlx::query(
        "INSERT INTO jobs.legacy_publication_approvals VALUES($1,repeat('a',64),now())"
    )
    .bind(job)
    .execute(&runtime)
    .await
    .is_err());
    let config = platform_web::ingest_jobs::Config::from_env(None).unwrap();
    platform_web::ingest_jobs::run(worker.clone(), config.clone(), true)
        .await
        .unwrap();
    let state: (String, i32) =
        sqlx::query_as("SELECT state,attempts FROM esocial.archive_imports WHERE id=$1")
            .bind(id)
            .fetch_one(&owner)
            .await
            .unwrap();
    assert_eq!(state, ("queued".into(), 0));
    let data = remuneration::REMUNERATION.as_bytes();
    let digest = format!("{:x}", Sha256::digest(data));
    let root = std::path::PathBuf::from(std::env::var_os("ESOCIAL_STORAGE_DIR").unwrap());
    std::fs::write(root.join(id.to_string()), data).unwrap();
    sqlx::query("UPDATE esocial.archive_imports SET source_bytes=$2,reserved_bytes=$2,source_hash=$3 WHERE id=$1")
        .bind(id).bind(data.len() as i64).bind(&digest).execute(&owner).await.unwrap();
    sqlx::query("INSERT INTO jobs.legacy_publication_approvals(job_id,source_hash) VALUES($1,$2)")
        .bind(job)
        .bind(digest)
        .execute(&owner)
        .await
        .unwrap();
    platform_web::ingest_jobs::run(worker.clone(), config.clone(), true)
        .await
        .unwrap();
    let outcome: (String, i32, Option<String>) =
        sqlx::query_as("SELECT state,attempts,error_code FROM esocial.archive_imports WHERE id=$1")
            .bind(id)
            .fetch_one(&owner)
            .await
            .unwrap();
    assert_eq!(outcome, ("completed".into(), 1, None));
    // Both raw privileges and the approved-job route are required. Historical
    // web credentials cannot complete a queued job through the worker code.
    let replay = Uuid::new_v4();
    let replay_job = stage_replay(&owner, id, replay).await;
    let denied = sqlx::query(
        "UPDATE esocial.archive_imports SET state='completed',finished_at=now() WHERE id=$1",
    )
    .bind(replay)
    .execute(&runtime)
    .await
    .unwrap_err();
    assert_eq!(
        denied.as_database_error().unwrap().code().as_deref(),
        Some("42501")
    );
    let denied = sqlx::query("UPDATE esocial.remuneration_decisions SET reason=reason")
        .execute(&runtime)
        .await
        .unwrap_err();
    assert_eq!(
        denied.as_database_error().unwrap().code().as_deref(),
        Some("42501")
    );
    let denied = sqlx::query("UPDATE esocial.remuneration_decisions SET reason=reason")
        .execute(&worker)
        .await
        .unwrap_err();
    assert_eq!(
        denied.as_database_error().unwrap().code().as_deref(),
        Some("42501")
    );
    assert!(
        platform_web::ingest_jobs::run(runtime, config.clone(), true)
            .await
            .is_err()
    );
    assert_eq!(
        publication_outcome(&owner, replay).await,
        ("queued".into(), 0, None, 0)
    );

    // Same-sized bytes from the original inode are rejected while the
    // historical completed source's data and provenance remain intact.
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM esocial.effective_remuneration")
        .fetch_one(&owner)
        .await
        .unwrap();
    std::fs::write(root.join(id.to_string()), vec![b'x'; data.len()]).unwrap();
    platform_web::ingest_jobs::run(worker.clone(), config.clone(), true)
        .await
        .unwrap();
    assert_eq!(
        publication_outcome(&owner, replay).await,
        ("failed".into(), 1, Some("source_changed".into()), 0)
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM esocial.effective_remuneration")
            .fetch_one(&owner)
            .await
            .unwrap(),
        count
    );
    assert_ne!(job, replay_job);
    std::fs::write(root.join(id.to_string()), data).unwrap();

    let withdrawn = Uuid::new_v4();
    let withdrawn_job = stage_replay(&owner, id, withdrawn).await;
    sqlx::raw_sql(
        "CREATE FUNCTION esocial.fixture_stage_barrier() RETURNS trigger LANGUAGE plpgsql AS $$
        BEGIN PERFORM pg_advisory_xact_lock(917111); RETURN NEW; END $$;
        CREATE TRIGGER fixture_stage_barrier BEFORE INSERT ON esocial.archive_import_documents
            FOR EACH ROW EXECUTE FUNCTION esocial.fixture_stage_barrier()",
    )
    .execute(&owner)
    .await
    .unwrap();
    let mut barrier = owner.begin().await.unwrap();
    let blocker: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(&mut *barrier)
        .await
        .unwrap();
    sqlx::query("SELECT pg_advisory_xact_lock(917111)")
        .execute(&mut *barrier)
        .await
        .unwrap();
    let pending = tokio::spawn(platform_web::ingest_jobs::run(worker, config, true));
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            let waiting: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT FROM pg_stat_activity
                WHERE usename='platform_worker' AND $1=ANY(pg_blocking_pids(pid)))",
            )
            .bind(blocker)
            .fetch_one(&owner)
            .await
            .unwrap();
            if waiting {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    sqlx::query("DELETE FROM jobs.legacy_publication_approvals WHERE job_id=$1")
        .bind(withdrawn_job)
        .execute(&owner)
        .await
        .unwrap();
    barrier.commit().await.unwrap();
    pending.await.unwrap().unwrap();
    assert_eq!(
        publication_outcome(&owner, withdrawn).await,
        ("queued".into(), 0, None, 0)
    );
}

async fn stage_replay(owner: &PgPool, parent: Uuid, replay: Uuid) -> i64 {
    sqlx::query_scalar("WITH queue AS (
        INSERT INTO jobs.queue(kind) VALUES ('esocial.archive') RETURNING id
    ), staged AS (
        INSERT INTO esocial.archive_imports
          (id,job_id,source,reserved_bytes,state,source_bytes,source_hash,reprocess_of,retained_source_id)
        SELECT $1,q.id,'upload',0,'queued',i.source_bytes,i.source_hash,i.id,i.id
        FROM queue q CROSS JOIN esocial.archive_imports i WHERE i.id=$2 RETURNING job_id,source_hash
    ) INSERT INTO jobs.legacy_publication_approvals(job_id,source_hash)
        SELECT job_id,source_hash FROM staged RETURNING job_id")
        .bind(replay).bind(parent).fetch_one(owner).await.unwrap()
}
async fn publication_outcome(owner: &PgPool, id: Uuid) -> (String, i32, Option<String>, i64) {
    sqlx::query_as(
        "SELECT state,attempts,error_code,
        (SELECT count(*) FROM esocial.finalized_event_sources f WHERE f.import_id=i.id)
        FROM esocial.archive_imports i WHERE i.id=$1",
    )
    .bind(id)
    .fetch_one(owner)
    .await
    .unwrap()
}
