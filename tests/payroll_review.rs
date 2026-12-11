#![cfg(feature = "ssr")]

#[allow(dead_code)]
#[path = "support/identity.rs"]
mod identity;

use axum::{
    body::{to_bytes, Body},
    http::{header, Method, Request, StatusCode},
    Router,
};
use module_esocial::payroll_review::{
    Confirmation, Decision, Divisor, Draft, Purpose, Save, Window, POLICY,
};
use serde_json::{json, Value};
use sqlx::{postgres::PgConnectOptions, PgPool};
use tower::ServiceExt;
use uuid::Uuid;

const PREVIEW: &str = "/api/esocial/medias/conferir";
const SAVE: &str = "/api/esocial/medias/revisao";

async fn connect(var: &str) -> PgPool {
    let options: PgConnectOptions = std::env::var(var).unwrap().parse().unwrap();
    assert_eq!(options.get_database(), Some("payroll_e3_test"));
    sqlx::postgres::PgPoolOptions::new()
        .connect_with(options)
        .await
        .unwrap()
}

async fn request(
    app: &Router,
    path: &str,
    body: Option<Value>,
    cookie: Option<&str>,
) -> (StatusCode, Value) {
    let method = if body.is_some() {
        Method::POST
    } else {
        Method::GET
    };
    let mut request = Request::builder()
        .uri(path)
        .method(method)
        .header("host", "localhost")
        .header("x-esocial-request", "1")
        .header(header::CONTENT_TYPE, "application/json");
    if let Some(cookie) = cookie {
        request = request.header(header::COOKIE, cookie);
    }
    let response = app
        .clone()
        .oneshot(
            request
                .body(body.map_or(Body::empty(), |value| Body::from(value.to_string())))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    let status = response.status();
    let value =
        serde_json::from_slice(&to_bytes(response.into_body(), 3_000_000).await.unwrap()).unwrap();
    (status, value)
}

fn window() -> Window {
    Window {
        empresa: 1,
        finalidade: Purpose::ConferenciaFerias,
        referencia: "2025-05-05".into(),
        inicio_calculo: "2025-04-20".into(),
        fim_calculo: "2026-04-19".into(),
    }
}

async fn preview(app: &Router, window: Window, ids: &[(i64, Option<&Draft>)]) -> Value {
    let (status, payload) = request(
        app, PREVIEW, Some(json!({
            "janela":window,
            "vinculos":ids.iter().map(|(link, draft)| json!({"vinculo":link,"rascunho":draft})).collect::<Vec<_>>(),
        })),None,
    ).await;
    assert_eq!(status, 200, "{payload}");
    payload
}

async fn explicit_configuration(owner: &PgPool, app: &Router) {
    sqlx::query(r#"UPDATE esocial.company_catalogs SET "last"='2025-05' WHERE company_id=1"#)
        .execute(owner)
        .await
        .unwrap();
    let (status, report) = request(
        app,
        PREVIEW,
        Some(json!({
            "janela": window(), "vinculos": [{"vinculo":1}],
            "configuracao": {"catalog_id":1,"profile_id":1}
        })),
        None,
    )
    .await;
    assert_eq!(status, 200, "{report}");
    let months = &report["vinculos"][0]["calculo"]["competencias"];
    assert_eq!(months[2]["valor"], "100");
    assert_eq!(months[2]["horas"], "2");
    assert_eq!(report["configuracao_aplicada"][2]["perfil_id"], 1);
    assert_eq!(report["configuracao_aplicada"][2]["perfil_explicito"], true);

    let automatic = preview(app, window(), &[(1, None)]).await;
    let months = &automatic["vinculos"][0]["calculo"]["competencias"];
    assert_eq!(months[1]["valor"], "100");
    assert_eq!(months[2]["valor"], Value::Null);
    assert_eq!(months[2]["estado_valor"], "indisponivel");
    assert_eq!(months[2]["estado_horas"], "indisponivel");
    assert_eq!(
        automatic["configuracao_aplicada"][2]["catalogo_id"],
        Value::Null
    );
    let (status, _) = request(
        app,
        PREVIEW,
        Some(json!({
            "janela": window(), "vinculos": [{"vinculo":1}],
            "configuracao": {"catalog_id":1,"profile_id":999}
        })),
        None,
    )
    .await;
    assert_eq!(status, 400);
    sqlx::query(r#"UPDATE esocial.company_catalogs SET "last"=NULL WHERE company_id=1"#)
        .execute(owner)
        .await
        .unwrap();
}

async fn monthly_composition_matches_historical_link(app: &Router) {
    let configuration = json!({"catalog_id":1,"profile_id":1});
    let (status, review) = request(
        app,
        PREVIEW,
        Some(json!({
            "janela":window(), "configuracao":configuration, "vinculos":[{"vinculo":1}]
        })),
        None,
    )
    .await;
    assert_eq!(status, 200, "{review}");
    let (status, historical) = request(
        app,
        "/api/esocial/consulta",
        Some(json!({
            "company_id":1, "catalog_id":1, "profile_id":1,
            "first":"2025-04", "last":"2026-04", "group":"relationship",
            "matricula":"E3-A", "worker":{"cpf":"00000000001","contract":{"registered":1}}
        })),
        None,
    )
    .await;
    assert_eq!(status, 200, "{historical}");
    let months = review["vinculos"][0]["calculo"]["competencias"]
        .as_array()
        .unwrap();
    let lines = historical["detail"]["lines"].as_array().unwrap();
    assert_eq!(months.len(), 13);
    assert_eq!(lines.len(), 13);
    for (month, old) in months.iter().zip(lines) {
        let new = &month["rubricas"][0];
        assert_eq!(month["competencia"], old["period"]);
        assert_eq!(new["rubrica"], old["rubric"]);
        assert_eq!(new["valor_conhecido"], old["figures"]["value"]);
        assert_eq!(new["horas_conhecidas"], old["figures"]["hours"]);
        assert_eq!(new["vigencia"]["first"], "2024-01");
    }
}

fn choose(first: &[&str], method: Divisor) -> Draft {
    Draft {
        divisor: method,
        competencias: first
            .iter()
            .map(|month| (month.to_string(), Decision::Incluir))
            .collect(),
    }
}

async fn calculate(app: &Router) -> Draft {
    let response = preview(app, window(), &[(1, None), (2, None), (4, None)]).await;
    let link = &response["vinculos"][0];
    assert_eq!(link["periodos"]["aquisitivo"]["inicio"], "2024-04-20");
    assert_eq!(link["periodos"]["gozo"]["fim"], "2025-06-03");
    let initial = &link["calculo"];
    let months = initial["competencias"].as_array().unwrap();
    assert_eq!(months.len(), 13);
    assert_eq!(
        months
            .iter()
            .map(|m| m["dias_na_janela"].as_u64().unwrap())
            .sum::<u64>(),
        365
    );
    assert_eq!(months[1]["dias_ferias"], 27);
    assert_eq!(months[2]["dias_ferias"], 3);
    assert!(months.iter().all(|month| month["candidata"] == true));
    assert_eq!(initial["divisor"], "0");
    assert_eq!(initial["media_valor"], Value::Null);
    let labels = months
        .iter()
        .map(|month| month["competencia"].as_str().unwrap())
        .collect::<Vec<_>>();
    let mut draft = choose(&labels, Divisor::Elegiveis);
    let all = preview(app, window(), &[(1, Some(&draft))]).await;
    assert_eq!(all["vinculos"][0]["calculo"]["numerador_valor"], "1200");
    assert_eq!(all["vinculos"][0]["calculo"]["divisor"], "13");

    draft
        .competencias
        .insert("2026-04".into(), Decision::Excluir);
    let partner = choose(&["2025-05", "2025-06"], Divisor::Elegiveis);
    let pending = choose(&["2025-05"], Divisor::Elegiveis);
    let response = preview(
        app,
        window(),
        &[(1, Some(&draft)), (2, Some(&partner)), (4, Some(&pending))],
    )
    .await;
    let reduced = &response["vinculos"][0]["calculo"];
    assert_eq!(reduced["incluidas"], 12);
    assert_eq!(reduced["divisor"], "12");
    assert_eq!(reduced["numerador_valor"], "1100");
    assert_eq!(reduced["numerador_horas"], "22");
    assert_eq!(
        reduced["competencias"][4]["cobertura"],
        "valor_zero_explicito"
    );
    assert_eq!(reduced["competencias"][4]["ocorrencia"], "Sem ocorrência");
    assert_eq!(response["vinculos"][1]["calculo"]["divisor"], "2");
    assert_eq!(response["vinculos"][1]["calculo"]["media_valor"], "90");
    assert_eq!(
        response["vinculos"][2]["calculo"]["media_valor"],
        Value::Null
    );
    assert_eq!(
        response["vinculos"][2]["calculo"]["competencias"][1]["rubricas_pendentes"]
            .as_array()
            .unwrap()
            .len(),
        1
    );

    let mut edited = draft.clone();
    edited.divisor = Divisor::Ocorrencias;
    let occurrence = preview(app, window(), &[(1, Some(&edited))]).await;
    assert_eq!(occurrence["vinculos"][0]["calculo"]["divisor"], "11");
    assert_eq!(occurrence["vinculos"][0]["calculo"]["media_valor"], "100");
    edited.divisor = Divisor::Fixo(10u32.into());
    let fixed = preview(app, window(), &[(1, Some(&edited))]).await;
    assert_eq!(fixed["vinculos"][0]["calculo"]["divisor"], "10");
    assert_eq!(fixed["vinculos"][0]["calculo"]["media_valor"], "110");

    let missing = preview(
        app,
        Window {
            inicio_calculo: "2025-03-01".into(),
            fim_calculo: "2025-03-31".into(),
            ..window()
        },
        &[(1, Some(&choose(&["2025-03"], Divisor::Fixo(1u32.into()))))],
    )
    .await;
    assert_eq!(
        missing["vinculos"][0]["calculo"]["competencias"][0]["cobertura"],
        "sem_informacao_da_competencia"
    );
    assert_eq!(
        missing["vinculos"][0]["calculo"]["media_valor"],
        Value::Null
    );
    draft
}

async fn list_and_scope(app: &Router) {
    let url = "/api/esocial/medias/vinculos?empresa=1&pagina=";
    let (status, page1) = request(app, &format!("{url}0"), None, None).await;
    assert_eq!(status, 200);
    assert_eq!(page1["vinculos"].as_array().unwrap().len(), 25);
    assert_eq!(page1["mais"], true);
    let (_, page2) = request(app, &format!("{url}1"), None, None).await;
    let ids = [page1, page2]
        .into_iter()
        .flat_map(|page| page["vinculos"].as_array().unwrap().clone())
        .map(|row| row["vinculo"].as_i64().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(ids.len(), 38);
    let selection = ids.into_iter().map(|id| (id, None)).collect::<Vec<_>>();
    assert_eq!(
        preview(app, window(), &selection).await["vinculos"]
            .as_array()
            .unwrap()
            .len(),
        38
    );
    assert_eq!(
        preview(
            app,
            Window {
                empresa: 3,
                ..window()
            },
            &[]
        )
        .await["vinculos"],
        json!([])
    );
    let (status, _) = request(
        app,
        PREVIEW,
        Some(json!({"janela":window(),"vinculos":[{"vinculo":3}]})),
        None,
    )
    .await;
    assert_eq!(status, 403);
}

fn save_body(
    link: i64,
    version: i64,
    state: Draft,
    reason: &str,
    confirmation: Option<Confirmation>,
) -> Value {
    serde_json::to_value(Save {
        janela: window(),
        configuracao: Default::default(),
        confirmacao: confirmation,
        vinculo: link,
        versao: version,
        estado: state,
        justificativa: reason.into(),
    })
    .unwrap()
}

async fn confirmed_save(
    app: &Router,
    link: i64,
    version: i64,
    draft: Draft,
    reason: &str,
) -> Value {
    let preview = preview(app, window(), &[(link, Some(&draft))]).await;
    let confirmation =
        serde_json::from_value(preview["vinculos"][0]["confirmacao"].clone()).unwrap();
    save_body(link, version, draft, reason, Some(confirmation))
}

async fn race(owner: &PgPool, app: &Router, draft: Draft) {
    let mut alternate = draft.clone();
    alternate.divisor = Divisor::Fixo(12u32.into());
    let first_draft = confirmed_save(app, 1, 0, draft, "Conferência A").await;
    let second_draft = confirmed_save(app, 1, 0, alternate, "Conferência B").await;
    let (left, right) = tokio::join!(
        request(app, SAVE, Some(first_draft), None),
        request(app, SAVE, Some(second_draft), Some(identity::OTHER_COOKIE)),
    );
    let mut codes = [left.0, right.0];
    codes.sort_unstable();
    assert_eq!(codes, [200, 409]);
    let first = if left.0 == 200 { left.1 } else { right.1 };
    let response = preview(app, window(), &[(1, None), (2, None)]).await;
    assert_eq!(response["vinculos"][0]["revisao"], first);
    assert_eq!(response["vinculos"][1]["revisao"]["versao"], 0);
    let persisted: (String, Value, Value, Uuid) = sqlx::query_as(
        "SELECT policy,previous_state,next_state,author_id FROM esocial.payroll_average_revisions WHERE version=1",
    ).fetch_one(owner).await.unwrap();
    assert_eq!(persisted.0, POLICY);
    assert_eq!(persisted.1["competencias"], json!({}));
    assert_eq!(persisted.2, first["estado"]);
    assert_eq!(
        persisted.3,
        sqlx::query_scalar::<_, Uuid>("SELECT id FROM auth.users WHERE login='fictional.admin'")
            .fetch_one(owner)
            .await
            .unwrap()
    );
    let mut next: Draft = serde_json::from_value(first["estado"].clone()).unwrap();
    next.divisor = Divisor::Fixo(8u32.into());
    assert_eq!(
        request(
            app,
            SAVE,
            Some(confirmed_save(app, 1, 1, next.clone(), "Divisor revisado").await),
            None
        )
        .await
        .0,
        200
    );
    let (before, after): (Value, Value) = sqlx::query_as(
        "SELECT previous_state,next_state FROM esocial.payroll_average_revisions WHERE version=2",
    )
    .fetch_one(owner)
    .await
    .unwrap();
    assert_eq!(before, first["estado"]);
    assert_eq!(after, serde_json::to_value(next).unwrap());
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM audit.events WHERE action='payroll_average_review'"
        )
        .fetch_one(owner)
        .await
        .unwrap(),
        2
    );
}

async fn table_rules_and_batch_boundary(owner: &PgPool, app: &Router) {
    sqlx::raw_sql(r#"
        INSERT INTO core.rubric_definitions(catalog_id,code,"table",description,nature,"first","last",provenance)
        VALUES (1,'HX','OUTRA','Mesmo código em outra tabela','1003','2025-06','2025-06','Fixture E3.1'),
               (1,'HX','','Regra genérica','1003','2025-06','2025-06','Fixture E3.1');
        INSERT INTO esocial.calculation_profile_rules(profile_id,definition_id,include_value,count_hours)
        SELECT 1,id,"table"='', "table"='OUTRA'
        FROM core.rubric_definitions WHERE code='HX' AND "table" IN ('','OUTRA');
        INSERT INTO esocial.remuneration_items(xml_hash,ordinal,period_kind,period,matricula,code,rubric_table,amount,quantity,natures)
        VALUES (repeat('e',64),2,'monthly','2025-06','E3-B','HX','OUTRA',711.25,3.5,'["1003"]'),
               (repeat('e',64),3,'monthly','2025-06','E3-B','HX','TERCEIRA',20.25,4,'["1003"]');
        INSERT INTO core.people(cpf,name)
        SELECT lpad(n::text,11,'0'),'Pessoa de lote fictícia' FROM generate_series(38,70) n;
        INSERT INTO esocial.employment_relationships(company_id,person_id,matricula)
        SELECT 1,id,'LOTE-'||id FROM core.people WHERE id>=38;
    "#).execute(owner).await.unwrap();

    let report = preview(app, window(), &[(2, None)]).await;
    let rows = &report["vinculos"][0]["calculo"]["competencias"][2]["rubricas"];
    assert_eq!(rows[0]["rubrica"]["table"], "FOLHA");
    assert_eq!(rows[0]["valor_conhecido"], "-20");
    assert_eq!(rows[1]["rubrica"]["table"], "OUTRA");
    assert_eq!(rows[1]["valor_conhecido"], Value::Null);
    assert_eq!(rows[1]["horas_conhecidas"], "3.5");
    assert_eq!(rows[2]["rubrica"]["table"], "TERCEIRA");
    assert_eq!(rows[2]["regra"]["table"], Value::Null);
    assert_eq!(rows[2]["valor_conhecido"], "20.25");
    assert_eq!(rows[2]["horas_conhecidas"], Value::Null);

    sqlx::query("INSERT INTO esocial.overtime_reporting_rules
        (company_id,code,rubric_table,effective_from,effective_until,description,include_value,count_hours)
        VALUES(1,'HX','','2025-06','2025-06','Exceção fictícia',false,true)")
        .execute(owner).await.unwrap();
    let report = preview(app, window(), &[(2, None)]).await;
    let months = &report["vinculos"][0]["calculo"]["competencias"];
    let june = &months[2];
    assert_eq!(june["horas"], "8.5");
    assert_eq!(june["estado_valor"], "sem_parcelas_aplicaveis");
    assert_eq!(june["rubricas"][1]["excecao_empresarial"], true);
    let selected = choose(&["2025-06"], Divisor::Elegiveis);
    let review = preview(app, window(), &[(2, Some(&selected))]).await;
    let calc = &review["vinculos"][0]["calculo"];
    assert_eq!(calc["media_valor"], Value::Null);
    assert_eq!(
        calc["media_horas"]
            .as_str()
            .unwrap()
            .parse::<module_esocial::model::Decimal>()
            .unwrap(),
        "8.5".parse::<module_esocial::model::Decimal>().unwrap(),
    );
    assert_eq!(months[1]["valor"], "200");
    sqlx::query("DELETE FROM esocial.overtime_reporting_rules WHERE company_id=1 AND code='HX'")
        .execute(owner)
        .await
        .unwrap();

    let ids = (1..=62)
        .filter(|id| *id != 3)
        .map(|id| (id, None))
        .collect::<Vec<_>>();
    let result = preview(app, window(), &ids[..60]).await;
    assert_eq!(result["vinculos"].as_array().unwrap().len(), 60);
    let (status, _) = request(
        app,
        PREVIEW,
        Some(json!({
            "janela": window(),
            "vinculos": ids.iter().map(|(id, _)| json!({"vinculo":id})).collect::<Vec<_>>()
        })),
        None,
    )
    .await;
    assert_eq!(status, 400);
}

async fn material_changes_require_reconfirmation(owner: &PgPool, app: &Router) {
    let draft = choose(&["2025-05"], Divisor::Elegiveis);
    let before = confirmed_save(app, 1, 2, draft.clone(), "Configuração revisada").await;
    sqlx::query(
        "UPDATE esocial.calculation_profile_rules SET count_hours=false WHERE profile_id=1",
    )
    .execute(owner)
    .await
    .unwrap();

    let (status, problem) = request(app, SAVE, Some(before.clone()), None).await;
    assert_eq!(status, 409);
    assert!(problem["message"]
        .to_string()
        .contains("regras financeiras"));
    let updated = confirmed_save(app, 1, 2, draft.clone(), "Nova classificação conferida").await;
    assert_ne!(
        before["confirmacao"]["regras"],
        updated["confirmacao"]["regras"]
    );
    assert_eq!(
        before["confirmacao"]["evidencias"],
        updated["confirmacao"]["evidencias"]
    );
    let (status, saved) = request(app, SAVE, Some(updated), None).await;
    assert_eq!(status, 200, "{saved}");
    assert_eq!(saved["versao"], 3);
    assert_eq!(saved["base"]["aplicada"][1]["perfil_id"], 1);
    let before = confirmed_save(app, 1, 3, draft.clone(), "Nova folha conferida").await;
    sqlx::raw_sql(r#"
        INSERT INTO esocial.imported_event_documents(xml_hash,metadata) VALUES (repeat('9',64),'{}');
        INSERT INTO esocial.remuneration_events (xml_hash,employer_kind,employer_number,environment,competence,assessment,cpf,kind,header)
        VALUES (repeat('9',64),'1','00000000','1','2025-05','1','00000000001','remuneration','{}');
        INSERT INTO esocial.remuneration_decisions(xml_hash,state) VALUES (repeat('9',64),'effective');
        INSERT INTO esocial.remuneration_items(xml_hash,ordinal,period_kind,period,matricula,code,rubric_table,amount,quantity,natures)
        VALUES (repeat('9',64),1,'monthly','2025-05','E3-A','HX','FOLHA',25,1,'["1003"]'),
               (repeat('9',64),2,'monthly','2025-05','E3-A','PEND','FOLHA',10,1,'["1003"]');
    "#).execute(owner).await.unwrap();
    let (status, problem) = request(app, SAVE, Some(before.clone()), None).await;
    assert_eq!(status, 409);
    assert!(problem["message"]
        .to_string()
        .contains("evidências publicadas"));
    let report = preview(app, window(), &[(1, Some(&draft))]).await;
    let row = &report["vinculos"][0];
    assert_eq!(row["revisao"]["versao"], 3);
    assert_eq!(row["revisao"]["base"]["assinaturas"], before["confirmacao"]);
    assert_eq!(
        row["confirmacao"]["regras"],
        before["confirmacao"]["regras"]
    );
    assert_ne!(
        row["confirmacao"]["evidencias"],
        before["confirmacao"]["evidencias"]
    );
    assert_eq!(row["calculo"]["competencias"][1]["valor"], "125");
    assert_eq!(row["calculo"]["competencias"][1]["estado_valor"], "parcial");
    assert_eq!(row["calculo"]["competencias"][1]["horas"], Value::Null);
    assert_eq!(
        row["calculo"]["competencias"][1]["estado_horas"],
        "indisponivel"
    );
    assert_eq!(row["calculo"]["media_valor"], Value::Null);
    let confirmed = confirmed_save(app, 1, 3, draft, "Nova folha conferida").await;
    let (status, revised) = request(app, SAVE, Some(confirmed), None).await;
    assert_eq!(status, 200);
    assert_eq!(revised["versao"], 4);
}

async fn revoke_during_save(owner: &PgPool, app: &Router) {
    let user: Uuid = sqlx::query_scalar("SELECT id FROM auth.users WHERE login='fictional.admin'")
        .fetch_one(owner)
        .await
        .unwrap();
    let form = confirmed_save(
        app,
        2,
        0,
        choose(&["2025-05"], Divisor::Elegiveis),
        "Permissão revogada",
    )
    .await;
    let mut revocation = owner.begin().await.unwrap();
    let blocker: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(&mut *revocation)
        .await
        .unwrap();
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1::uuid::text,18745))")
        .bind(user)
        .execute(&mut *revocation)
        .await
        .unwrap();
    let candidate = app.clone();
    let pending = tokio::spawn(async move { request(&candidate, SAVE, Some(form), None).await });
    let until = tokio::time::Instant::now() + std::time::Duration::from_secs(2);
    loop {
        let waiting: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT FROM pg_stat_activity
            WHERE usename='platform_app' AND $1=ANY(pg_blocking_pids(pid)))",
        )
        .bind(blocker)
        .fetch_one(owner)
        .await
        .unwrap();
        if waiting {
            break;
        }
        assert!(
            tokio::time::Instant::now() < until,
            "a gravação não chegou à guarda"
        );
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    sqlx::query("DELETE FROM auth.global_roles WHERE user_id=$1")
        .bind(user)
        .execute(&mut *revocation)
        .await
        .unwrap();
    sqlx::query("UPDATE auth.company_roles SET role='viewer' WHERE user_id=$1")
        .bind(user)
        .execute(&mut *revocation)
        .await
        .unwrap();
    revocation.commit().await.unwrap();
    assert_eq!(pending.await.unwrap().0, 403);
    let reader = preview(app, window(), &[(2, None)]).await;
    assert_eq!(reader["pode_salvar"], false);
    assert_eq!(reader["vinculos"][0]["revisao"]["versao"], 0);
    assert_eq!(
        request(
            app,
            SAVE,
            Some(save_body(
                2,
                0,
                choose(&["2025-05"], Divisor::Elegiveis),
                "Leitor",
                None,
            )),
            None
        )
        .await
        .0,
        403
    );
    assert_eq!(
        request(
            app,
            PREVIEW,
            Some(json!({"janela":window(),"vinculos":[]})),
            Some("invalid=1")
        )
        .await
        .0,
        401
    );
}

#[tokio::test]
#[ignore = "requires the migrated disposable payroll_e3_test database"]
async fn review_calculates_by_link_and_preserves_audit_across_conflicts_and_revocation() {
    let owner = connect("E3_TEST_OWNER").await;
    let web = connect("E3_TEST_WEB").await;
    sqlx::raw_sql(include_str!("support/payroll_e3.sql"))
        .execute(&owner)
        .await
        .unwrap();
    identity::seed(&owner, false).await;
    let app = identity::secured(
        platform_web::payroll_workspace::routes(web.clone())
            .merge(platform_web::consultation_http::routes(web.clone())),
        web.clone(),
    );
    explicit_configuration(&owner, &app).await;
    monthly_composition_matches_historical_link(&app).await;
    let draft = calculate(&app).await;
    list_and_scope(&app).await;
    race(&owner, &app, draft).await;
    table_rules_and_batch_boundary(&owner, &app).await;
    material_changes_require_reconfirmation(&owner, &app).await;
    revoke_during_save(&owner, &app).await;
    assert!(
        sqlx::query("UPDATE esocial.payroll_average_revisions SET reason='proibido'")
            .execute(&web)
            .await
            .is_err()
    );
}
