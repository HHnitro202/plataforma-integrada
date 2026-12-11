#![cfg(feature = "ssr")]

#[allow(dead_code)]
#[path = "support/identity.rs"]
mod identity;

use axum::{
    body::{to_bytes, Body},
    http::{header, Method, Request, StatusCode},
    Router,
};
use platform_web::ingest_jobs::{self, Config};
use serde_json::{json, Value};
use sqlx::{postgres::PgConnectOptions, PgPool};
use std::io::{Cursor, Write};
use tower::ServiceExt;

const PERIODS: &str = "/api/esocial/medias/periodos";
const POLICY: &str = "revisao_documental_v1";

async fn connect(var: &str) -> PgPool {
    let options: PgConnectOptions = std::env::var(var).unwrap().parse().unwrap();
    assert_eq!(options.get_database(), Some("payroll_e2_test"));
    sqlx::postgres::PgPoolOptions::new()
        .connect_with(options)
        .await
        .unwrap()
}

async fn get(app: &Router, path: &str, cookie: Option<&str>) -> (StatusCode, Option<Value>) {
    let mut req = Request::builder()
        .uri(path)
        .header("host", "localhost")
        .header("x-esocial-request", "1");
    if let Some(cookie) = cookie {
        req = req.header(header::COOKIE, cookie);
    }
    let response = app
        .clone()
        .oneshot(req.body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    let status = response.status();
    (
        status,
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).ok(),
    )
}

fn path(company: i64, link: i64, reference: &str, first: &str, last: &str) -> String {
    format!("{PERIODS}?empresa={company}&vinculo={link}&referencia={reference}&inicio_calculo={first}&fim_calculo={last}&politica={POLICY}")
}

async fn upload(app: &Router, docs: &[String]) -> StatusCode {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (index, xml) in docs.iter().enumerate() {
        zip.start_file(
            format!("evento-{index}.xml"),
            zip::write::SimpleFileOptions::default(),
        )
        .unwrap();
        zip.write_all(xml.as_bytes()).unwrap();
    }
    let mut body = b"--synthetic\r\nContent-Disposition: form-data; name=\"file\"; filename=\"sintetico.zip\"\r\n\r\n".to_vec();
    body.extend(zip.finish().unwrap().into_inner());
    body.extend(b"\r\n--synthetic--\r\n");
    app.clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/esocial/import-jobs/upload")
                .header("host", "localhost")
                .header("x-esocial-request", "1")
                .header(
                    header::CONTENT_TYPE,
                    "multipart/form-data; boundary=synthetic",
                )
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .unwrap()
        .status()
}

fn event(tag: &str, id: &str, identification: &str, data: &str) -> String {
    format!(
        r#"<eSocial><retornoProcessamentoDownload><evento><eSocial xmlns="urn:ficticio:e2">
        <{tag} Id="{id}"><ideEvento><tpAmb>1</tpAmb>{identification}</ideEvento>
          <ideEmpregador><tpInsc>1</tpInsc><nrInsc>00000000</nrInsc></ideEmpregador>{data}
        </{tag}>
      </eSocial></evento><recibo><eSocial><retornoEvento Id="{id}">
        <processamento><cdResposta>201</cdResposta></processamento><recibo><nrRecibo>REC-{id}</nrRecibo></recibo>
      </retornoEvento></eSocial></recibo></retornoProcessamentoDownload></eSocial>"#
    )
}

fn absence(id: &str, data: &str) -> String {
    event("evtAfastTemp", id, "<indRetif>1</indRetif>", &format!(
        "<ideVinculo><cpfTrab>00000000000</cpfTrab><matricula>9001</matricula></ideVinculo><infoAfastamento>{data}</infoAfastamento>"
    ))
}

