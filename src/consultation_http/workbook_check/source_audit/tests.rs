use super::*;
use crate::ingest_jobs::{self, Config};
use sha2::{Digest, Sha256};
use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
use uuid::Uuid;

#[path = "../../../../tests/support/remuneration.rs"]
#[allow(dead_code)]
mod fictional;

async fn pool(variable: &str) -> Result<PgPool> {
    let options: PgConnectOptions = std::env::var(variable)?.parse()?;
    ensure!(
        options.get_database() == Some("consultation_test_fix002_archive"),
        "The source audit requires its dedicated disposable PostgreSQL database"
    );
    Ok(PgPoolOptions::new().connect_with(options).await?)
}

#[tokio::test]
#[ignore = "Requires a dedicated disposable database and managed storage"]
async fn compares_fictional_retained_source_with_worker_publication() -> Result<()> {
    let owner = pool("FIX002_ARCHIVE_OWNER").await?;
    let web = pool("FIX002_ARCHIVE_WEB").await?;
    let worker = pool("FIX002_ARCHIVE_WORKER").await?;
    let root = Path::new("/tmp/fix002-integration");
    let storage = std::path::PathBuf::from(std::env::var_os("ESOCIAL_STORAGE_DIR").unwrap());
    ensure!(
        storage.starts_with(root) && storage != root,
        "Use managed test storage"
    );
    let config = Config::from_env(None)?;
    let archive = publish(&owner, worker, config, &storage).await?;

    let scope = Authority {
        kind: "1".into(),
        number: "00000000".into(),
        environment: "1".into(),
    };
    let mut source = Archive::read(&archive)?;
    source.restrict(&scope)?;
    let periods = vec!["2026-01".into()];
    assert_eq!(source.items(&periods).len(), 5);
    assert_eq!(source.worker_context("00000000000", &periods).len(), 1);
    assert!(source.worker_context("00000000001", &periods).is_empty());
    let mut findings = Findings::default();
    source
        .compare_publication(&web, 1, &scope, &mut findings)
        .await?;
    assert!(
        findings.differences.is_empty(),
        "{:?}",
        findings.differences
    );

    sqlx::query("UPDATE esocial.remuneration_items SET amount=amount+0.01 WHERE ordinal=1")
        .execute(&owner)
        .await?;
    let mut changed = Findings::default();
    source
        .compare_publication(&web, 1, &scope, &mut changed)
        .await?;
    assert!(changed
        .differences
        .iter()
        .any(|entry| entry.contains("amount")));
    Ok(())
}

async fn publish(
    owner: &PgPool,
    worker: PgPool,
    config: Config,
    storage: &Path,
) -> Result<std::path::PathBuf> {
    sqlx::raw_sql(
        "INSERT INTO core.companies(legal_name) VALUES ('Empresa fictícia para auditoria');
         INSERT INTO core.company_identifiers(kind,number,company_id) VALUES ('1','00000000',1);",
    )
    .execute(owner)
    .await?;
    let xml = fictional::REMUNERATION
        .replace("<pay:ideEvento>", "<pay:ideEvento><pay:tpAmb>1</pay:tpAmb>")
        .replace(
            "<pay:idePeriodo>",
            "<pay:idePeriodo><pay:perRef>2025-12</pay:perRef>",
        );
    let id = Uuid::new_v4();
    let digest = format!("{:x}", Sha256::digest(xml.as_bytes()));
    let archive = storage.join(id.to_string());
    std::fs::write(&archive, xml.as_bytes())?;
    let job: i64 =
        sqlx::query_scalar("INSERT INTO jobs.queue(kind) VALUES ('esocial.archive') RETURNING id")
            .fetch_one(owner)
            .await?;
    sqlx::query("INSERT INTO esocial.archive_imports(id,job_id,source,reserved_bytes,state,source_bytes,source_hash)
        VALUES($1,$2,'upload',$3,'queued',$3,$4)")
        .bind(id).bind(job).bind(i64::try_from(xml.len())?).bind(&digest).execute(owner).await?;
    sqlx::query("INSERT INTO jobs.legacy_publication_approvals(job_id,source_hash) VALUES($1,$2)")
        .bind(job)
        .bind(&digest)
        .execute(owner)
        .await?;
    ingest_jobs::run(worker, config, true).await?;
    let state: String = sqlx::query_scalar("SELECT state FROM esocial.archive_imports WHERE id=$1")
        .bind(id)
        .fetch_one(owner)
        .await?;
    ensure!(
        state == "completed",
        "The worker did not publish the fixture"
    );
    Ok(archive)
}
