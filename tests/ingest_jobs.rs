#![cfg(feature = "ssr")]

use axum::{
    body::{to_bytes, Body},
    http::{header, Request, StatusCode},
    Router,
};
use platform_web::ingest_jobs::{self, Config};
use serde_json::Value;
use sqlx::{
    postgres::{PgConnectOptions, PgPoolOptions},
    PgPool,
};
use std::str::FromStr;
use tower::ServiceExt;
use uuid::Uuid;

const ZIP: &[u8] = include_bytes!("../fixtures/synthetic/monthly-remuneration.zip");
const XML: &[u8] = include_bytes!("../fixtures/synthetic/monthly-remuneration.xml");
const EXCLUSION: &str = include_str!("../fixtures/synthetic/remuneration-exclusion.xml");

async fn upload(router: &Router, bytes: &[u8]) -> (StatusCode, Value) {
    let mut content =
        b"--job\r\nContent-Disposition: form-data; name=\"file\"; filename=\"test.zip\"\r\n\r\n"
            .to_vec();
    content.extend_from_slice(bytes);
    content.extend_from_slice(b"\r\n--job--\r\n");
    let request = Request::post("/api/esocial/import-jobs/upload")
        .header(header::HOST, "localhost")
        .header("x-esocial-request", "1")
        .header(header::CONTENT_TYPE, "multipart/form-data; boundary=job")
        .body(Body::from(content))
        .unwrap();
    let response = router.clone().oneshot(request).await.unwrap();
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    let code = response.status();
    let body = to_bytes(response.into_body(), 4096).await.unwrap();
    (code, serde_json::from_slice(&body).unwrap())
}

async fn enqueue(router: &Router, bytes: &[u8]) -> Uuid {
    let (status, reply) = upload(router, bytes).await;
    assert_eq!(status, StatusCode::ACCEPTED);
    Uuid::parse_str(reply["id"].as_str().unwrap()).unwrap()
}

async fn state(pool: &PgPool, id: Uuid) -> (String, i64, i64, i32) {
    sqlx::query_as("SELECT state,xml_documents,new_event_documents,attempts FROM esocial.archive_imports WHERE id=$1")
        .bind(id).fetch_one(pool).await.unwrap()
}

async fn published(pool: &PgPool, id: Uuid) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM esocial.finalized_event_sources WHERE import_id=$1")
        .bind(id)
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn decisions(pool: &PgPool) -> Vec<(String, String)> {
    sqlx::query_as(
        "SELECT e.header->>'event_id', d.state FROM esocial.remuneration_events e
        JOIN esocial.remuneration_decisions d USING(xml_hash) ORDER BY 1",
    )
    .fetch_all(pool)
    .await
    .unwrap()
}

fn business_xml() -> String {
    std::str::from_utf8(XML)
        .unwrap()
        .replace("<pay:ideEvento>", "<pay:ideEvento><pay:tpAmb>1</pay:tpAmb>")
        .replace(
            "<pay:idePeriodo>",
            "<pay:idePeriodo><pay:perRef>2025-12</pay:perRef>",
        )
}