fn remuneration(month: &str, link: &str, amount: &str, previous: Option<&str>) -> String {
    let correction = previous.map_or_else(
        || "<indRetif>1</indRetif>".to_owned(),
        |receipt| format!("<indRetif>2</indRetif><nrRecibo>{receipt}</nrRecibo>"),
    );
    event(
        "evtRemun",
        &format!("FOLHA-{month}"),
        &format!("{correction}<indApuracao>1</indApuracao><perApur>{month}</perApur>"),
        &format!(
            "<ideTrabalhador><cpfTrab>00000000000</cpfTrab></ideTrabalhador>
        <dmDev><ideDmDev>DP</ideDmDev><codCateg>101</codCateg><infoPerApur><ideEstabLot>
        <remunPerApur><matricula>{link}</matricula><itensRemun><codRubr>42</codRubr>
        <ideTabRubr>TAB</ideTabRubr><qtdRubr>1.00</qtdRubr><vrRubr>{amount}</vrRubr>
        </itensRemun></remunPerApur></ideEstabLot></infoPerApur></dmDev>"
        ),
    )
}

async fn seed(owner: &PgPool) {
    sqlx::raw_sql(
        "INSERT INTO core.companies(legal_name) VALUES ('Horizonte Fictício'),('Outra empresa fictícia');
         INSERT INTO core.company_identifiers(kind,number,company_id) VALUES ('1','00000000',1),('1','00000001',2);
         INSERT INTO core.people(cpf,name) VALUES ('00000000000','Pessoa fictícia');
         INSERT INTO esocial.employment_relationships(company_id,person_id,matricula,admission,termination)
         VALUES (1,1,'9001','2024-04-20',NULL),(1,1,'9002','2025-05-20','2025-07-20'),
                (2,1,'9001','2024-04-20',NULL);",
    ).execute(owner).await.unwrap();
    identity::seed(owner, false).await;
    identity::approve_synthetic_sources(owner).await;
}

