#![cfg(feature = "ssr")]

#[path = "support/identity.rs"]
#[allow(dead_code)]
mod identity;

use axum::{
    body::{to_bytes, Body},
    http::{Request, StatusCode},
    Router,
};
use calamine::{open_workbook_from_rs, DataType, Reader, Xlsx};
use module_esocial::{consultation::*, model::Decimal, registry::Status};
use serde_json::{json, Value};
use sqlx::{
    postgres::{PgConnectOptions, PgPoolOptions},
    PgConnection, PgPool,
};
use std::str::FromStr;
use tower::ServiceExt;

const PATH: &str = "/api/esocial/consulta";
const CPF: &str = "01234567890";

async fn connect(var: &str) -> PgPool {
    let options = PgConnectOptions::from_str(&std::env::var(var).unwrap()).unwrap();
    assert!(options
        .get_database()
        .unwrap()
        .starts_with("consultation_test"));
    PgPoolOptions::new().connect_with(options).await.unwrap()
}

async fn call(app: &Router, path: &str, data: Value) -> (StatusCode, Value) {
    let response = app
        .clone()
        .oneshot(
            Request::post(path)
                .header("host", "localhost")
                .header("x-esocial-request", "1")
                .header("content-type", "application/json")
                .body(Body::from(data.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.headers()["cache-control"], "no-store");
    let status = response.status();
    let body = to_bytes(response.into_body(), 2_000_000).await.unwrap();
    (status, serde_json::from_slice(&body).unwrap())
}

async fn report(app: &Router, query: &Query) -> Report {
    let (status, body) = call(app, PATH, serde_json::to_value(query).unwrap()).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    serde_json::from_value(body).unwrap()
}

async fn event(
    conn: &mut PgConnection,
    source: char,
    root: &str,
    cpf: &str,
    period: &str,
    state: &str,
) -> String {
    let hash: String = source.to_string().repeat(64);
    sqlx::query("INSERT INTO esocial.imported_event_documents VALUES ($1,'{}')")
        .bind(&hash)
        .execute(&mut *conn)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO esocial.remuneration_events
        (xml_hash,employer_kind,employer_number,environment,competence,assessment,cpf,kind,header)
        VALUES ($1,'1',$2,'1',$3,'1',$4,'remuneration',jsonb_build_object('event_id',$1::text))",
    )
    .bind(&hash)
    .bind(root)
    .bind(period)
    .bind(cpf)
    .execute(&mut *conn)
    .await
    .unwrap();
    sqlx::query("INSERT INTO esocial.remuneration_decisions(xml_hash,state) VALUES ($1,$2)")
        .bind(&hash)
        .bind(state)
        .execute(&mut *conn)
        .await
        .unwrap();
    hash
}

async fn line(
    conn: &mut PgConnection,
    hash: &str,
    ordinal: i32,
    mat: &str,
    period: &str,
    value: &str,
    qty: Option<&str>,
) {
    sqlx::query(
        "INSERT INTO esocial.remuneration_items
        (xml_hash,ordinal,period_kind,period,matricula,code,rubric_table,amount,quantity,natures)
        VALUES ($1,$2,'monthly',$3,$4,'X','TAB',$5::text::numeric,$6::text::numeric,'[]')",
    )
    .bind(hash)
    .bind(ordinal)
    .bind(period)
    .bind(mat)
    .bind(value)
    .bind(qty)
    .execute(conn)
    .await
    .unwrap();
}

#[tokio::test]
#[ignore = "Requires an isolated, empty migrated consultation_test PostgreSQL database"]
async fn reports_use_published_company_data_without_source_files() {
    let owner = connect("CONSULTATION_TEST_OWNER").await;
    let runtime = connect("CONSULTATION_TEST_URL").await;
    let mut conn = owner.acquire().await.unwrap();
    sqlx::raw_sql("
        INSERT INTO core.companies(legal_name) VALUES ('Empresa fictícia A'),('Empresa fictícia B');
        INSERT INTO core.company_identifiers(kind,number,company_id) VALUES ('1','00A1B2C3',1),('1','00A1B2C4',2);
        INSERT INTO core.people(cpf,name) VALUES ('01234567890','Pessoa fictícia'),('00000000002','Sem importação'),('00000000003','Com zero');
        INSERT INTO esocial.employment_relationships(company_id,person_id,matricula,admission,termination)
          VALUES (1,1,'001-A','2020-01-01','2025-07-01'),(1,1,'002','2025-08-01',NULL),
                 (1,2,'003',NULL,NULL),(1,3,'004',NULL,NULL);
        INSERT INTO esocial.employment_status_history(relationship_id,status,source) VALUES (1,'terminated','manual'),(2,'active','manual');
        INSERT INTO esocial.overtime_reporting_rules VALUES
          (1,'X','TAB','2024-01','Rubrica fictícia',true,true),
          (1,'X','TAB','2025-08','Rubrica fictícia',true,false),
          (2,'X','TAB','2024-01','Outra classificação',true,true);
    ").execute(&mut *conn).await.unwrap();
    let first = event(&mut conn, 'a', "00A1B2C3", CPF, "2025-06", "effective").await;
    line(
        &mut conn,
        &first,
        1,
        "001-A",
        "2025-06",
        "10.12",
        Some("2.25"),
    )
    .await;
    line(&mut conn, &first, 2, "001-A", "2025-06", "0.01", None).await;
    let later = event(&mut conn, 'b', "00A1B2C3", CPF, "2025-08", "effective").await;
    line(&mut conn, &later, 1, "002", "2025-08", "20.31", Some("3.5")).await;
    for (tag, root, cpf, state, number) in [
        ('c', "00A1B2C3", CPF, "superseded", "999"),
        ('d', "00A1B2C4", CPF, "effective", "55"),
        ('e', "00A1B2C3", "00000000003", "effective", "0"),
        ('f', "00A1B2C3", "00000000009", "effective", "0"),
        ('1', "00A1B2C3", CPF, "pending", "999"),
    ] {
        let hash = event(&mut conn, tag, root, cpf, "2025-06", state).await;
        line(
            &mut conn,
            &hash,
            1,
            if tag == 'e' { "004" } else { "001-A" },
            "2025-06",
            number,
            Some("0"),
        )
        .await;
    }

    identity::seed(&owner, false).await;
    let app = identity::secured(
        platform_web::consultation_http::routes(runtime.clone()),
        runtime.clone(),
    );
    let (status, periods) = call(
        &app,
        &format!("{PATH}/competencias"),
        json!({"company_id":1}),
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(periods, json!(["2025-06", "2025-08"]));
    let mut query = Query {
        company_id: 1,
        first: "2025-06".into(),
        last: "2025-08".into(),
        coverage: CoverageFilter::All,
        rate: Some(Decimal::new(45, 3)),
        ..Query::default()
    };
    let result = report(&app, &query).await;
    assert_eq!(result.periods, ["2025-06", "2025-07", "2025-08"]);
    assert_eq!(result.company_periods, ["2025-06", "2025-08"]);
    assert_eq!(result.monthly_divisor, 3);
    let totals = result.totals.unwrap();
    assert_eq!(totals.value, Decimal::new(3044, 2));
    assert_eq!(totals.hours, Decimal::new(225, 2));
    assert!(totals.incomplete_hours);
    assert_eq!(result.rubric_totals[&0], totals);
    assert_eq!(
        result.percentage.unwrap().additional,
        Decimal::new(136980, 5)
    );
    assert_eq!(
        result.monthly_totals[0].figures.as_ref().unwrap().value,
        Decimal::new(1013, 2)
    );
    assert!(result.monthly_totals[1].figures.is_none());
    assert!(result.pending_company);
    assert!(result
        .workers
        .iter()
        .any(|worker| worker.unresolved_identity));
    assert!(result.workers.iter().any(|worker| worker.totals.is_none()));
    assert!(result.columns[0].mixed);

    let export = |origin: Option<&str>, query: &Query| {
        let mut request = Request::post(format!("{PATH}/exportar/xlsx"))
            .header("host", "localhost")
            .header("x-esocial-request", "1")
            .header("content-type", "application/json");
        if let Some(origin) = origin {
            request = request
                .header("origin", origin)
                .header("sec-fetch-site", "cross-site");
        }
        request
            .body(Body::from(serde_json::to_vec(query).unwrap()))
            .unwrap()
    };
    let mut pagination = query.clone();
    pagination.page = 200;
    pagination.worker = Some(WorkerKey {
        cpf: "invalid detail key".into(),
        contract: None,
    });
    let response = app
        .clone()
        .oneshot(export(None, &pagination))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()["cache-control"], "no-store");
    assert_eq!(
        response.headers()["content-type"],
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
    );
    assert_eq!(
        response.headers()["content-disposition"],
        "attachment; filename=\"horas-extras-empresa-1-2025-06-2025-08.xlsx\""
    );
    let bytes = to_bytes(response.into_body(), 2_000_000).await.unwrap();
    let mut book: Xlsx<_> = open_workbook_from_rs(std::io::Cursor::new(bytes)).unwrap();
    assert_eq!(book.sheet_names().len(), result.worker_count + 5);
    let totals = book.worksheet_range("Totais").unwrap();
    let last = totals.rows().last().unwrap();
    assert_eq!(last[6].as_f64(), Some(30.44));
    assert_eq!(last[7].as_f64(), Some(2.25));
    assert_eq!(last[8].as_f64(), Some(3.0));
    let blocked = app
        .clone()
        .oneshot(export(Some("https://example.invalid"), &query))
        .await
        .unwrap();
    assert_eq!(blocked.status(), StatusCode::FORBIDDEN);
    pagination.last = "2025-05".into();
    let invalid = app
        .clone()
        .oneshot(export(None, &pagination))
        .await
        .unwrap();
    assert_eq!(invalid.status(), StatusCode::BAD_REQUEST);

    query.cpf = "012.345.678-90".into();
    query.worker = Some(WorkerKey {
        cpf: CPF.into(),
        contract: None,
    });
    let detail = report(&app, &query).await.detail.unwrap();
    assert_eq!(detail.worker.matriculas, ["001-A", "002"]);
    assert_eq!(detail.lines.len(), 2);
    assert_eq!(detail.profile_months.len(), 3);
    assert!(detail.original_items.len() > detail.lines.len());
    assert!(detail.profile_months[1]
        .rubrics
        .iter()
        .all(|line| line.figures.is_none()));
    assert!(detail.lines[0].missing_quantity);
    assert_eq!(detail.lines[0].raw_quantity, Some(Decimal::new(225, 2)));
    assert_eq!(detail.sources.len(), 2);
    assert!(detail
        .sources
        .iter()
        .all(|source| source.import_id.is_none()));

    query.overrides = vec![Inclusion {
        rubric: RubricKey {
            code: "X".into(),
            table: Some("TAB".into()),
        },
        include_value: Some(false),
        count_hours: None,
    }];
    let changed = report(&app, &query).await.totals.unwrap();
    assert_eq!(changed.value, Decimal::ZERO);
    assert_eq!(changed.hours, Decimal::new(225, 2));

    query.group = GroupBy::Relationship;
    query.worker = Some(WorkerKey {
        cpf: CPF.into(),
        contract: Some(ContractKey::Registered(1)),
    });
    query.status = Some(Status::Terminated);
    assert_eq!(report(&app, &query).await.detail.unwrap().lines.len(), 1);
    query.company_id = 2;
    assert_eq!(
        call(&app, PATH, serde_json::to_value(&query).unwrap())
            .await
            .0,
        404
    );

    let mut import = owner.begin().await.unwrap();
    let during = event(&mut import, '2', "00A1B2C3", CPF, "2025-06", "effective").await;
    line(
        &mut import,
        &during,
        1,
        "001-A",
        "2025-06",
        "1.00",
        Some("1.00"),
    )
    .await;
    query.company_id = 1;
    query.overrides.clear();
    let before = report(&app, &query).await.totals.unwrap().value;
    import.commit().await.unwrap();
    assert_eq!(
        report(&app, &query).await.totals.unwrap().value,
        before + Decimal::ONE
    );
    let docs: i64 = sqlx::query_scalar("SELECT count(*) FROM esocial.imported_event_documents")
        .fetch_one(&runtime)
        .await
        .unwrap();
    assert_eq!(docs, 8);
}
