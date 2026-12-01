#![cfg(feature = "ssr")]

#[path = "support/identity.rs"]
#[allow(dead_code)]
mod identity;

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

#[path = "support/remuneration.rs"]
mod synthetic;

use synthetic::EXCLUSION;

const XML: &[u8] = synthetic::REMUNERATION.as_bytes();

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
    let owner = PgConnectOptions::from_str(&std::env::var("INGEST_TEST_OWNER").unwrap()).unwrap();
    assert!(owner
        .get_database()
        .is_some_and(|name| name.starts_with("ingestion_test")));
    let owner = PgPoolOptions::new().connect_with(owner).await.unwrap();
    let worker = PgConnectOptions::from_str(&std::env::var("INGEST_TEST_WORKER").unwrap()).unwrap();
    assert!(worker
        .get_database()
        .is_some_and(|name| name.starts_with("ingestion_test")));
    let worker = PgPoolOptions::new().connect_with(worker).await.unwrap();
    identity::seed(&owner, true).await;
    identity::approve_synthetic_sources(&owner).await;
    let config = Config::from_env(None).unwrap();
    let app = identity::secured(
        ingest_jobs::routes(pool.clone(), Some(config.clone())),
        pool.clone(),
    );

    let first = enqueue(&app, &synthetic::remuneration_zip()).await;
    assert_eq!(state(&pool, first).await, ("queued".into(), 0, 0, 0));
    assert_eq!(published(&pool, first).await, 0);
    ingest_jobs::run(worker.clone(), config.clone(), true)
        .await
        .unwrap();
    assert_eq!(state(&pool, first).await, ("completed".into(), 1, 1, 1));

    let resumed = enqueue(&app, XML).await;
    sqlx::query(
        "UPDATE esocial.archive_imports SET state='running',attempts=1,xml_documents=1 WHERE id=$1",
    )
    .bind(resumed)
    .execute(&owner)
    .await
    .unwrap();
    let bogus = "f".repeat(64);
    sqlx::query("INSERT INTO esocial.archive_import_documents(import_id,ordinal,xml_hash,xml_bytes,metadata) VALUES($1,1,$2,4,'{}')")
        .bind(resumed).bind(&bogus).execute(&owner).await.unwrap();
    assert_eq!(published(&pool, resumed).await, 0);
    ingest_jobs::run(worker.clone(), config.clone(), true)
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
    ingest_jobs::run(worker.clone(), config.clone(), true)
        .await
        .unwrap();
    assert_eq!(state(&pool, correction_id).await.0, "completed");
    assert!(decisions(&pool)
        .await
        .contains(&("SYNTH-REMUN-2".into(), "pending".into())));

    let pending_original = enqueue(&app, original.as_bytes()).await;
    sqlx::query("UPDATE esocial.archive_imports SET state='running',attempts=1 WHERE id=$1")
        .bind(pending_original)
        .execute(&owner)
        .await
        .unwrap();
    sqlx::query("INSERT INTO esocial.archive_import_documents(import_id,ordinal,xml_hash,xml_bytes,metadata,business)
        SELECT $1,1,$2,4,'{}',business FROM esocial.archive_import_documents WHERE import_id=$3")
        .bind(pending_original).bind(&bogus).bind(correction_id).execute(&owner).await.unwrap();
    assert_eq!(published(&pool, pending_original).await, 0);
    assert!(decisions(&pool)
        .await
        .contains(&("SYNTH-REMUN-2".into(), "pending".into())));

    ingest_jobs::run(worker.clone(), config.clone(), true)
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
    ingest_jobs::run(worker.clone(), config.clone(), true)
        .await
        .unwrap();
    assert!(decisions(&pool)
        .await
        .contains(&("SYNTH-EXCLUSION-1".into(), "pending".into())));
    enqueue(&app, second_employer.as_bytes()).await;
    ingest_jobs::run(worker.clone(), config.clone(), true)
        .await
        .unwrap();
    let final_decisions = decisions(&pool).await;
    assert!(final_decisions.contains(&("SYNTH-EXCLUSION-1".into(), "exclusion_applied".into())));
    assert!(final_decisions.contains(&("SYNTH-REMUN-3".into(), "excluded".into())));
    assert!(final_decisions.contains(&("SYNTH-REMUN-2".into(), "effective".into())));

    let malformed = enqueue(&app, b"<eSocial>").await;
    ingest_jobs::run(worker.clone(), config.clone(), true)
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
        403
    );
    bulk_publication_and_recovery(&pool, &worker, &config, &app).await;
    cadastral_recovery(&pool, &owner, &worker, &config, &app).await;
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
    let report = identity::secured(
        platform_web::consultation_http::routes(pool.clone()),
        pool.clone(),
    );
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

