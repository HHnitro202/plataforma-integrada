#![cfg(feature = "ssr")]

#[path = "support/absence.rs"]
mod absence;
#[path = "support/identity.rs"]
#[allow(dead_code)]
mod identity;
#[path = "support/remuneration.rs"]
#[allow(dead_code)]
mod synthetic;

use axum::{
    body::{to_bytes, Body},
    http::{Request, StatusCode},
    Router,
};
use calamine::{open_workbook_from_rs, Data, DataType, Reader, Xlsx};
use platform_web::ingest_jobs::Config;
use serde_json::{json, Value};
use sqlx::{
    postgres::{PgConnectOptions, PgPoolOptions},
    PgPool,
};
use std::{
    io::{Cursor, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::Duration,
};
use tower::ServiceExt;
use uuid::Uuid;

async fn pool(variable: &str) -> PgPool {
    let options: PgConnectOptions = std::env::var(variable).unwrap().parse().unwrap();
    assert_eq!(options.get_database(), Some("absence_e1_test"));
    PgPoolOptions::new().connect_with(options).await.unwrap()
}

async fn request(
    app: &Router,
    method: &str,
    url: &str,
    body: Vec<u8>,
    media: &str,
) -> (StatusCode, Vec<u8>) {
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method(method)
                .uri(url)
                .header("host", "localhost")
                .header("x-esocial-request", "1")
                .header("content-type", media)
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    (
        status,
        to_bytes(response.into_body(), 4_000_000)
            .await
            .unwrap()
            .to_vec(),
    )
}

async fn upload(app: &Router, docs: &[String]) -> Uuid {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (i, doc) in docs.iter().enumerate() {
        zip.start_file(
            format!("fictional-{i}.xml"),
            zip::write::SimpleFileOptions::default(),
        )
        .unwrap();
        zip.write_all(doc.as_bytes()).unwrap();
    }
    let mut body = b"--fixture\r\nContent-Disposition: form-data; name=\"file\"; filename=\"retained.zip\"\r\n\r\n".to_vec();
    body.extend(zip.finish().unwrap().into_inner());
    body.extend(b"\r\n--fixture--\r\n");
    let (status, body) = request(
        app,
        "POST",
        "/api/esocial/import-jobs/upload",
        body,
        "multipart/form-data; boundary=fixture",
    )
    .await;
    assert_eq!(status, 202, "{}", String::from_utf8_lossy(&body));
    id(&body)
}

fn id(body: &[u8]) -> Uuid {
    serde_json::from_slice::<Value>(body).unwrap()["id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap()
}

async fn recover(app: &Router, source: Uuid) -> (StatusCode, Vec<u8>) {
    request(
        app,
        "POST",
        &format!("/api/esocial/import-jobs/{source}/absence-backfill"),
        vec![],
        "application/json",
    )
    .await
}

struct Worker(Child);
impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
fn worker(binary: impl AsRef<Path>) -> Worker {
    Worker(
        Command::new(binary.as_ref())
            .args(["--worker", "--once"])
            .env(
                "PLATFORM_WORKER_DATABASE_URL",
                std::env::var("E1_TEST_WORKER").unwrap(),
            )
            .env_remove("CREDENTIALS_DIRECTORY")
            .stdout(Stdio::null())
            .spawn()
            .unwrap(),
    )
}
async fn run(binary: impl AsRef<Path>) {
    let mut child = worker(binary);
    for _ in 0..200 {
        if let Some(status) = child.0.try_wait().unwrap() {
            assert!(status.success(), "{status}");
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("Worker did not finish");
}
async fn state(pool: &PgPool, id: Uuid) -> (String, i32, Option<String>) {
    sqlx::query_as("SELECT state,attempts,error_code FROM esocial.archive_imports WHERE id=$1")
        .bind(id)
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn financial_snapshot(owner: &PgPool, app: &Router) -> (Value, Vec<u8>, Vec<u8>) {
    let db = sqlx::query_scalar::<_,Value>("SELECT jsonb_build_object(
        'documents',(SELECT jsonb_agg(d ORDER BY xml_hash) FROM esocial.imported_event_documents d),
        'events',(SELECT jsonb_agg(e ORDER BY xml_hash) FROM esocial.remuneration_events e),
        'sources',(SELECT jsonb_agg(s ORDER BY s.xml_hash,s.import_id,s.ordinal)
                   FROM esocial.finalized_event_sources s
                   JOIN esocial.remuneration_events r USING(xml_hash)),
        'items',(SELECT jsonb_agg(i ORDER BY xml_hash,ordinal) FROM esocial.remuneration_items i),
        'decisions',(SELECT jsonb_agg(d ORDER BY xml_hash) FROM esocial.remuneration_decisions d),
        'scope',(SELECT jsonb_agg(d ORDER BY dependency,xml_hash) FROM esocial.remuneration_dependencies d),
        'effective',(SELECT jsonb_agg(e ORDER BY xml_hash,ordinal) FROM esocial.effective_remuneration e),
        'subjects',(SELECT jsonb_agg(r ORDER BY id) FROM esocial.employment_relationships r))")
        .fetch_one(owner).await.unwrap();
    let input = json!({"company_id":1,"first":"2026-01","last":"2026-03","reference_profile":true,"coverage":"all"});
    let mut output = Vec::new();
    for path in [
        "/api/esocial/consulta",
        "/api/esocial/consulta/exportar/xlsx",
    ] {
        let (status, body) = request(
            app,
            "POST",
            path,
            serde_json::to_vec(&input).unwrap(),
            "application/json",
        )
        .await;
        assert_eq!(status, 200, "{}", String::from_utf8_lossy(&body));
        output.push(body);
    }
    let book = output.pop().unwrap();
    (db, output.pop().unwrap(), book)
}

fn workbook_equal(before: Vec<u8>, after: Vec<u8>) {
    let mut before: Xlsx<_> = open_workbook_from_rs(Cursor::new(before)).unwrap();
    let mut after: Xlsx<_> = open_workbook_from_rs(Cursor::new(after)).unwrap();
    let names = before.sheet_names();
    assert_eq!(names, after.sheet_names());
    for name in names {
        let cells = |book: &mut Xlsx<_>| {
            book.worksheet_range(&name)
                .unwrap()
                .rows()
                .filter(|row| {
                    name != "Leia-me"
                        || !row.first().and_then(Data::as_string).is_some_and(|label| {
                            matches!(label.as_str(), "Gerado em (UTC)" | "Versão da aplicação")
                        })
                })
                .map(<[Data]>::to_vec)
                .collect::<Vec<_>>()
        };
        assert_eq!(cells(&mut before), cells(&mut after), "{name}");
        assert_eq!(
            before.worksheet_formula(&name).unwrap(),
            after.worksheet_formula(&name).unwrap(),
            "{name}"
        );
    }
}

async fn evidence(app: &Router, id: i64, month: &str) -> Value {
    let url =
        format!("/api/esocial/afastamentos/evidencia?empresa=1&vinculo={id}&competencia={month}");
    let (status, bytes) = request(app, "GET", &url, vec![], "application/json").await;
    assert_eq!(status, 200, "{}", String::from_utf8_lossy(&bytes));
    serde_json::from_slice(&bytes).unwrap()
}

#[tokio::test]
#[ignore = "requires a dedicated disposable migrated PostgreSQL database and the validated E0.1 worker"]
async fn retained_absence_recovery_is_isolated_reconciled_and_financially_inert() {
    let owner = pool("E1_TEST_OWNER").await;
    let web = pool("E1_TEST_WEB").await;
    let baseline = PathBuf::from(std::env::var("E1_BASELINE_BINARY").unwrap());
    let integrated = env!("CARGO_BIN_EXE_platform-web");
    let storage = PathBuf::from(std::env::var("ESOCIAL_STORAGE_DIR").unwrap());
    assert!(storage.starts_with("/tmp/fix002-e1/"));
    sqlx::raw_sql(
        "
        INSERT INTO core.companies(legal_name) VALUES ('Aurora fictícia'), ('Horizonte fictícia');
        INSERT INTO core.company_identifiers(kind,number,company_id)
          VALUES ('1','00000000',1),('1','00000001',2);
        INSERT INTO core.people(cpf,name) VALUES ('00000000000','Pessoa fictícia');
        INSERT INTO esocial.employment_relationships(company_id,person_id,matricula,admission)
          VALUES (1,1,'9001','2024-01-01'),(1,1,'9002','2024-01-01'),
                 (1,1,'9003','2024-01-01'),(1,1,'9004','2024-01-01'),(2,1,'9001','2024-01-01'),
                 (1,1,'9005','2024-01-01');
    ",
    )
    .execute(&owner)
    .await
    .unwrap();
    identity::seed(&owner, false).await;
    identity::approve_synthetic_sources(&owner).await;
    let config = Config::from_env(None).unwrap();
    let app = identity::secured(
        Router::new()
            .merge(platform_web::ingest_jobs::routes(web.clone(), Some(config)))
            .merge(platform_web::absence_http::routes(web.clone()))
            .merge(platform_web::consultation_http::routes(web.clone())),
        web,
    );

    let original = upload(&app, &absence::originals()).await;
    let corrections = upload(&app, &absence::corrections()).await;
    run(&baseline).await;
    run(&baseline).await;
    assert_eq!(state(&owner, original).await.0, "completed");
    assert_eq!(state(&owner, corrections).await.0, "completed");
    assert_eq!(count_periods(&owner).await, 0);
    let before = financial_snapshot(&owner, &app).await;

    let (code, body) = recover(&app, corrections).await;
    assert_eq!(code, 202);
    let pending_job = id(&body);
    run(&baseline).await;
    assert_eq!(state(&owner, pending_job).await, ("queued".into(), 0, None));
    run(integrated).await;
    assert_eq!(state(&owner, pending_job).await.0, "completed");
    assert_eq!(count_periods(&owner).await, 0);
    assert_eq!(sqlx::query_scalar::<_,i64>("SELECT count(*) FROM esocial.cadastral_decisions WHERE reason='missing_target_receipt'").fetch_one(&owner).await.unwrap(),3);

    let (left, right) = tokio::join!(recover(&app, original), recover(&app, original));
    let mut codes = [left.0, right.0];
    codes.sort();
    assert_eq!(codes, [202, 409]);
    let interrupted = id(if left.0 == 202 { &left.1 } else { &right.1 });
    restart_during_publication(&owner, integrated, interrupted).await;
    assert_eq!(
        state(&owner, interrupted).await,
        ("completed".into(), 2, None)
    );
    assert_eq!(count_periods(&owner).await, 4);

    let jan = evidence(&app, 1, "2026-01").await;
    let feb = evidence(&app, 1, "2026-02").await;
    assert_eq!(jan["remuneracao"], "remuneracao_existente");
    assert_eq!(feb["remuneracao"], "sem_informacao_da_competencia");
    assert_eq!(jan["afastamentos"], feb["afastamentos"]);
    assert_eq!(feb["afastamentos"][0]["inicio"], "2026-01-26");
    assert_eq!(feb["afastamentos"][0]["termino"], "2026-02-10");
    assert_eq!(
        feb["afastamentos"][0]["evidencia"]["entitlement_end"],
        "2024-12-30"
    );
    assert_eq!(feb["afastamentos"][0]["evidencia"]["processing_version"], 1);
    assert_eq!(feb["afastamentos"][0]["evento_inicio"], "A2");
    assert_eq!(feb["afastamentos"][0]["evento_termino"], "B2");
    assert_eq!(
        feb["afastamentos"][0]["origem_inicio"],
        corrections.to_string()
    );
    assert_eq!(
        feb["afastamentos"][0]["origem_termino"],
        corrections.to_string()
    );
    assert_eq!(
        evidence(&app, 2, "2026-01").await["remuneracao"],
        "valor_zero_explicito"
    );
    assert_eq!(
        evidence(&app, 3, "2026-01").await["remuneracao"],
        "sem_remuneracao_publicada_do_vinculo"
    );
    assert_eq!(
        evidence(&app, 1, "2026-04").await["afastamentos"][0]["termino"],
        Value::Null
    );
    assert_eq!(
        evidence(&app, 3, "2026-02").await["afastamento_a_revisar"],
        true
    );
    assert_eq!(
        evidence(&app, 4, "2026-03").await["afastamento_a_revisar"],
        true
    );
    let ambiguous_end = evidence(&app, 6, "2026-05").await;
    assert_eq!(ambiguous_end["afastamento_a_revisar"], true);
    assert_eq!(ambiguous_end["afastamentos"], json!([]));
    let times: Vec<(i64, String)> = sqlx::query_as(
        "SELECT relationship_id,starts_on::text FROM esocial.absence_periods ORDER BY 1,2",
    )
    .fetch_all(&owner)
    .await
    .unwrap();
    assert_eq!(
        times,
        [
            (1, "2026-01-26".into()),
            (1, "2026-04-01".into()),
            (2, "2026-02-03".into()),
            (5, "2026-01-10".into())
        ]
    );
    assert_eq!(sqlx::query_scalar::<_,i64>("SELECT count(*) FROM esocial.cadastral_decisions WHERE state IN ('excluded','exclusion_applied')").fetch_one(&owner).await.unwrap(),2);
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM esocial.cadastral_events WHERE environment='2'"
        )
        .fetch_one(&owner)
        .await
        .unwrap(),
        1
    );

    let (status, repeated) = recover(&app, original).await;
    assert_eq!(status, 202);
    run(integrated).await;
    assert_eq!(state(&owner, id(&repeated)).await.0, "completed");
    assert_eq!(count_periods(&owner).await, 4);
    let reread = evidence(&app, 1, "2026-02").await;
    assert_eq!(reread, feb);

    let retained = storage.join(corrections.to_string());
    let contents = std::fs::read(&retained).unwrap();
    std::fs::remove_file(&retained).unwrap();
    assert_eq!(recover(&app, corrections).await.0, 409);
    std::fs::write(&retained, vec![0; contents.len()]).unwrap();
    let (status, changed) = recover(&app, corrections).await;
    assert_eq!(status, 202);
    run(integrated).await;
    assert_eq!(
        state(&owner, id(&changed)).await,
        ("failed".into(), 1, Some("source_changed".into()))
    );
    std::fs::write(&retained, contents).unwrap();

    let after = financial_snapshot(&owner, &app).await;
    assert_eq!(before.0, after.0);
    assert_eq!(before.1, after.1);
    workbook_equal(before.2, after.2);
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM audit.events WHERE action='absence_backfill'"
        )
        .fetch_one(&owner)
        .await
        .unwrap(),
        4
    );
    sqlx::raw_sql(
        "DELETE FROM auth.global_roles; DELETE FROM auth.company_roles WHERE company_id=2;",
    )
    .execute(&owner)
    .await
    .unwrap();
    assert_eq!(recover(&app, original).await.0, 403);
    let url = "/api/esocial/afastamentos/evidencia?empresa=2&vinculo=5&competencia=2026-01";
    assert_eq!(
        request(&app, "GET", url, vec![], "application/json")
            .await
            .0,
        403
    );
}

async fn count_periods(owner: &PgPool) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM esocial.absence_periods")
        .fetch_one(owner)
        .await
        .unwrap()
}

async fn restart_during_publication(owner: &PgPool, binary: &str, id: Uuid) {
    let mut lock = owner.begin().await.unwrap();
    sqlx::query("SELECT pg_advisory_xact_lock(21120)")
        .execute(&mut *lock)
        .await
        .unwrap();
    let mut interrupted = worker(binary);
    let deadline = tokio::time::Instant::now() + Duration::from_secs(8);
    loop {
        assert!(
            tokio::time::Instant::now() < deadline,
            "Work did not reach staging"
        );
        let staged: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT FROM esocial.archive_import_documents WHERE import_id=$1)",
        )
        .bind(id)
        .fetch_one(owner)
        .await
        .unwrap();
        if staged {
            break;
        }
        tokio::time::sleep(Duration::from_millis(40)).await;
    }
    assert_eq!(state(owner, id).await.0, "running");
    assert_eq!(count_periods(owner).await, 0);
    interrupted.0.kill().unwrap();
    interrupted.0.wait().unwrap();
    lock.rollback().await.unwrap();
    run(binary).await;
}