#[tokio::test]
#[ignore = "requires the migrated disposable payroll_e2_test database and private managed storage"]
async fn periods_use_reconciled_sources_and_isolate_employment_and_company() {
    let owner = connect("E2_TEST_OWNER").await;
    let web = connect("E2_TEST_WEB").await;
    let worker = connect("E2_TEST_WORKER").await;
    let storage = std::env::var("ESOCIAL_STORAGE_DIR").unwrap();
    assert!(std::path::Path::new(&storage).starts_with("/tmp/fix002-e2/"));
    seed(&owner).await;
    let config = Config::from_env(None).unwrap();
    let app = identity::secured(
        Router::new()
            .merge(ingest_jobs::routes(web.clone(), Some(config.clone())))
            .merge(platform_web::absence_http::routes(web.clone()))
            .merge(platform_web::payroll_averages_http::routes(web.clone())),
        web,
    );

    let review_path = path(1, 1, "2025-05-05", "2025-04-20", "2025-08-31");
    assert_eq!(
        upload(
            &app,
            &[
                absence(
                    "FERIAS-FIM",
                    "<fimAfastamento><dtTermAfast>2025-06-03</dtTermAfast></fimAfastamento>"
                ),
                remuneration("2025-06", "9001", "0.00", None)
            ]
        )
        .await,
        202
    );
    ingest_jobs::run(worker.clone(), config.clone(), true)
        .await
        .unwrap();
    let early = get(&app, &review_path, None).await.1.unwrap();
    assert!(early["sugestao_ferias"]["periodo_gozo"].is_null());
    assert_eq!(
        early["competencias"][2]["elegibilidade_preliminar"],
        "em_revisao"
    );

    assert_eq!(upload(&app, &[
        absence("FERIAS-INICIO", "<iniAfastamento><dtIniAfast>2025-05-05</dtIniAfast><codMotAfast>15</codMotAfast>
           <perAquis><dtInicio>2024-04-20</dtInicio></perAquis></iniAfastamento>"),
        remuneration("2025-05", "9001", "17.29", None),
        remuneration("2025-07", "9002", "10.00", None),
        remuneration("2025-08", "9001", "42.00", Some("REC-AUSENTE")),
    ]).await, 202);
    ingest_jobs::run(worker, config, true).await.unwrap();
    let (status, review) = get(&app, &review_path, None).await;
    assert_eq!(status, 200);
    let review = review.unwrap();
    assert_main_scenario(&app, &review).await;
    assert_access_and_limits(&owner, &app, &review_path).await;
}

async fn assert_main_scenario(app: &Router, review: &Value) {
    assert_eq!(review["politica"], POLICY);
    assert_eq!(review["periodo_calculo"]["inicio"], "2025-04-20");
    let suggestion = &review["sugestao_ferias"];
    assert_eq!(
        suggestion["periodo_aquisitivo"],
        json!({"inicio":"2024-04-20","fim":"2025-04-19","origem_fim":"sugerido_um_ano"})
    );
    assert_eq!(suggestion["periodo_gozo"]["inicio"], "2025-05-05");
    assert_eq!(suggestion["periodo_gozo"]["fim"], "2025-06-03");
    assert_ne!(
        suggestion["periodo_gozo"]["documento_inicio"],
        suggestion["periodo_gozo"]["documento_fim"]
    );
    let months = review["competencias"].as_array().unwrap();
    for (index, days) in [(1, 27), (2, 3)] {
        let expected = get(
            app,
            &format!(
                "/api/esocial/afastamentos/evidencia?empresa=1&vinculo=1&competencia={}",
                months[index]["competencia"].as_str().unwrap()
            ),
            None,
        )
        .await
        .1
        .unwrap();
        assert_eq!(months[index]["dias_de_ferias_documentadas"], days);
        assert_eq!(months[index]["remuneracao"], expected["remuneracao"]);
        assert_eq!(months[index]["elegibilidade_preliminar"], "candidata");
        assert_eq!(
            expected["afastamentos"][0]["documento_inicio"],
            suggestion["periodo_gozo"]["documento_inicio"]
        );
        assert_ne!(
            expected["afastamentos"][0]["importacao_inicio"],
            expected["afastamentos"][0]["importacao_termino"]
        );
    }
    assert_eq!(
        months
            .iter()
            .map(|m| m["remuneracao"].as_str().unwrap())
            .collect::<Vec<_>>(),
        [
            "sem_informacao_da_competencia",
            "remuneracao_existente",
            "valor_zero_explicito",
            "sem_remuneracao_publicada_do_vinculo",
            "evidencia_insuficiente_ou_conflitante"
        ]
    );
    let only_july = path(1, 1, "2025-05-05", "2025-07-01", "2025-07-31");
    let independent_reference = get(app, &only_july, None).await.1.unwrap();
    assert_eq!(
        independent_reference["competencias"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        independent_reference["sugestao_ferias"],
        review["sugestao_ferias"]
    );
}

async fn assert_access_and_limits(owner: &PgPool, app: &Router, period: &str) {
    let other_link = path(1, 2, "2025-05-05", "2025-05-01", "2025-05-31");
    let other = get(app, &other_link, None).await.1.unwrap();
    assert!(other["sugestao_ferias"]["periodo_gozo"].is_null());
    assert_eq!(other["competencias"][0]["dias_fora_da_vigencia"], 19);
    assert_eq!(other["competencias"][0]["dias_na_vigencia_cadastrada"], 12);
    assert_eq!(other["competencias"][0]["dias_de_ferias_documentadas"], 0);
    sqlx::raw_sql(
        "DELETE FROM auth.global_roles; DELETE FROM auth.company_roles WHERE company_id=2;
                   UPDATE auth.company_roles SET role='viewer' WHERE company_id=1",
    )
    .execute(owner)
    .await
    .unwrap();
    assert_eq!(get(app, period, None).await.0, 200);
    assert_eq!(
        get(app, &period.replace("vinculo=1", "vinculo=3"), None)
            .await
            .0,
        403
    );
    assert_eq!(
        get(
            app,
            &period.replace("empresa=1&vinculo=1", "empresa=2&vinculo=3"),
            None
        )
        .await
        .0,
        403
    );
    assert_eq!(get(app, period, Some("invalid=1")).await.0, 401);
    let (_, max) = get(
        app,
        &path(1, 1, "2025-05-05", "2020-01-01", "2024-12-01"),
        None,
    )
    .await;
    assert_eq!(max.unwrap()["competencias"].as_array().unwrap().len(), 60);
    assert_eq!(
        get(
            app,
            &path(1, 1, "2025-05-05", "2020-01-01", "2025-01-01"),
            None
        )
        .await
        .0,
        400
    );
    assert_eq!(
        get(app, &period.replace(POLICY, "excluir_ferias"), None)
            .await
            .0,
        400
    );
}
