#![cfg(feature = "ssr")]

use axum::{
    body::{to_bytes, Body},
    http::{header, Request, StatusCode},
    Router,
};
use module_esocial::registry::{
    Disposition, Field, PendingReview, ReviewEdit, Status, WorkerEdit, WorkerRecord,
};
use platform_core::registry::{Company, CompanyEdit, Establishment, Registration};
use serde_json::{json, Value};
use sqlx::{
    postgres::{PgConnectOptions, PgPoolOptions},
    PgPool,
};
use std::{path::PathBuf, str::FromStr};
use tower::ServiceExt;

const XLSX: &[u8] = include_bytes!("../fixtures/synthetic/worker-registry.xlsx");
const ROOT: &str = "/api/registry";
const PREVIEWS: &str = "/api/registry/previews";

fn connect(which: &str) -> PgConnectOptions {
    let options = PgConnectOptions::from_str(
        &std::env::var(which).expect("dedicated test database required"),
    )
    .unwrap();
    assert!(options
        .get_database()
        .is_some_and(|name| name.starts_with("registry_test")));
    assert_eq!(options.get_host(), "localhost");
    options
}

async fn send(
    router: &Router,
    method: &str,
    path: &str,
    cookie: Option<&str>,
    content: &str,
    body: Vec<u8>,
) -> (StatusCode, Value, Option<String>) {
    let mut request = Request::builder()
        .uri(path)
        .method(method)
        .header(header::HOST, "localhost")
        .header("x-esocial-request", "1")
        .header(header::CONTENT_TYPE, content);
    if let Some(cookie) = cookie {
        request = request.header(header::COOKIE, cookie);
    }
    let response = router
        .clone()
        .oneshot(request.body(Body::from(body)).unwrap())
        .await
        .unwrap();
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    let cookie = response
        .headers()
        .get(header::SET_COOKIE)
        .map(|v| v.to_str().unwrap().split(';').next().unwrap().to_string());
    let status = response.status();
    let body = to_bytes(response.into_body(), 4 * 1024 * 1024)
        .await
        .unwrap();
    let response = serde_json::from_slice(&body).unwrap_or(Value::Null);
    (status, response, cookie)
}