async fn bulk_publication_and_recovery(
    pool: &PgPool,
    worker: &PgPool,
    config: &Config,
    app: &Router,
) {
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
    ingest_jobs::run(worker.clone(), config.clone(), true)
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
    ingest_jobs::run(worker.clone(), config.clone(), true)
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
    ingest_jobs::run(worker.clone(), config.clone(), true)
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
    ingest_jobs::run(worker.clone(), config.clone(), true)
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

fn cadastral_xml(
    kind: &str,
    identity: &str,
    receipt: &str,
    operation: &str,
    contents: &str,
) -> String {
    format!(
        r#"<eSocial xmlns="urn:fictional-download"><retornoProcessamentoDownload><evento>
        <eSocial xmlns="urn:fictional-event"><{kind} Id="{identity}">
        <ideEvento><tpAmb>1</tpAmb>{operation}</ideEvento>
        <ideEmpregador><tpInsc>1</tpInsc><nrInsc>45450000</nrInsc></ideEmpregador>
        {contents}</{kind}></eSocial></evento><recibo><eSocial xmlns="urn:fictional-receipt">
        <retornoEvento Id="{identity}"><processamento><cdResposta>201</cdResposta></processamento>
        <recibo><nrRecibo>{receipt}</nrRecibo></recibo></retornoEvento>
        </eSocial></recibo></retornoProcessamentoDownload></eSocial>"#,
    )
}

fn admission(
    matricula: &str,
    identity: &str,
    receipt: &str,
    operation: &str,
    name: &str,
) -> String {
    cadastral_xml(
        "evtAdmissao",
        identity,
        receipt,
        operation,
        &format!(
            r#"<trabalhador><cpfTrab>00000000000</cpfTrab><nmTrab>{name}</nmTrab>
            <nascimento><dtNascto>1988-04-24</dtNascto></nascimento>
            <dependente><nmDep>Ignorar dependente</nmDep></dependente></trabalhador>
            <vinculo><matricula>{matricula}</matricula><infoRegimeTrab><infoCeletista>
            <dtAdm>2025-11-15</dtAdm></infoCeletista></infoRegimeTrab>
            <infoContrato><nmCargo>Função fictícia</nmCargo></infoContrato></vinculo>"#
        ),
    )
}

async fn submit(worker: &PgPool, config: &Config, app: &Router, input: &[u8]) -> Uuid {
    let id = enqueue(app, input).await;
    ingest_jobs::run(worker.clone(), config.clone(), true)
        .await
        .unwrap();
    assert_eq!(state(worker, id).await.0, "completed");
    id
}

async fn export_contains_name(pool: &PgPool, company: i64, name: &str) {
    use calamine::Reader;
    let report = identity::secured(
        platform_web::consultation_http::routes(pool.clone()),
        pool.clone(),
    );
    let response = report.oneshot(
        Request::post("/api/esocial/consulta/exportar/xlsx")
            .header("host", "localhost")
            .header("x-esocial-request", "1")
            .header("content-type", "application/json")
            .body(Body::from(serde_json::json!({
                "company_id": company, "first": "2026-01", "last": "2026-02", "reference_profile": true
            }).to_string())).unwrap()
    ).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = to_bytes(response.into_body(), 2_000_000).await.unwrap();
    let mut book = calamine::Xlsx::new(std::io::Cursor::new(bytes)).unwrap();
    let totals = book.worksheet_range("Totais").unwrap();
    assert!(totals.cells().any(|(_, _, cell)| cell.to_string() == name));
}

async fn payroll_fingerprint(pool: &PgPool) -> (String, String, String) {
    sqlx::query_as("SELECT
        (SELECT md5(string_agg(to_jsonb(e)::text, '' ORDER BY e.xml_hash)) FROM esocial.remuneration_events e),
        (SELECT md5(string_agg(to_jsonb(i)::text, '' ORDER BY i.xml_hash,i.ordinal)) FROM esocial.remuneration_items i),
        (SELECT md5(string_agg(to_jsonb(d)::text, '' ORDER BY d.xml_hash)) FROM esocial.remuneration_decisions d)")
        .fetch_one(pool).await.unwrap()
}

async fn cadastral_recovery(
    pool: &PgPool,
    owner: &PgPool,
    worker: &PgPool,
    config: &Config,
    app: &Router,
) {
    let company: i64 = sqlx::query_scalar(
        "INSERT INTO core.companies(legal_name) VALUES ('Empresa fictícia cadastral') RETURNING id",
    )
    .fetch_one(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO core.company_identifiers(kind,number,company_id) VALUES ('1','45450000',$1)",
    )
    .bind(company)
    .execute(pool)
    .await
    .unwrap();

    let payroll = business_xml()
        .replace(">00000000</pay:nrInsc>", ">45450000</pay:nrInsc>")
        .replace("SYNTH-REMUN-1", "CAD-PAYROLL")
        .replace("SYNTH-R-1", "CAD-PAYROLL-R");
    submit(worker, config, app, payroll.as_bytes()).await;
    let before = consult(pool, company).await;
    assert!(before["workers"][0]["name"].is_null());
    let fingerprint = payroll_fingerprint(pool).await;

    let original_indicator = "<indRetif>1</indRetif>";
    let correction_indicator =
        "<indRetif>2</indRetif><nrRecibo>CAD-ADMISSION-ORIGINAL-R</nrRecibo>";
    let correction = admission(
        "9001",
        "CAD-ADMISSION-RECT",
        "CAD-ADMISSION-RECT-R",
        correction_indicator,
        "Nome fictício confirmado",
    );
    let first = admission(
        "9001",
        "CAD-ADMISSION-ORIGINAL",
        "CAD-ADMISSION-ORIGINAL-R",
        original_indicator,
        "Nome fictício anterior",
    );
    let second = admission(
        "9002",
        "CAD-ADMISSION-SECOND",
        "CAD-ADMISSION-SECOND-R",
        original_indicator,
        "Nome fictício confirmado",
    );
    let provisional = cadastral_xml("evtAltCadastral", "CAD-PERSON-PENDING", "CAD-PERSON-R",
        "<indRetif>2</indRetif><nrRecibo>CAD-ORIGINAL-AUSENTE</nrRecibo>",
        "<ideTrabalhador><cpfTrab>00100000000</cpfTrab></ideTrabalhador><alteracao><dtAlteracao>2026-02-02</dtAlteracao><dadosTrabalhador><nmTrab>Nome fictício provisório</nmTrab></dadosTrabalhador></alteracao>");
    let contract = cadastral_xml("evtAltContratual", "CAD-CONTRACT", "CAD-CONTRACT-R", original_indicator,
        "<ideVinculo><cpfTrab>00000000000</cpfTrab><matricula>9001</matricula></ideVinculo><altContratual><dtAlteracao>2026-02-01</dtAlteracao><dtEf>2026-01-25</dtEf><vinculo><infoContrato><nmCargo>Nova função fictícia</nmCargo></infoContrato></vinculo></altContratual>");
    let termination = cadastral_xml("evtDeslig", "CAD-TERMINATION", "CAD-TERMINATION-R", original_indicator,
        "<ideVinculo><cpfTrab>00000000000</cpfTrab><matricula>9001</matricula></ideVinculo><infoDeslig><dtDeslig>2026-02-15</dtDeslig></infoDeslig>");
    let wrong_receipt = second.replace(
        "<retornoEvento Id=\"CAD-ADMISSION-SECOND\">",
        "<retornoEvento Id=\"UNRELATED\">",
    );
    let unverified = second.replace("<cdResposta>201", "<cdResposta>401");
    let test_environment = second
        .replace("<tpAmb>1", "<tpAmb>2")
        .replace("9002", "9003")
        .replace("Nome fictício confirmado", "Nome fictício de teste");
    let invalid_date = termination
        .replace("2026-02-15", "2026-02-31")
        .replace("CAD-TERMINATION", "CAD-INVALID-TERMINATION");
    let archived = archive(&[
        ("correction.xml", correction.as_bytes()),
        ("provisional.xml", provisional.as_bytes()),
        ("wrong-receipt.xml", wrong_receipt.as_bytes()),
        ("rejected.xml", unverified.as_bytes()),
        ("test-environment.xml", test_environment.as_bytes()),
        ("invalid-date.xml", invalid_date.as_bytes()),
        ("contract.xml", contract.as_bytes()),
        ("termination.xml", termination.as_bytes()),
        ("payroll.xml", payroll.as_bytes()),
    ]);

    // Simulate a legacy job that retained the source but indexed no cadastral facts.
    let legacy = enqueue(app, &archived).await;
    sqlx::query(
        "UPDATE esocial.archive_imports SET state='completed',finished_at=now() WHERE id=$1",
    )
    .bind(legacy)
    .execute(owner)
    .await
    .unwrap();
    // A prior index retained employer scope independently from cadastral evidence.
    sqlx::query("INSERT INTO esocial.archive_import_documents(import_id,ordinal,xml_hash,xml_bytes,metadata)
      VALUES($1,1,repeat('b',64),1,'{\"employer_type\":\"1\",\"employer_number\":\"45450000\"}')")
        .bind(legacy).execute(owner).await.unwrap();
    let path = format!("/api/esocial/import-jobs/{legacy}/cadastral-backfill");
    let (code, reply) = api(app, "POST", &path, None).await;
    assert_eq!(code, StatusCode::ACCEPTED);
    assert_eq!(api(app, "POST", &path, None).await.0, StatusCode::CONFLICT);
    let backfill: Uuid = reply["id"].as_str().unwrap().parse().unwrap();
    ingest_jobs::run(worker.clone(), config.clone(), true)
        .await
        .unwrap();
    let (only, summary, published_payroll): (bool, Value, bool) = sqlx::query_as(
        "SELECT cadastral_only,cadastral_summary,publication_summary IS NOT NULL FROM esocial.archive_imports WHERE id=$1"
    ).bind(backfill).fetch_one(pool).await.unwrap();
    assert!(only && !published_payroll);
    assert_eq!(summary["found"], 8);
    assert_eq!(published(pool, backfill).await, 0);
    assert_eq!(payroll_fingerprint(pool).await, fingerprint);
    assert_eq!(
        person_name(pool, "00100000000").await.as_deref(),
        Some("Nome fictício provisório")
    );
    let pending = identity::secured(
        platform_web::pending_http::routes(pool.clone()),
        pool.clone(),
    );
    let (status, queue) = api(&pending, "GET", "/api/esocial/pendencias", None).await;
    assert_eq!(status, StatusCode::OK);
    assert!(queue["items"]
        .as_array()
        .unwrap()
        .iter()
        .any(|item| item["event_type"] == "S-2205"
            && item["issue"] == "missing_target_receipt"
            && item["evidence_name"] == "Nome fictício provisório"));
    assert!(queue["items"]
        .as_array()
        .unwrap()
        .iter()
        .any(|item| item["issue"] == "receipt_event_mismatch"));
    assert!(queue["items"]
        .as_array()
        .unwrap()
        .iter()
        .any(|item| item["issue"] == "invalid_effective_date"));
    assert!(person_name(pool, "00000000000").await.is_none());

    submit(worker, config, app, first.as_bytes()).await;
    submit(worker, config, app, second.as_bytes()).await;
    let after = consult(pool, company).await;
    assert_eq!(after["totals"], before["totals"]);
    assert_eq!(after["workers"][0]["name"], "Nome fictício confirmado");
    let status_and_end: Vec<(String, String, Option<String>)> = sqlx::query_as(
        "SELECT matricula,s.status,r.termination::text FROM esocial.employment_relationships r
         JOIN esocial.current_employment_status s ON s.relationship_id=r.id
         WHERE company_id=$1 AND NOT r.cadastral_inactive ORDER BY matricula",
    )
    .bind(company)
    .fetch_all(pool)
    .await
    .unwrap();
    assert_eq!(
        status_and_end,
        [
            (
                "9001".into(),
                "terminated".into(),
                Some("2026-02-15".into())
            ),
            ("9002".into(), "active".into(), None),
        ]
    );
    let contract_dates: (String,String) = sqlx::query_as(
        "SELECT o.observed_on::text,o.effective_on::text FROM esocial.contract_observations o
         JOIN esocial.current_contract_observation c ON c.relationship_id=o.relationship_id AND c.source_hash=o.source_hash
         JOIN esocial.employment_relationships r ON r.id=o.relationship_id WHERE r.company_id=$1 AND r.matricula='9001'"
    ).bind(company).fetch_one(pool).await.unwrap();
    assert_eq!(contract_dates, ("2026-02-01".into(), "2026-01-25".into()));
    export_contains_name(pool, company, "Nome fictício confirmado").await;

    let exclusion = cadastral_xml("evtExclusao", "CAD-EXCLUSION", "CAD-EXCLUSION-R", "",
        "<infoExclusao><tpEvento>S-2299</tpEvento><nrRecEvt>CAD-TERMINATION-R</nrRecEvt><ideTrabalhador><cpfTrab>00000000000</cpfTrab></ideTrabalhador></infoExclusao>");
    submit(worker, config, app, exclusion.as_bytes()).await;
    let end: Option<chrono::NaiveDate> = sqlx::query_scalar(
        "SELECT termination FROM esocial.employment_relationships WHERE company_id=$1 AND matricula='9001'"
    ).bind(company).fetch_one(pool).await.unwrap();
    assert!(end.is_none());
    let excluded_admission = exclusion
        .replace("CAD-EXCLUSION", "CAD-EXCLUSION-ADMISSION")
        .replace("S-2299", "S-2200")
        .replace("CAD-TERMINATION-R", "CAD-ADMISSION-SECOND-R");
    submit(worker, config, app, excluded_admission.as_bytes()).await;
    let inactive: bool = sqlx::query_scalar(
        "SELECT cadastral_inactive FROM esocial.employment_relationships WHERE company_id=$1 AND matricula='9002'"
    ).bind(company).fetch_one(pool).await.unwrap();
    assert!(inactive);

    sqlx::query("UPDATE core.people SET name='Conferido manualmente',manually_confirmed=true WHERE cpf='00000000000'")
        .execute(pool).await.unwrap();
    let (code, response) = api(app, "POST", &path, None).await;
    assert_eq!(code, StatusCode::ACCEPTED);
    ingest_jobs::run(worker.clone(), config.clone(), true)
        .await
        .unwrap();
    let count: i64 = sqlx::query_scalar(
        "SELECT (cadastral_summary->>'new')::bigint FROM esocial.archive_imports WHERE id=$1",
    )
    .bind(Uuid::parse_str(response["id"].as_str().unwrap()).unwrap())
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(count, 0);
    let (people, relationships): (i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM core.people), (SELECT count(*) FROM esocial.employment_relationships WHERE company_id=$1)"
    ).bind(company).fetch_one(pool).await.unwrap();
    assert_eq!((people, relationships), (2, 2));
    assert_eq!(
        person_name(pool, "00000000000").await.as_deref(),
        Some("Conferido manualmente")
    );
    assert_eq!(payroll_fingerprint(pool).await, fingerprint);
    assert_eq!(consult(pool, company).await["totals"], before["totals"]);
    let (_, queue) = api(&pending, "GET", "/api/esocial/pendencias", None).await;
    assert!(queue["items"]
        .as_array()
        .unwrap()
        .iter()
        .any(|item| item["issue"] == "person_registry_name_conflict"));
    cadastral_before_payroll(
        pool,
        worker,
        config,
        app,
        &after,
        &[&first, &second, &correction, &contract, &termination],
        &payroll,
    )
    .await;
}

async fn cadastral_before_payroll(
    pool: &PgPool,
    worker: &PgPool,
    config: &Config,
    app: &Router,
    baseline: &Value,
    documents: &[&str],
    payroll: &str,
) {
    let company: i64 = sqlx::query_scalar(
        "INSERT INTO core.companies(legal_name) VALUES ('Empresa fictícia de ordem inversa') RETURNING id",
    ).fetch_one(pool).await.unwrap();
    sqlx::query(
        "INSERT INTO core.company_identifiers(kind,number,company_id) VALUES ('1','45460000',$1)",
    )
    .bind(company)
    .execute(pool)
    .await
    .unwrap();
    let other_company = |xml: &str| {
        xml.replace(">45450000<", ">45460000<")
            .replace(">00000000000<", ">00200000000<")
    };
    for xml in documents {
        submit(worker, config, app, other_company(xml).as_bytes()).await;
    }
    assert_eq!(
        person_name(pool, "00200000000").await.as_deref(),
        Some("Nome fictício confirmado")
    );
    submit(worker, config, app, other_company(payroll).as_bytes()).await;
    let report = consult(pool, company).await;
    assert_eq!(report["totals"], baseline["totals"]);
    assert_eq!(report["workers"][0]["name"], baseline["workers"][0]["name"]);
    assert_eq!(
        report["workers"][0]["matriculas"],
        baseline["workers"][0]["matriculas"]
    );
    let employment = report["workers"][0]["employments"].as_array().unwrap();
    let original = baseline["workers"][0]["employments"].as_array().unwrap();
    assert_eq!(employment.len(), original.len());
    for (left, right) in employment.iter().zip(original) {
        for key in ["matricula", "admission", "termination", "status"] {
            assert_eq!(left[key], right[key]);
        }
    }
}

async fn person_name(pool: &PgPool, cpf: &str) -> Option<String> {
    sqlx::query_scalar("SELECT name FROM core.people WHERE cpf=$1")
        .bind(cpf)
        .fetch_optional(pool)
        .await
        .unwrap()
        .flatten()
}
