#![cfg(feature = "ssr")]

#[path = "support/identity.rs"]
#[allow(dead_code)]
mod identity;

use axum::{
    body::{to_bytes, Body},
    http::{Request, StatusCode},
    Router,
};
use platform_web::{consultation_http, ingest_jobs, pending_http};
use serde_json::{json, Value};
use sqlx::{
    postgres::{PgConnectOptions, PgPoolOptions},
    PgPool,
};
use std::{
    io::{Cursor, Write},
    str::FromStr,
};
use tower::ServiceExt;

#[allow(dead_code)]
#[path = "support/remuneration.rs"]
mod synthetic;

async fn pool(key: &str) -> PgPool {
    let options = PgConnectOptions::from_str(&std::env::var(key).unwrap()).unwrap();
    assert!(options
        .get_database()
        .unwrap()
        .starts_with("workspace_test"));
    PgPoolOptions::new().connect_with(options).await.unwrap()
}

async fn response(app: &Router, request: Request<Body>) -> (StatusCode, Value) {
    let result = app.clone().oneshot(request).await.unwrap();
    assert_eq!(result.headers()["cache-control"], "no-store");
    let status = result.status();
    let bytes = to_bytes(result.into_body(), 1_000_000).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap_or_default())
}

async fn json_request(app: &Router, method: &str, path: &str, data: Value) -> (StatusCode, Value) {
    response(
        app,
        Request::builder()
            .method(method)
            .uri(path)
            .header("host", "localhost")
            .header("x-esocial-request", "1")
            .header("content-type", "application/json")
            .body(Body::from(data.to_string()))
            .unwrap(),
    )
    .await
}

async fn stage(app: &Router, id: &str, bytes: &[u8]) -> StatusCode {
    let mut body =
        b"--stage\r\nContent-Disposition: form-data; name=\"file\"; filename=\"source\"\r\n\r\n"
            .to_vec();
    body.extend_from_slice(bytes);
    body.extend_from_slice(b"\r\n--stage--\r\n");
    response(
        app,
        Request::post("/api/esocial/import-jobs/upload")
            .header("host", "localhost")
            .header("x-esocial-request", "1")
            .header("content-type", "multipart/form-data; boundary=stage")
            .header("x-esocial-upload-id", id)
            .body(Body::from(body))
            .unwrap(),
    )
    .await
    .0
}

fn zip(name: &str, bytes: &[u8]) -> Vec<u8> {
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    writer
        .start_file(name, zip::write::SimpleFileOptions::default())
        .unwrap();
    writer.write_all(bytes).unwrap();
    writer.finish().unwrap().into_inner()
}