#[tokio::test]
#[ignore = "Requires disposable migrated PostgreSQL and a private managed directory"]
async fn queued_processing_is_idempotent_and_unfinished_jobs_are_invisible() {
    let options = PgConnectOptions::from_str(&std::env::var("INGEST_TEST_URL").unwrap()).unwrap();
    assert!(options
        .get_database()
        .is_some_and(|name| name.starts_with("ingestion_test")));
    let pool = PgPoolOptions::new().connect_with(options).await.unwrap();
    let config = Config::from_env(None).unwrap();
    let app: Router = ingest_jobs::routes(pool.clone(), Some(config.clone()));

    let first = enqueue(&app, ZIP).await;
    assert_eq!(state(&pool, first).await, ("queued".into(), 0, 0, 0));
    assert_eq!(published(&pool, first).await, 0);
    ingest_jobs::run(pool.clone(), config.clone(), true)
        .await
        .unwrap();
    assert_eq!(state(&pool, first).await, ("completed".into(), 1, 1, 1));

    let resumed = enqueue(&app, XML).await;
    sqlx::query(
        "UPDATE esocial.archive_imports SET state='running',attempts=1,xml_documents=1 WHERE id=$1",
    )
    .bind(resumed)
    .execute(&pool)
    .await
    .unwrap();
    let bogus = "f".repeat(64);
    sqlx::query("INSERT INTO esocial.archive_import_documents(import_id,ordinal,xml_hash,xml_bytes,metadata) VALUES($1,1,$2,4,'{}')")
        .bind(resumed).bind(&bogus).execute(&pool).await.unwrap();
    assert_eq!(published(&pool, resumed).await, 0);
    ingest_jobs::run(pool.clone(), config.clone(), true)
        .await
        .unwrap();
    assert_eq!(state(&pool, resumed).await, ("completed".into(), 1, 0, 2));
    assert_eq!(published(&pool, resumed).await, 1);

    let original = business_xml();
    let correction = original
        .replace("SYNTH-REMUN-1", "SYNTH-REMUN-2")
        .replace("SYNTH-R-1", "SYNTH-R-2")
        .replace(
            "<pay:indRetif>1</pay:indRetif>",
            "<pay:indRetif>2</pay:indRetif><pay:nrRecibo>SYNTH-R-1</pay:nrRecibo>",
        );
    let correction_id = enqueue(&app, correction.as_bytes()).await;
    ingest_jobs::run(pool.clone(), config.clone(), true)
        .await
        .unwrap();
    assert_eq!(state(&pool, correction_id).await.0, "completed");
    assert!(decisions(&pool)
        .await
        .contains(&("SYNTH-REMUN-2".into(), "pending".into())));

    let pending_original = enqueue(&app, original.as_bytes()).await;
    sqlx::query("UPDATE esocial.archive_imports SET state='running',attempts=1 WHERE id=$1")
        .bind(pending_original)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO esocial.archive_import_documents(import_id,ordinal,xml_hash,xml_bytes,metadata,business)
        SELECT $1,1,$2,4,'{}',business FROM esocial.archive_import_documents WHERE import_id=$3")
        .bind(pending_original).bind(&bogus).bind(correction_id).execute(&pool).await.unwrap();
    assert_eq!(published(&pool, pending_original).await, 0);
    assert!(decisions(&pool)
        .await
        .contains(&("SYNTH-REMUN-2".into(), "pending".into())));

    ingest_jobs::run(pool.clone(), config.clone(), true)
        .await
        .unwrap();
    assert_eq!(
        state(&pool, pending_original).await,
        ("completed".into(), 1, 1, 2)
    );
    let effective: Vec<(Option<String>, String)> = sqlx::query_as(
        "SELECT DISTINCT matricula,identity_state
        FROM esocial.effective_remuneration ORDER BY 1",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        effective,
        vec![
            (Some("9001".into()), "company_unresolved".into()),
            (Some("9002".into()), "company_unresolved".into()),
        ]
    );
    assert!(decisions(&pool)
        .await
        .contains(&("SYNTH-REMUN-1".into(), "superseded".into())));
    assert!(decisions(&pool)
        .await
        .contains(&("SYNTH-REMUN-2".into(), "effective".into())));

    let exclusion = EXCLUSION
        .replace("<tpAmb>2</tpAmb>", "<tpAmb>1</tpAmb>")
        .replace("<nrInsc>00000000</nrInsc>", "<nrInsc>12340000</nrInsc>")
        .replace("SYNTH-R-1", "SYNTH-R-2");
    let second_employer = original
        .replace(
            "<pay:nrInsc>00000000</pay:nrInsc>",
            "<pay:nrInsc>12340000</pay:nrInsc>",
        )
        .replace("SYNTH-REMUN-1", "SYNTH-REMUN-3")
        .replace("SYNTH-R-1", "SYNTH-R-2");
    enqueue(&app, exclusion.as_bytes()).await;
    ingest_jobs::run(pool.clone(), config.clone(), true)
        .await
        .unwrap();
    assert!(decisions(&pool)
        .await
        .contains(&("SYNTH-EXCLUSION-1".into(), "pending".into())));
    enqueue(&app, second_employer.as_bytes()).await;
    ingest_jobs::run(pool.clone(), config.clone(), true)
        .await
        .unwrap();
    let final_decisions = decisions(&pool).await;
    assert!(final_decisions.contains(&("SYNTH-EXCLUSION-1".into(), "exclusion_applied".into())));
    assert!(final_decisions.contains(&("SYNTH-REMUN-3".into(), "excluded".into())));
    assert!(final_decisions.contains(&("SYNTH-REMUN-2".into(), "effective".into())));

    let malformed = enqueue(&app, b"<eSocial>").await;
    ingest_jobs::run(pool.clone(), config.clone(), true)
        .await
        .unwrap();
    assert_eq!(state(&pool, malformed).await.0, "failed");
    assert_eq!(published(&pool, malformed).await, 0);
    assert_eq!(
        api(
            &app,
            "GET",
            &format!("/api/esocial/import-jobs/{malformed}/publication"),
            None
        )
        .await
        .0,
        404
    );
    bulk_publication_and_recovery(&pool, &config, &app).await;
}