fn form(field: &str, value: &[u8]) -> Vec<u8> {
    let mut body =
        format!("--registry-test\r\nContent-Disposition: form-data; name=\"{field}\"\r\n\r\n")
            .into_bytes();
    body.extend_from_slice(value);
    body.extend_from_slice(b"\r\n--registry-test--\r\n");
    body
}
async fn upload(router: &Router, cookie: Option<&str>) -> (PendingReview, String) {
    let (code, value, new_cookie) = send(
        router,
        "POST",
        PREVIEWS,
        cookie,
        "multipart/form-data; boundary=registry-test",
        form("file", XLSX),
    )
    .await;
    assert_eq!(code, StatusCode::OK, "{value}");
    (
        serde_json::from_value(value).unwrap(),
        new_cookie.or_else(|| cookie.map(str::to_owned)).unwrap(),
    )
}
async fn submit(
    router: &Router,
    method: &str,
    path: &str,
    cookie: Option<&str>,
    payload: &impl serde::Serialize,
) -> (StatusCode, Value) {
    let (status, body, _) = send(
        router,
        method,
        path,
        cookie,
        "application/json",
        serde_json::to_vec(payload).unwrap(),
    )
    .await;
    (status, body)
}
async fn edit(
    router: &Router,
    pending: &PendingReview,
    cookie: &str,
    change: impl FnOnce(&mut ReviewEdit),
) -> PendingReview {
    let mut edit = ReviewEdit {
        revision: pending.revision,
        company_id: pending.review.company_id,
        legal_name: pending.review.legal_name.clone(),
        rows: pending
            .review
            .rows
            .iter()
            .map(|row| (row.row, row.input.clone()))
            .collect(),
    };
    change(&mut edit);
    let (status, body) = submit(
        router,
        "PUT",
        &format!("{PREVIEWS}/{}", pending.id),
        Some(cookie),
        &edit,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    serde_json::from_value(body).unwrap()
}
async fn commit(
    router: &Router,
    pending: &PendingReview,
    cookie: Option<&str>,
) -> (StatusCode, Value) {
    submit(
        router,
        "POST",
        &format!("{PREVIEWS}/{}/confirm", pending.id),
        cookie,
        &json!({"revision":pending.revision}),
    )
    .await
}
async fn sizes(pool: &PgPool) -> (i64, i64, i64, i64) {
    sqlx::query_as("SELECT (SELECT count(*) FROM core.companies),(SELECT count(*) FROM core.people),
        (SELECT count(*) FROM esocial.employment_relationships),(SELECT count(*) FROM esocial.contract_observations)")
        .fetch_one(pool).await.unwrap()
}

#[tokio::test]
#[ignore = "Requires an empty, migrated disposable PostgreSQL registry_test database"]
async fn registry_lifecycle_and_transaction_rollback() {
    let pool = PgPoolOptions::new()
        .connect_with(connect("REGISTRY_TEST_URL"))
        .await
        .unwrap();
    let owner = PgPoolOptions::new()
        .connect_with(connect("REGISTRY_TEST_OWNER_URL"))
        .await
        .unwrap();
    assert_eq!(sizes(&pool).await, (0, 0, 0, 0));
    let directory = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let target = outside.path().join("outside.xlsx");
    std::fs::write(&target, XLSX).unwrap();
    std::fs::write(directory.path().join("fictional.xlsx"), XLSX).unwrap();
    std::os::unix::fs::symlink(target, directory.path().join("symlink.xlsx")).unwrap();
    let router: Router =
        platform_web::registry_http::routes(pool.clone(), Some(PathBuf::from(directory.path())));
    let (status, files, _) = send(
        &router,
        "GET",
        &format!("{ROOT}/files"),
        None,
        "text/plain",
        Vec::new(),
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(files["files"].as_array().unwrap().len(), 1);
    let (status, _, _) = send(
        &router,
        "POST",
        PREVIEWS,
        None,
        "multipart/form-data; boundary=registry-test",
        form("local_file", b"../outside.xlsx"),
    )
    .await;
    assert_eq!(status, 404);
    let (status, _, _) = send(
        &router,
        "POST",
        PREVIEWS,
        None,
        "multipart/form-data; boundary=registry-test",
        form("file", &vec![0; 8 * 1024 * 1024 + 1]),
    )
    .await;
    assert_eq!(status, 413);

    let id = files["files"][0]["id"].as_str().unwrap();
    let (status, preview, cookie) = send(
        &router,
        "POST",
        PREVIEWS,
        None,
        "multipart/form-data; boundary=registry-test",
        form("local_file", id.as_bytes()),
    )
    .await;
    assert_eq!(status, 200);
    let preview: PendingReview = serde_json::from_value(preview).unwrap();
    let cookie = cookie.unwrap();
    assert!(!preview.review.ready);
    assert!(preview.review.legal_name.is_empty());
    assert_eq!(preview.review.rows[0].suggested, Status::Active);
    assert_eq!(sizes(&pool).await, (0, 0, 0, 0));
    assert_eq!(commit(&router, &preview, None).await.0, 404);
    assert_eq!(
        send(
            &router,
            "DELETE",
            &format!("{PREVIEWS}/{}", preview.id),
            Some(&cookie),
            "application/json",
            Vec::new()
        )
        .await
        .0,
        204
    );
    assert_eq!(commit(&router, &preview, Some(&cookie)).await.0, 404);
    assert_eq!(sizes(&pool).await, (0, 0, 0, 0));

    let (preview, cookie) = upload(&router, Some(&cookie)).await;
    let duplicates = edit(&router, &preview, &cookie, |edit| {
        edit.legal_name = "Empresa Fictícia".into();
        edit.rows.push((1000, edit.rows[0].1.clone()));
    })
    .await;
    assert_eq!(duplicates.review.counts.conflicting, 2);
    let ready = edit(&router, &duplicates, &cookie, |edit| {
        edit.rows[0].1.status = Some(Status::Active);
        edit.rows[1].1.fields.insert(Field::Matricula, "002".into());
    })
    .await;
    assert!(ready.review.ready);
    assert_eq!(ready.review.counts.new, 2);
    assert_eq!(commit(&router, &duplicates, Some(&cookie)).await.0, 409);
    assert_eq!(commit(&router, &ready, Some(&cookie)).await.0, 200);
    assert_eq!(sizes(&pool).await, (1, 1, 2, 2));

    let (again, cookie) = upload(&router, Some(&cookie)).await;
    assert!(again.review.ready);
    assert_eq!(again.review.counts.unchanged, 1);
    assert_eq!(commit(&router, &again, Some(&cookie)).await.0, 200);
    assert_eq!(sizes(&pool).await, (1, 1, 2, 2));

    let (next, cookie) = upload(&router, Some(&cookie)).await;
    let altered = edit(&router, &next, &cookie, |edit| {
        edit.rows[0]
            .1
            .fields
            .insert(Field::Salary, "1850.20".into());
    })
    .await;
    assert_eq!(altered.review.counts.updated, 1);
    assert_eq!(commit(&router, &altered, Some(&cookie)).await.0, 200);
    assert_eq!(sizes(&pool).await, (1, 1, 2, 3));

    let (stale, _) = upload(&router, Some(&cookie)).await;
    let (status, workers) = submit(
        &router,
        "POST",
        &format!("{ROOT}/workers/search"),
        None,
        &json!({"text":"001","status":"active"}),
    )
    .await;
    assert_eq!(status, 200);
    let mut records: Vec<WorkerRecord> = serde_json::from_value(workers).unwrap();
    assert_eq!(records.len(), 1);
    let mut record = records.pop().unwrap();
    let canonical_cpf = record.person.cpf.clone();
    record
        .input
        .fields
        .insert(Field::Name, "Nome Confirmado".into());
    record
        .input
        .fields
        .insert(Field::Cpf, "012.345.678-90".into());
    record
        .input
        .fields
        .insert(Field::EmployerNumber, "12.345.678".into());
    record
        .input
        .fields
        .insert(Field::EstablishmentNumber, "12.345.678/0001-90".into());
    let change = WorkerEdit {
        relationship_id: Some(record.id),
        company_id: record.company_id,
        input: record.input.clone(),
    };
    let (status, saved) = submit(&router, "POST", &format!("{ROOT}/workers"), None, &change).await;
    assert_eq!(status, 200);
    let saved: WorkerRecord = serde_json::from_value(saved).unwrap();
    assert_eq!(saved.person.id, record.person.id);
    assert_eq!(saved.person.cpf, canonical_cpf);
    let (status, matches) = submit(
        &router,
        "POST",
        &format!("{ROOT}/workers/search"),
        None,
        &json!({"text":"012.345"}),
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(matches.as_array().unwrap().len(), 2);
    let (status, matches) = submit(
        &router,
        "POST",
        &format!("{ROOT}/workers/search"),
        None,
        &json!({"text":"./-"}),
    )
    .await;
    assert_eq!(status, 200);
    assert!(matches.as_array().unwrap().is_empty());
    assert_eq!(commit(&router, &stale, Some(&cookie)).await.0, 409);
    let (conflicting, _) = upload(&router, Some(&cookie)).await;
    assert_eq!(
        conflicting.review.rows[0].disposition,
        Disposition::Conflicting
    );
    let resolved = edit(&router, &conflicting, &cookie, |edit| {
        edit.rows[0].1.replace_confirmed = true;
    })
    .await;
    assert!(resolved.review.ready);
    assert_eq!(commit(&router, &resolved, Some(&cookie)).await.0, 200);

    let other = CompanyEdit {
        id: None,
        legal_name: "Outra Empresa".into(),
        employer: Some(Registration {
            kind: "1".into(),
            number: "87654321".into(),
        }),
        establishment: None,
    };
    let (status, other) = submit(&router, "POST", &format!("{ROOT}/companies"), None, &other).await;
    assert_eq!(status, 200, "{other}");
    let other: Company = serde_json::from_value(other).unwrap();
    let (for_other, _) = upload(&router, Some(&cookie)).await;
    let same_matricula = edit(&router, &for_other, &cookie, |edit| {
        edit.company_id = None;
        edit.rows[0]
            .1
            .fields
            .insert(Field::EmployerNumber, "87654321".into());
        edit.rows[0]
            .1
            .fields
            .insert(Field::EstablishmentNumber, "87654321000100".into());
    })
    .await;
    assert!(same_matricula.review.ready);
    assert_eq!(commit(&router, &same_matricula, Some(&cookie)).await.0, 200);
    assert_eq!(sizes(&pool).await, (2, 1, 3, 4));
    let (status, result) = submit(
        &router,
        "POST",
        &format!("{ROOT}/workers/search"),
        None,
        &json!({"text":"001","company_id":other.id}),
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(result.as_array().unwrap().len(), 1);

    sqlx::raw_sql("CREATE FUNCTION esocial.reject_test() RETURNS trigger LANGUAGE plpgsql AS $$
        BEGIN IF NEW.matricula='FAIL-ROLLBACK' THEN RAISE EXCEPTION 'synthetic trigger'; END IF; RETURN NEW; END $$;
        CREATE TRIGGER reject_test BEFORE INSERT ON esocial.employment_relationships
        FOR EACH ROW EXECUTE FUNCTION esocial.reject_test();").execute(&owner).await.unwrap();
    let (rollback, _) = upload(&router, Some(&cookie)).await;
    let rollback = edit(&router, &rollback, &cookie, |edit| {
        edit.company_id = None;
        edit.legal_name = "Empresa descartada".into();
        edit.rows[0]
            .1
            .fields
            .insert(Field::EmployerNumber, "22334455".into());
        edit.rows[0]
            .1
            .fields
            .insert(Field::EstablishmentNumber, "22334455000100".into());
        edit.rows[0]
            .1
            .fields
            .insert(Field::Matricula, "FAIL-ROLLBACK".into());
    })
    .await;
    assert!(rollback.review.ready);
    let before = sizes(&pool).await;
    let audit_count: i64 = sqlx::query_scalar("SELECT count(*) FROM esocial.registry_imports")
        .fetch_one(&owner)
        .await
        .unwrap();
    assert_eq!(commit(&router, &rollback, Some(&cookie)).await.0, 500);
    assert_eq!(sizes(&pool).await, before);
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM esocial.registry_imports")
            .fetch_one(&owner)
            .await
            .unwrap(),
        audit_count
    );
    company_registration_formats(&router, &pool, other.id).await;
    registers_people_and_independent_unidentified_links(&router, &pool, &cookie).await;
}

async fn company_registration_formats(router: &Router, pool: &PgPool, other_id: i64) {
    let route = format!("{ROOT}/companies");
    let site = |number: &str| Establishment {
        registration: Registration {
            kind: "1".into(),
            number: number.into(),
        },
        label: None,
    };
    let employer = |number: &str| {
        Some(Registration {
            kind: "1".into(),
            number: number.into(),
        })
    };
    let before = sizes(pool).await.0;
    let numeric_duplicate = CompanyEdit {
        legal_name: "Duplicada".into(),
        employer: employer("87.654.321"),
        establishment: Some(site("87.654.321/0001-00")),
        ..CompanyEdit::default()
    };
    assert_eq!(
        submit(router, "POST", &route, None, &numeric_duplicate)
            .await
            .0,
        409
    );

    let alpha = CompanyEdit {
        legal_name: "Empresa Alfanumérica".into(),
        employer: employer("00.a1b.2c3"),
        establishment: Some(site("00.a1b.2c3/d4e5-98")),
        ..CompanyEdit::default()
    };
    let mut canonical = alpha.clone();
    canonical.employer = employer("00A1B2C3");
    canonical.establishment = Some(site("00A1B2C3D4E598"));
    let (one, two) = tokio::join!(
        submit(router, "POST", &route, None, &alpha),
        submit(router, "POST", &route, None, &canonical),
    );
    let (saved, duplicate) = if one.0 == 200 { (one, two) } else { (two, one) };
    assert_eq!(saved.0, 200, "{}", saved.1);
    assert_eq!(duplicate.0, 409);
    let saved: Company = serde_json::from_value(saved.1).unwrap();
    assert_eq!(saved.employer, canonical.employer);
    assert_eq!(
        saved.establishments[0].registration.number,
        "00A1B2C3D4E598"
    );

    canonical.id = Some(saved.id);
    let (status, edited) = submit(router, "POST", &route, None, &canonical).await;
    assert_eq!(status, 200);
    assert_eq!(edited["establishments"].as_array().unwrap().len(), 1);

    canonical.id = Some(other_id);
    canonical.employer = None;
    assert_eq!(
        submit(router, "POST", &route, None, &canonical).await.0,
        409
    );
    canonical.establishment = Some(site("00a1b2c3d4e5A8"));
    assert_eq!(
        submit(router, "POST", &route, None, &canonical).await.0,
        422
    );
    canonical.establishment = Some(site("00a1b2c3d4e5987"));
    assert_eq!(
        submit(router, "POST", &route, None, &canonical).await.0,
        422
    );
    assert_eq!(sizes(pool).await.0, before + 1);
}

async fn registers_people_and_independent_unidentified_links(
    router: &Router,
    pool: &PgPool,
    cookie: &str,
) {
    let people = format!("{ROOT}/people");
    let (status, person) = submit(
        router,
        "POST",
        &people,
        None,
        &json!({"cpf":"001.234.567-89"}),
    )
    .await;
    assert_eq!(status, 200, "{person}");
    assert_eq!(person["cpf"], "00123456789");
    assert_eq!(
        submit(router, "POST", &people, None, &json!({"cpf":"00123456789"}))
            .await
            .0,
        409
    );
    let (status, standalone) = submit(
        router,
        "POST",
        &format!("{people}/search"),
        None,
        &json!({"text":"001.234.567-89"}),
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(standalone.as_array().unwrap().len(), 1);

    let company_id: i64 = sqlx::query_scalar(
        "SELECT company_id FROM core.company_identifiers WHERE number='12345678'",
    )
    .fetch_one(pool)
    .await
    .unwrap();
    let make_worker = |admission| {
        json!({"company_id":company_id,"input":{
            "fields":{"cpf":"00123456789","employer_kind":"1","employer_number":"12345678","admission":admission},
            "status":null,"replace_confirmed":false
        }})
    };
    let worker_route = format!("{ROOT}/workers");
    let (first, a) = submit(
        router,
        "POST",
        &worker_route,
        None,
        &make_worker("2026-01-01"),
    )
    .await;
    let (second, b) = submit(
        router,
        "POST",
        &worker_route,
        None,
        &make_worker("2026-02-01"),
    )
    .await;
    assert_eq!((first, second), (StatusCode::OK, StatusCode::OK), "{a} {b}");
    assert_eq!(a["person"]["id"], b["person"]["id"]);
    assert_ne!(a["id"], b["id"]);
    assert!(a["input"]["fields"].get("matricula").is_none());
    assert!(b["input"]["fields"].get("matricula").is_none());
    let mut resolve = make_worker("2026-01-01");
    resolve["relationship_id"] = a["id"].clone();
    resolve["input"]["fields"]["matricula"] = json!("MANUAL-01");
    assert_eq!(
        submit(router, "POST", &worker_route, None, &resolve)
            .await
            .0,
        200
    );
    let records: Vec<Option<String>> = sqlx::query_scalar(
        "SELECT matricula FROM esocial.employment_relationships WHERE person_id=$1 ORDER BY id",
    )
    .bind(person["id"].as_i64().unwrap())
    .fetch_all(pool)
    .await
    .unwrap();
    assert_eq!(records, vec![Some("MANUAL-01".into()), None]);

    let workbook = unidentified_workbook("00000000012");
    for expected_new in [2, 0] {
        let pending = preview_workbook(router, cookie, &workbook).await;
        assert!(pending.review.ready, "{:?}", pending.review.problems);
        assert_eq!(pending.review.counts.new, expected_new);
        assert_eq!(commit(router, &pending, Some(cookie)).await.0, 200);
    }
    let records: Vec<(Option<String>, i32)> = sqlx::query_as(
        "SELECT r.matricula,s.workbook_row FROM esocial.employment_relationships r
         JOIN esocial.employment_relationship_workbook_rows s ON s.relationship_id=r.id
         JOIN core.people p ON p.id=r.person_id WHERE p.cpf='00000000012' ORDER BY r.id",
    )
    .fetch_all(pool)
    .await
    .unwrap();
    assert_eq!(records, vec![(None, 3), (None, 4)]);

    let reviewed_workbook = unidentified_workbook("00123456789");
    let pending = preview_workbook(router, cookie, &reviewed_workbook).await;
    let assigned = edit(router, &pending, cookie, |edit| {
        edit.rows[0]
            .1
            .fields
            .insert(Field::Matricula, "MANUAL-01".into());
        edit.rows[0].1.replace_confirmed = true;
        edit.rows[1]
            .1
            .fields
            .insert(Field::Matricula, "NEW-01".into());
    })
    .await;
    assert!(assigned.review.ready, "{:?}", assigned.review.problems);
    assert_eq!(assigned.review.counts.new, 1);
    assert_eq!(commit(router, &assigned, Some(cookie)).await.0, 200);
    let replay = preview_workbook(router, cookie, &reviewed_workbook).await;
    assert!(replay.review.ready, "{:?}", replay.review.problems);
    assert_eq!(replay.review.counts.new, 0);
    assert_eq!(commit(router, &replay, Some(cookie)).await.0, 200);
    let records: Vec<(i64, Option<String>, Option<i32>)> = sqlx::query_as(
        "SELECT r.id,r.matricula,s.workbook_row FROM esocial.employment_relationships r
         LEFT JOIN esocial.employment_relationship_workbook_rows s ON s.relationship_id=r.id
         WHERE r.person_id=$1 ORDER BY r.id",
    )
    .bind(person["id"].as_i64().unwrap())
    .fetch_all(pool)
    .await
    .unwrap();
    assert_eq!(records.len(), 3);
    assert_eq!(
        records[0],
        (a["id"].as_i64().unwrap(), Some("MANUAL-01".into()), Some(3))
    );
    assert_eq!(records[1], (b["id"].as_i64().unwrap(), None, None));
    assert_eq!(
        (&records[2].1, records[2].2),
        (&Some("NEW-01".into()), Some(4))
    );

    let pending = preview_workbook(router, cookie, &reviewed_workbook).await;
    let conflicting = edit(router, &pending, cookie, |edit| {
        edit.rows[0]
            .1
            .fields
            .insert(Field::Matricula, "DIFFERENT".into());
    })
    .await;
    assert!(!conflicting.review.ready);
    assert_eq!(conflicting.review.counts.conflicting, 1);
}

async fn preview_workbook(router: &Router, cookie: &str, workbook: &[u8]) -> PendingReview {
    let (status, view, _) = send(
        router,
        "POST",
        PREVIEWS,
        Some(cookie),
        "multipart/form-data; boundary=registry-test",
        form("file", workbook),
    )
    .await;
    assert_eq!(status, 200, "{view}");
    serde_json::from_value(view).unwrap()
}

fn unidentified_workbook(cpf: &str) -> Vec<u8> {
    use std::io::{Cursor, Read, Write};
    let mut original = zip::ZipArchive::new(Cursor::new(XLSX)).unwrap();
    let mut output = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for index in 0..original.len() {
        let mut item = original.by_index(index).unwrap();
        output
            .start_file(item.name(), zip::write::SimpleFileOptions::default())
            .unwrap();
        let mut bytes = Vec::new();
        item.read_to_end(&mut bytes).unwrap();
        if item.name() == "xl/worksheets/sheet1.xml" {
            let xml = String::from_utf8(bytes)
                .unwrap()
                .replace("01234567890", cpf);
            let xml = xml.replace(r#"<c r="C3" t="inlineStr"><is><t>001</t></is></c>"#, "");
            let (_, original_row) = xml.split_once(r#"<row r="3">"#).unwrap();
            let (original_row, _) = original_row.split_once("</row>").unwrap();
            let mut next = original_row.to_owned();
            for column in 'A'..='K' {
                next = next.replace(&format!("r=\"{column}3\""), &format!("r=\"{column}4\""));
            }
            next = next.replace("01-02-2026", "01-03-2026");
            let edited = xml.replace(
                "</sheetData>",
                &format!("<row r=\"4\">{next}</row></sheetData>"),
            );
            bytes = edited.into_bytes();
        }
        output.write_all(&bytes).unwrap();
    }
    output.finish().unwrap().into_inner()
}