#[tokio::test]
#[ignore = "Requires an isolated, empty migrated workspace_test PostgreSQL database"]
async fn stages_a_whole_batch_and_resolves_only_the_selected_declaration() {
    let owner = pool("WORKSPACE_TEST_OWNER").await;
    let runtime = pool("WORKSPACE_TEST_URL").await;
    let worker = pool("WORKSPACE_TEST_WORKER").await;
    sqlx::raw_sql(
        "
      INSERT INTO core.companies(legal_name) VALUES ('Empresa fictícia A'),('Empresa fictícia B');
      INSERT INTO core.company_identifiers VALUES ('1','11110000',1),('1','11110001',2);
      INSERT INTO core.people(cpf,name) VALUES ('00000000000','Pessoa fictícia');
      INSERT INTO esocial.employment_relationships(company_id,person_id,matricula,admission)
      VALUES (1,1,NULL,'2024-01-01'),(1,1,NULL,'2025-01-01'),(2,1,NULL,'2025-01-01');
    ",
    )
    .execute(&owner)
    .await
    .unwrap();
    identity::seed(&owner, false).await;
    identity::approve_synthetic_sources(&owner).await;
    let config = ingest_jobs::Config::from_env(None).unwrap();
    let app: Router = ingest_jobs::routes(runtime.clone(), Some(config.clone()))
        .merge(pending_http::routes(runtime.clone()))
        .merge(consultation_http::routes(runtime.clone()));
    let app = identity::secured(app, runtime.clone());
    let payroll = synthetic::REMUNERATION
        .replace("<pay:ideEvento>", "<pay:ideEvento><pay:tpAmb>1</pay:tpAmb>")
        .replace(
            "<pay:idePeriodo>",
            "<pay:idePeriodo><pay:perRef>2025-12</pay:perRef>",
        )
        .replace("<pay:dmDev>", "<pay:dmDev><pay:codCateg>741</pay:codCateg>")
        .replace(">00000000<", ">11110000<")
        .replace("<pay:matricula>9001</pay:matricula>", "")
        .replace("<pay:matricula>9002</pay:matricula>", "");
    let archive = zip("inner.zip", &zip("event.xml", payroll.as_bytes()));
    let other=br#"<eSocial><evtAdmissao Id="SYNTH-EXTRA"><ideEvento><tpAmb>1</tpAmb></ideEvento><ideEmpregador><tpInsc>1</tpInsc><nrInsc>11110000</nrInsc></ideEmpregador></evtAdmissao></eSocial>"#;
    let (status,batch)=json_request(&app,"POST","/api/esocial/import-jobs/batches",
        json!({"files":[{"name":"origem.zip","bytes":archive.len()},{"name":"evento.xml","bytes":other.len()}]})).await;
    assert_eq!(status, 201);
    let id = batch["id"].as_str().unwrap();
    let first = batch["jobs"][0].as_str().unwrap();
    let second = batch["jobs"][1].as_str().unwrap();
    let submit = format!("/api/esocial/import-jobs/batches/{id}/submit");
    assert_eq!(stage(&app, first, &archive).await, 202);
    assert_eq!(stage(&app, first, &archive).await, 202);
    assert_eq!(
        json_request(&app, "POST", &submit, Value::Null).await.0,
        409
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM jobs.queue")
            .fetch_one(&runtime)
            .await
            .unwrap(),
        0
    );
    assert_eq!(stage(&app, second, other).await, 202);
    for _ in 0..2 {
        assert_eq!(
            json_request(&app, "POST", &submit, Value::Null).await.0,
            202
        );
    }
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM jobs.queue")
            .fetch_one(&runtime)
            .await
            .unwrap(),
        2
    );
    for _ in 0..2 {
        ingest_jobs::run(worker.clone(), config.clone(), true)
            .await
            .unwrap();
    }
    let (status, history) =
        json_request(&app, "GET", "/api/esocial/import-jobs", Value::Null).await;
    assert_eq!(status, 200);
    assert_eq!(history["jobs"].as_array().unwrap().len(), 2);
    assert!(history["jobs"]
        .as_array()
        .unwrap()
        .iter()
        .all(|job| job["batch_id"] == id && job["state"] == "completed"));
    let query = json!({"company_id":1,"first":"2026-01","last":"2026-01","reference_profile":true,"group":"relationship"});
    let (status, initial) =
        json_request(&app, "POST", "/api/esocial/consulta", query.clone()).await;
    assert_eq!(status, 200, "{initial}");
    assert_eq!(initial["worker_count"], 2);
    assert!(initial["workers"]
        .as_array()
        .unwrap()
        .iter()
        .all(|row| row["key"]["contract"]["source_group"].is_string()));

    let (status, pending) = json_request(&app, "GET", "/api/esocial/pendencias", Value::Null).await;
    assert_eq!(status, 200, "{pending}");
    let pending = pending["items"].as_array().unwrap();
    let monthly: Vec<_> = pending
        .iter()
        .filter(|row| row["effective"] == true && row["matricula"].is_null())
        .collect();
    // Two current declarations and one prior declaration for the same CPF.
    assert_eq!(monthly.len(), 3);
    let item = &monthly[0];
    let choices = format!(
        "/api/esocial/pendencias/vinculos?hash={}&group={}",
        item["hash"].as_str().unwrap(),
        item["group"]
    );
    let (status, body) = json_request(&app, "GET", &choices, Value::Null).await;
    assert_eq!(status, 200);
    assert_eq!(body.as_array().unwrap().len(), 2);
    let path = "/api/esocial/pendencias/vincular";
    let link = |relationship_id| json!({"hash":item["hash"],"group":item["group"],"relationship_id":relationship_id});
    assert_eq!(json_request(&app, "POST", path, link(3)).await.0, 409);
    assert_eq!(json_request(&app, "POST", path, link(1)).await.0, 200);
    assert_eq!(json_request(&app, "POST", path, link(2)).await.0, 409);
    let linked=sqlx::query_scalar::<_,i64>("SELECT count(DISTINCT declaration_group) FROM esocial.effective_remuneration WHERE identity_state='resolved'").fetch_one(&runtime).await.unwrap();
    assert_eq!(linked, 1);
    assert_eq!(
        json_request(&app, "POST", "/api/esocial/consulta", query)
            .await
            .1["totals"],
        initial["totals"]
    );

    let (_, draft) = json_request(
        &app,
        "POST",
        "/api/esocial/import-jobs/batches",
        json!({
            "files":[{"name":"cancelar.xml","bytes":other.len()}]
        }),
    )
    .await;
    let file = draft["jobs"][0].as_str().unwrap();
    assert_eq!(stage(&app, file, other).await, 202);
    let cancel = format!(
        "/api/esocial/import-jobs/batches/{}/cancel",
        draft["id"].as_str().unwrap()
    );
    assert_eq!(
        json_request(&app, "POST", &cancel, Value::Null).await.0,
        204
    );
    assert!(
        !std::path::PathBuf::from(std::env::var_os("ESOCIAL_STORAGE_DIR").unwrap())
            .join(file)
            .exists()
    );
}