fn archive(files: &[(&str, &[u8])]) -> Vec<u8> {
    use std::io::Write;
    let mut writer = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, bytes) in files {
        writer
            .start_file(*name, zip::write::SimpleFileOptions::default())
            .unwrap();
        writer.write_all(bytes).unwrap();
    }
    writer.finish().unwrap().into_inner()
}

async fn api(
    app: &Router,
    method: &str,
    path: &str,
    payload: Option<Value>,
) -> (StatusCode, Value) {
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method(method)
                .uri(path)
                .header("host", "localhost")
                .header("x-esocial-request", "1")
                .header("content-type", "application/json")
                .body(Body::from(
                    payload.map(|json| json.to_string()).unwrap_or_default(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    let code = response.status();
    let data = to_bytes(response.into_body(), 1_000_000).await.unwrap();
    (code, serde_json::from_slice(&data).unwrap())
}

async fn consult(pool: &PgPool, id: i64) -> Value {
    // A fresh router has no access to the upload store or original request.
    let report: Router = platform_web::consultation_http::routes(pool.clone());
    let (status, body) = api(
        &report,
        "POST",
        "/api/esocial/consulta",
        Some(serde_json::json!({
            "company_id": id,"first":"2026-01","last":"2026-02","reference_profile":true
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body
}

async fn bulk_publication_and_recovery(pool: &PgPool, config: &Config, app: &Router) {
    let company: i64 = sqlx::query_scalar("INSERT INTO core.companies(legal_name) VALUES ('Empresa fictícia de importação') RETURNING id")
        .fetch_one(pool).await.unwrap();
    sqlx::query(
        "INSERT INTO core.company_identifiers(kind,number,company_id) VALUES ('1','11110000',$1)",
    )
    .bind(company)
    .execute(pool)
    .await
    .unwrap();
    let january = business_xml()
        .replace(">00000000<", ">11110000<")
        .replace("SYNTH-REMUN-1", "BULK-JAN")
        .replace("SYNTH-R-1", "BULK-REC-JAN");
    let february = january
        .replace("BULK-JAN", "BULK-FEB")
        .replace("BULK-REC-JAN", "BULK-REC-FEB")
        .replace("2026-01", "2026-02");
    let admission = br#"<eSocial><evtAdmissao Id="BULK-ADM"><ideEvento><tpAmb>1</tpAmb></ideEvento>
      <ideEmpregador><tpInsc>1</tpInsc><nrInsc>11110000</nrInsc></ideEmpregador>
      <trabalhador><cpfTrab>00000000000</cpfTrab></trabalhador><vinculo><infoRegimeTrab>
      <infoCeletista><dtAdm>2025-11-15</dtAdm></infoCeletista></infoRegimeTrab></vinculo></evtAdmissao></eSocial>"#;
    let one = archive(&[("january.xml", january.as_bytes())]);
    let two = archive(&[
        ("february.xml", february.as_bytes()),
        ("admission.xml", admission),
    ]);
    let combined = archive(&[("first.zip", &one), ("second.zip", &two)]);
    let upload_id = enqueue(app, &combined).await;
    assert!(consult(pool, company).await["totals"].is_null());
    ingest_jobs::run(pool.clone(), config.clone(), true)
        .await
        .unwrap();
    let (status, initial) = api(
        app,
        "GET",
        &format!("/api/esocial/import-jobs/{upload_id}/publication"),
        None,
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(
        initial["competences"],
        serde_json::json!(["2026-01", "2026-02"])
    );
    assert_eq!(initial["event_types"]["evtAdmissao"], 1);
    assert_eq!(initial["event_types"]["evtRemun"], 2);
    assert_eq!(initial["effective_events"], 2);
    assert!(initial["consultable_items"].as_i64().unwrap() > 0);
    let admission_metadata: Value = sqlx::query_scalar("SELECT metadata FROM esocial.imported_event_documents WHERE metadata->>'event_id'='BULK-ADM'")
        .fetch_one(pool).await.unwrap();
    assert!(admission_metadata["competence"].is_null());
    assert_eq!(
        admission_metadata["applicable_dates"]["dtAdm"][0],
        "2025-11-15"
    );
    let first_report = consult(pool, company).await;
    assert!(first_report["monthly_totals"][0]["figures"].is_object());
    assert!(first_report["monthly_totals"][1]["figures"].is_object());

    let repeat = enqueue(app, &combined).await;
    ingest_jobs::run(pool.clone(), config.clone(), true)
        .await
        .unwrap();
    assert_eq!(state(pool, repeat).await.2, 0);
    assert_eq!(
        consult(pool, company).await["totals"],
        first_report["totals"]
    );
    let path = format!("/api/esocial/import-jobs/{upload_id}/reprocess");
    let (code, replay) = api(app, "POST", &path, None).await;
    assert_eq!(code, 202);
    assert_eq!(api(app, "POST", &path, None).await.0, 409);
    ingest_jobs::run(pool.clone(), config.clone(), true)
        .await
        .unwrap();
    let replay = Uuid::parse_str(replay["id"].as_str().unwrap()).unwrap();
    assert_eq!(state(pool, replay).await.2, 0);
    assert_eq!(state(pool, upload_id).await.0, "completed");
    assert_eq!(
        consult(pool, company).await["totals"],
        first_report["totals"]
    );

    let correction = january
        .replace("BULK-JAN", "BULK-JAN-CORRECTED")
        .replace("BULK-REC-JAN", "BULK-REC-JAN-2")
        .replace(
            "<pay:indRetif>1</pay:indRetif>",
            "<pay:indRetif>2</pay:indRetif><pay:nrRecibo>BULK-REC-JAN</pay:nrRecibo>",
        )
        .replace(
            "<pay:vrRubr>0.10</pay:vrRubr>",
            "<pay:vrRubr>7.10</pay:vrRubr>",
        );
    let id = enqueue(app, correction.as_bytes()).await;
    ingest_jobs::run(pool.clone(), config.clone(), true)
        .await
        .unwrap();
    let (_, changed) = api(
        app,
        "GET",
        &format!("/api/esocial/import-jobs/{id}/publication"),
        None,
    )
    .await;
    assert_eq!(changed["retifications"], 1);
    let corrected = consult(pool, company).await;
    assert_ne!(
        corrected["monthly_totals"][0],
        first_report["monthly_totals"][0]
    );
    assert_eq!(
        corrected["monthly_totals"][1],
        first_report["monthly_totals"][1]
    );
    assert_eq!(corrected["worker_count"], 1);

    let state_dir = std::path::PathBuf::from(std::env::var_os("ESOCIAL_STORAGE_DIR").unwrap());
    std::fs::remove_file(state_dir.join(upload_id.to_string())).unwrap();
    assert_eq!(
        api(app, "POST", &path, None).await.1["code"],
        "source_not_retained"
    );
    assert_eq!(consult(pool, company).await["totals"], corrected["totals"]);
}
