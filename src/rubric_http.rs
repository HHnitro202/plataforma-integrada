use crate::{
    auth::{self, Principal},
    esocial_http::loopback_browser_request,
};
use axum::Extension;
use axum::{
    extract::{DefaultBodyLimit, Multipart, Path, Query, State},
    http::{header, StatusCode},
    middleware,
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use module_esocial::{business::is_month, rubric_import, rubrics::*};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use sqlx::{PgConnection, PgPool, Postgres, Transaction};
use std::{
    collections::{BTreeSet, HashMap},
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::sync::Semaphore;
use uuid::Uuid;

const MAX_FILE: usize = module_esocial::registry_xlsx::MAX_WORKBOOK;
const MAX_ROWS: usize = module_esocial::registry_xlsx::MAX_ROWS;
type Result<T> = std::result::Result<T, Problem>;

struct Service {
    pool: PgPool,
    drafts: Mutex<HashMap<Uuid, Draft>>,
    parsers: Arc<Semaphore>,
}

#[derive(Clone)]
struct Draft {
    expires_at: chrono::DateTime<chrono::Utc>,
    revision: u64,
    owner: (Uuid, Uuid),
    catalog: i64,
    profile: Option<i64>,
    provenance: String,
    rows: BTreeSet<usize>,
}

pub fn routes<S: Clone + Send + Sync + 'static>(pool: PgPool) -> Router<S> {
    Router::new()
        .route("/api/esocial/rubricas", get(options))
        .route("/api/esocial/rubricas/catalogos", post(create_catalog))
        .route(
            "/api/esocial/rubricas/catalogos/{id}/vinculos",
            get(catalog_links),
        )
        .route("/api/esocial/rubricas/perfis", post(create_profile))
        .route(
            "/api/esocial/rubricas/catalogos/{id}",
            get(definitions).post(save_definition),
        )
        .route(
            "/api/esocial/rubricas/catalogos/{id}/importar",
            post(import),
        )
        .route(
            "/api/esocial/rubricas/revisoes/{id}",
            post(review).delete(cancel_review),
        )
        .route(
            "/api/esocial/rubricas/empresas/{id}",
            get(company_rules).post(assign),
        )
        .route(
            "/api/esocial/rubricas/empresas/{id}/excecoes",
            post(save_exception),
        )
        .route(
            "/api/esocial/rubricas/empresas/{id}/observadas",
            get(observations),
        )
        .layer(DefaultBodyLimit::max(MAX_FILE + 16 * 1024))
        .route_layer(middleware::from_fn(loopback_browser_request))
        .route("/esocial/rubricas/modelo.csv", get(template))
        .with_state(Arc::new(Service {
            pool,
            drafts: Mutex::new(HashMap::new()),
            parsers: Arc::new(Semaphore::new(2)),
        }))
}

async fn template() -> impl IntoResponse {
    (
        [
            (header::CONTENT_TYPE, "text/csv; charset=utf-8"),
            (
                header::CONTENT_DISPOSITION,
                "attachment; filename=rubricas.csv",
            ),
        ],
        rubric_import::template(),
    )
}

async fn options(State(service): State<Arc<Service>>) -> Result<Json<Options>> {
    let catalogs = sqlx::query_as::<_, (i64, String, String)>(
        "SELECT id,name,source FROM core.rubric_catalogs WHERE active ORDER BY source,name LIMIT 1001")
        .fetch_all(&service.pool).await?;
    let profiles = sqlx::query_as::<_, (i64, String)>(
        "SELECT id,name FROM esocial.calculation_profiles WHERE active ORDER BY name LIMIT 1001",
    )
    .fetch_all(&service.pool)
    .await?;
    ensure(
        catalogs.len() <= 1000 && profiles.len() <= 1000,
        "Há opções demais para a consulta.",
    )?;
    Ok(Json(Options {
        catalogs: catalogs
            .into_iter()
            .map(|(id, name, source)| Catalog { id, name, source })
            .collect(),
        profiles: profiles
            .into_iter()
            .map(|(id, name)| Profile { id, name })
            .collect(),
    }))
}

#[derive(Deserialize)]
struct Name {
    name: String,
    source: Option<String>,
}

async fn create_catalog(
    State(service): State<Arc<Service>>,
    Extension(who): Extension<Principal>,
    Json(input): Json<Name>,
) -> Result<Json<i64>> {
    let source = input.source.as_deref().unwrap_or_default().trim();
    let name = input.name.trim();
    ensure(
        valid_text(name, 160) && valid_text(source, 160),
        "Informe o nome e o sistema de folha.",
    )?;
    let mut tx = write_tx(&service.pool, &who).await?;
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO core.rubric_catalogs(name,source) VALUES($1,$2) RETURNING id",
    )
    .bind(name)
    .bind(source)
    .fetch_one(&mut *tx)
    .await?;
    auth::audit_change(
        &mut tx,
        &who,
        "create_catalog",
        "catalog",
        Some(id.to_string()),
        None,
        None,
    )
    .await?;
    tx.commit().await?;
    Ok(Json(id))
}

async fn create_profile(
    State(service): State<Arc<Service>>,
    Extension(who): Extension<Principal>,
    Json(input): Json<Name>,
) -> Result<Json<i64>> {
    let name = input.name.trim();
    ensure(valid_text(name, 160), "Informe o nome do perfil.")?;
    let mut tx = write_tx(&service.pool, &who).await?;
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO esocial.calculation_profiles(name) VALUES($1) RETURNING id",
    )
    .bind(name)
    .fetch_one(&mut *tx)
    .await?;
    auth::audit_change(
        &mut tx,
        &who,
        "create_profile",
        "profile",
        Some(id.to_string()),
        None,
        None,
    )
    .await?;
    tx.commit().await?;
    Ok(Json(id))
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Filter {
    profile_id: Option<i64>,
    catalog_id: Option<i64>,
    q: String,
    only_active: bool,
}

async fn definitions(
    State(service): State<Arc<Service>>,
    Path(id): Path<i64>,
    Query(filter): Query<Filter>,
) -> Result<Json<Vec<CatalogRow>>> {
    let mut conn = service.pool.acquire().await?;
    check_selection(&mut conn, id, filter.profile_id).await?;
    Ok(Json(
        catalog_rows(
            &mut conn,
            id,
            filter.profile_id,
            filter.q.trim(),
            filter.only_active,
        )
        .await?,
    ))
}

async fn catalog_rows(
    conn: &mut PgConnection,
    id: i64,
    profile: Option<i64>,
    search: &str,
    only_active: bool,
) -> Result<Vec<CatalogRow>> {
    ensure(search.len() <= 300, "Reduza o texto da pesquisa.")?;
    let rows = sqlx::query_scalar::<_, sqlx::types::Json<CatalogRow>>(
        r#"SELECT jsonb_build_object('definition',to_jsonb(d)-'catalog_id',
              'switches', CASE WHEN r.profile_id IS NOT NULL THEN
                jsonb_build_object('include_value',r.include_value,'count_hours',r.count_hours) END)
           FROM core.rubric_definitions d
           LEFT JOIN esocial.calculation_profile_rules r ON r.definition_id=d.id AND r.profile_id=$2
           WHERE d.catalog_id=$1 AND (NOT $4 OR d.active)
             AND ($3='' OR strpos(lower(d.code||' '||d."table"||' '||d.description||' '||coalesce(d.nature,'')),lower($3))>0)
           ORDER BY d.code,d."table",d."first" DESC LIMIT 5001"#)
        .bind(id).bind(profile).bind(search).bind(only_active).fetch_all(conn).await?;
    ensure(rows.len() <= 5000, "Há rubricas demais. Refine a pesquisa.")?;
    Ok(rows.into_iter().map(|row| row.0).collect())
}

fn valid_text(text: &str, max: usize) -> bool {
    !text.is_empty() && text.len() <= max && !text.chars().any(char::is_control)
}

fn validity(first: &str, last: Option<&str>) -> bool {
    is_month(first) && last.is_none_or(|end| is_month(end) && end >= first)
}

fn normalize(definition: &mut Definition) -> Result<()> {
    for value in [
        &mut definition.code,
        &mut definition.table,
        &mut definition.description,
        &mut definition.first,
        &mut definition.provenance,
    ] {
        *value = value.trim().to_owned();
    }
    for value in [
        &mut definition.last,
        &mut definition.nature,
        &mut definition.kind,
    ] {
        *value = value
            .take()
            .map(|v| v.trim().to_owned())
            .filter(|v| !v.is_empty());
    }
    ensure(
        valid_text(&definition.code, 128)
            && (definition.table.is_empty() || valid_text(&definition.table, 128)),
        "Informe código e tabela válidos.",
    )?;
    ensure(
        valid_text(&definition.description, 300),
        "Informe uma descrição válida.",
    )?;
    ensure(
        validity(&definition.first, definition.last.as_deref()),
        "Informe vigências válidas no formato AAAA-MM.",
    )?;
    ensure(
        definition
            .nature
            .as_deref()
            .is_none_or(|s| s.len() == 4 && s.bytes().all(|b| b.is_ascii_digit())),
        "A natureza eSocial deve ter quatro dígitos.",
    )?;
    ensure(
        definition
            .kind
            .as_deref()
            .is_none_or(|s| matches!(s, "1" | "2" | "3" | "4")),
        "O tipo de rubrica deve ser 1, 2, 3 ou 4.",
    )?;
    if definition.provenance.is_empty() {
        definition.provenance = "Cadastro manual".into();
    }
    ensure(
        valid_text(&definition.provenance, 160),
        "A origem informada é inválida.",
    )?;
    Ok(())
}

fn same_key(left: &Definition, right: &Definition) -> bool {
    left.code == right.code && left.table == right.table
}

fn overlap(left: &Definition, right: &Definition) -> bool {
    left.active
        && right.active
        && same_key(left, right)
        && left
            .last
            .as_deref()
            .is_none_or(|last| right.first.as_str() <= last)
        && right
            .last
            .as_deref()
            .is_none_or(|last| left.first.as_str() <= last)
}

fn identical(left: &Definition, right: &Definition) -> bool {
    same_key(left, right)
        && left.first == right.first
        && left.last == right.last
        && left.description == right.description
        && left.nature == right.nature
        && left.kind == right.kind
        && left.active == right.active
}

pub(crate) const CONFIGURATION_LOCK: i64 = 1804411831;

async fn write_tx(pool: &PgPool, who: &Principal) -> Result<Transaction<'static, Postgres>> {
    let mut tx = auth::transaction::begin(pool).await?;
    who.guard(&mut tx, None).await?;
    sqlx::query("SELECT pg_advisory_xact_lock($1)")
        .bind(CONFIGURATION_LOCK)
        .execute(&mut *tx)
        .await?;
    who.global_tx(&mut tx, "rubrics.manage").await?;
    Ok(tx)
}

async fn check_selection(
    conn: &mut PgConnection,
    catalog: i64,
    profile: Option<i64>,
) -> Result<()> {
    let exists: bool = sqlx::query_scalar("SELECT EXISTS (SELECT FROM core.rubric_catalogs WHERE id=$1 AND active)
        AND ($2::bigint IS NULL OR EXISTS (SELECT FROM esocial.calculation_profiles WHERE id=$2 AND active))")
        .bind(catalog).bind(profile).fetch_one(conn).await?;
    ensure(exists, "Selecione um catálogo e um perfil disponíveis.")
}

#[derive(Deserialize)]
struct Save {
    definition: Definition,
    profile_id: Option<i64>,
    switches: Option<Switches>,
}

async fn save_definition(
    State(service): State<Arc<Service>>,
    Extension(who): Extension<Principal>,
    Path(catalog): Path<i64>,
    Json(mut save): Json<Save>,
) -> Result<Json<i64>> {
    normalize(&mut save.definition)?;
    ensure(
        save.switches.is_none() || save.profile_id.is_some(),
        "Selecione o perfil das inclusões.",
    )?;
    let mut tx = write_tx(&service.pool, &who).await?;
    check_selection(&mut tx, catalog, save.profile_id).await?;
    let d = &save.definition;
    let conflicts: bool = sqlx::query_scalar(
        r#"SELECT EXISTS(SELECT FROM core.rubric_definitions WHERE catalog_id=$1 AND code=$2 AND "table"=$3
           AND id IS DISTINCT FROM $4 AND ("first"=$5 OR ($6 AND active
              AND "first" <= COALESCE($7,'9999-12') AND $5 <= COALESCE("last",'9999-12'))))"#)
        .bind(catalog).bind(&d.code).bind(&d.table).bind(d.id).bind(&d.first).bind(d.active).bind(&d.last)
        .fetch_one(&mut *tx).await?;
    if conflicts {
        return Err(Problem::conflict(
            "Já existe uma definição para a rubrica com vigência igual ou sobreposta.",
        ));
    }
    let id = if let Some(id) = d.id {
        sqlx::query_scalar(
            r#"UPDATE core.rubric_definitions SET description=$4,nature=$5,kind=$6,"first"=$7,"last"=$8,active=$9,revision=revision+1
               WHERE catalog_id=$1 AND id=$2 AND revision=$3 AND code=$10 AND "table"=$11 RETURNING id"#)
            .bind(catalog).bind(id).bind(d.revision).bind(&d.description).bind(&d.nature).bind(&d.kind)
            .bind(&d.first).bind(&d.last).bind(d.active).bind(&d.code).bind(&d.table)
            .fetch_optional(&mut *tx).await?
            .ok_or_else(|| Problem::conflict("A definição mudou. Reabra a versão antes de salvar."))?
    } else {
        insert_definition(&mut tx, catalog, d).await?
    };
    if let Some((profile, flags)) = save.profile_id.zip(save.switches) {
        sqlx::query("INSERT INTO esocial.calculation_profile_rules(profile_id,definition_id,include_value,count_hours)
          VALUES($1,$2,$3,$4) ON CONFLICT(profile_id,definition_id) DO UPDATE
          SET include_value=excluded.include_value,count_hours=excluded.count_hours")
            .bind(profile).bind(id).bind(flags.include_value).bind(flags.count_hours).execute(&mut *tx).await?;
    }
    auth::audit_change(&mut tx, &who, "save_definition", "rubric", None, None, None).await?;
    tx.commit().await?;
    Ok(Json(id))
}

async fn insert_definition(conn: &mut PgConnection, catalog: i64, d: &Definition) -> Result<i64> {
    Ok(sqlx::query_scalar(
        r#"INSERT INTO core.rubric_definitions(catalog_id,code,"table",description,nature,kind,"first","last",active,provenance)
           VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10) RETURNING id"#)
        .bind(catalog).bind(&d.code).bind(&d.table).bind(&d.description).bind(&d.nature).bind(&d.kind)
        .bind(&d.first).bind(&d.last).bind(d.active).bind(&d.provenance).fetch_one(conn).await?)
}

async fn import(
    State(service): State<Arc<Service>>,
    Extension(who): Extension<Principal>,
    Path(catalog): Path<i64>,
    Query(filter): Query<Filter>,
    mut multipart: Multipart,
) -> Result<Json<Preview>> {
    let permit = service
        .parsers
        .clone()
        .try_acquire_owned()
        .map_err(|_| Problem::conflict("Há arquivos em análise. Tente novamente."))?;
    let (mut rows, provenance) = tokio::time::timeout(Duration::from_secs(30), async {
        let field = multipart
            .next_field()
            .await
            .map_err(|_| Problem::input("Arquivo inválido ou muito grande."))?
            .filter(|field| field.name() == Some("arquivo"))
            .ok_or_else(|| Problem::input("Selecione um XLSX ou CSV."))?;
        let bytes = field
            .bytes()
            .await
            .map_err(|_| Problem::input("Arquivo inválido ou muito grande."))?;
        ensure(
            bytes.len() <= MAX_FILE,
            "O arquivo excede o limite de 8 MiB.",
        )?;
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            let provenance = format!("Arquivo SHA-256 {:x}", Sha256::digest(&bytes));
            let rows = rubric_import::parse(&bytes)
                .map_err(|error| Problem(StatusCode::BAD_REQUEST, error.to_string()))?;
            Ok::<_, Problem>((rows, provenance))
        })
        .await
        .map_err(|_| Problem::unavailable())?
    })
    .await
    .map_err(|_| Problem::input("O envio demorou demais."))??;
    let mut conn = write_tx(&service.pool, &who).await?;
    check_selection(&mut conn, catalog, filter.profile_id).await?;
    let existing = catalog_rows(&mut conn, catalog, filter.profile_id, "", false).await?;
    inspect_rows(&mut rows, &existing, filter.profile_id, &provenance);
    let now: chrono::DateTime<chrono::Utc> = sqlx::query_scalar("SELECT clock_timestamp()")
        .fetch_one(&mut *conn)
        .await?;
    let id = Uuid::new_v4();
    let mut drafts = service.drafts.lock().unwrap();
    drafts.retain(|_, draft| draft.expires_at > now);
    if drafts.len() >= 8 {
        return Err(Problem::conflict(
            "Há muitas revisões abertas. Aguarde a expiração de uma delas.",
        ));
    }
    drafts.insert(
        id,
        Draft {
            expires_at: now + chrono::TimeDelta::minutes(20),
            revision: 1,
            owner: who.owner(),
            catalog,
            profile: filter.profile_id,
            provenance,
            rows: rows.iter().map(|row| row.row).collect(),
        },
    );
    Ok(Json(Preview {
        id: id.to_string(),
        revision: 1,
        rows,
    }))
}

fn inspect_rows(
    rows: &mut [PreviewRow],
    existing: &[CatalogRow],
    profile: Option<i64>,
    provenance: &str,
) {
    for row in rows.iter_mut() {
        row.definition.id = None;
        row.definition.revision = None;
        row.definition.provenance = provenance.to_owned();
        row.unchanged = false;
        if let Err(error) = normalize(&mut row.definition) {
            row.issues.push(error.1);
            continue;
        }
        if profile.is_none() && row.switches.is_some() {
            row.issues
                .push("Selecione um perfil para importar as inclusões.".into());
        }
        let d = &row.definition;
        for saved in existing {
            if identical(d, &saved.definition) {
                match (saved.switches, row.switches) {
                    (Some(current), Some(proposed)) if current != proposed => row.issues.push(
                        "O perfil já tem inclusões diferentes. Altere a regra no cadastro.".into(),
                    ),
                    (None, Some(_)) => {}
                    _ => row.unchanged = true,
                }
                row.definition.id = saved.definition.id;
                break;
            }
            if same_key(d, &saved.definition)
                && (d.first == saved.definition.first || overlap(d, &saved.definition))
            {
                row.issues.push("Conflito com uma definição já confirmada. Corrija a vigência ou edite a definição no catálogo.".into());
                break;
            }
        }
    }
    let duplicates: BTreeSet<_> = rows
        .iter()
        .enumerate()
        .filter(|(index, row)| {
            rows.iter().enumerate().any(|(other, compare)| {
                other != *index
                    && same_key(&row.definition, &compare.definition)
                    && (row.definition.first == compare.definition.first
                        || overlap(&row.definition, &compare.definition))
            })
        })
        .map(|(index, _)| index)
        .collect();
    for index in duplicates {
        rows[index]
            .issues
            .push("Rubrica duplicada ou com vigência sobreposta no arquivo.".into());
    }
}

#[derive(Deserialize, serde::Serialize)]
struct Review {
    revision: u64,
    rows: Vec<PreviewRow>,
    confirm: bool,
}

async fn cancel_review(
    State(service): State<Arc<Service>>,
    Extension(who): Extension<Principal>,
    Path(id): Path<Uuid>,
) -> Result<StatusCode> {
    let mut tx = write_tx(&service.pool, &who).await?;
    let completed: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM esocial.rubric_draft_results WHERE draft_id=$1)",
    )
    .bind(id)
    .fetch_one(&mut *tx)
    .await?;
    if completed {
        return Err(auth::Error::Denied.into());
    }
    let now: chrono::DateTime<chrono::Utc> = sqlx::query_scalar("SELECT clock_timestamp()")
        .fetch_one(&mut *tx)
        .await?;
    let mut drafts = service.drafts.lock().unwrap();
    if !drafts
        .get(&id)
        .is_some_and(|draft| who.owns(draft.owner) && draft.expires_at > now)
    {
        return Err(auth::Error::Denied.into());
    }
    drafts.remove(&id);
    Ok(StatusCode::NO_CONTENT)
}

async fn review(
    State(service): State<Arc<Service>>,
    Extension(who): Extension<Principal>,
    Path(id): Path<Uuid>,
    Json(mut input): Json<Review>,
) -> Result<Json<Preview>> {
    let request_digest =
        Sha256::digest(serde_json::to_vec(&input).map_err(|_| Problem::unavailable())?).to_vec();
    let mut tx = write_tx(&service.pool, &who).await?;
    // Any receipt is terminal, including one belonging to a different payload
    // or session. Check before consulting pending memory.
    let completed: Option<(bool, Option<sqlx::types::Json<Preview>>)> = sqlx::query_as(
        "SELECT user_id=$2 AND session_id=$3 AND request_digest=$4 AS matches,
           CASE WHEN user_id=$2 AND session_id=$3 AND request_digest=$4 THEN response END
         FROM esocial.rubric_draft_results WHERE draft_id=$1",
    )
    .bind(id)
    .bind(who.user_id)
    .bind(who.session_id)
    .bind(&request_digest)
    .fetch_optional(&mut *tx)
    .await?;
    if let Some((matches, response)) = completed {
        return match (matches, response) {
            (true, Some(response)) => Ok(Json(response.0)),
            _ => Err(Problem::conflict(
                "A revisão não está disponível. Envie o arquivo novamente.",
            )),
        };
    }
    let now: chrono::DateTime<chrono::Utc> = sqlx::query_scalar("SELECT clock_timestamp()")
        .fetch_one(&mut *tx)
        .await?;
    let draft = service
        .drafts
        .lock()
        .unwrap()
        .get(&id)
        .filter(|draft| {
            draft.expires_at > now && who.owns(draft.owner) && draft.revision == input.revision
        })
        .cloned()
        .ok_or_else(|| {
            Problem::conflict("A revisão não está disponível. Envie o arquivo novamente.")
        })?;
    ensure(
        input.rows.len() <= MAX_ROWS
            && input.rows.len() == draft.rows.len()
            && input
                .rows
                .iter()
                .map(|row| row.row)
                .collect::<BTreeSet<_>>()
                == draft.rows,
        "As linhas da revisão não correspondem ao arquivo enviado.",
    )?;
    check_selection(&mut tx, draft.catalog, draft.profile).await?;
    let existing = catalog_rows(&mut tx, draft.catalog, draft.profile, "", false).await?;
    for row in &mut input.rows {
        row.issues.clear();
    }
    inspect_rows(&mut input.rows, &existing, draft.profile, &draft.provenance);
    if input.confirm {
        ensure(
            input.rows.iter().all(|row| row.issues.is_empty()),
            "Corrija os conflitos antes de confirmar a importação.",
        )?;
        for row in input.rows.iter().filter(|row| !row.unchanged) {
            let definition_id = match row.definition.id {
                Some(id) => id,
                None => insert_definition(&mut tx, draft.catalog, &row.definition).await?,
            };
            if let Some((profile, flags)) = draft.profile.zip(row.switches) {
                sqlx::query("INSERT INTO esocial.calculation_profile_rules(profile_id,definition_id,include_value,count_hours)
                    VALUES($1,$2,$3,$4) ON CONFLICT(profile_id,definition_id) DO NOTHING")
                    .bind(profile).bind(definition_id).bind(flags.include_value).bind(flags.count_hours).execute(&mut *tx).await?;
            }
        }
    }
    if input.confirm {
        auth::audit_change(
            &mut tx,
            &who,
            "confirm_rubrics",
            "catalog",
            Some(draft.catalog.to_string()),
            None,
            None,
        )
        .await?;
    }
    let response = Preview {
        id: id.to_string(),
        revision: input.revision + 1,
        rows: input.rows,
    };
    if input.confirm {
        // This conditional insert is the definitive confirmation transition.
        // Expiry is evaluated by PostgreSQL while the catalog lock is held.
        let written = sqlx::query("INSERT INTO esocial.rubric_draft_results(draft_id,user_id,session_id,request_digest,response)
          SELECT $1,$2,$3,$4,$5 WHERE clock_timestamp() < $6")
            .bind(id).bind(who.user_id).bind(who.session_id).bind(request_digest)
            .bind(sqlx::types::Json(&response)).bind(draft.expires_at).execute(&mut *tx).await?;
        ensure(written.rows_affected() == 1, "A revisão expirou.")?;
        tx.commit().await?;
        service.drafts.lock().unwrap().remove(&id);
    } else {
        let live: bool = sqlx::query_scalar("SELECT clock_timestamp() < $1")
            .bind(draft.expires_at)
            .fetch_one(&mut *tx)
            .await?;
        ensure(live, "A revisão expirou.")?;
        if let Some(draft) = service.drafts.lock().unwrap().get_mut(&id) {
            draft.revision = response.revision;
        }
    }
    Ok(Json(response))
}

async fn company_rules(
    State(service): State<Arc<Service>>,
    Extension(who): Extension<Principal>,
    Path(company): Path<i64>,
) -> Result<Json<CompanyRules>> {
    who.company(&service.pool, "payroll.read", company).await?;
    let assignments = sqlx::query_scalar::<_,sqlx::types::Json<Assignment>>(
        r#"SELECT to_jsonb(a) FROM esocial.company_catalogs a WHERE company_id=$1 ORDER BY "first" DESC LIMIT 501"#)
        .bind(company).fetch_all(&service.pool).await?;
    let exceptions=sqlx::query_scalar::<_,sqlx::types::Json<Exception>>(
        "SELECT jsonb_build_object('company_id',company_id,'definition',jsonb_build_object(
          'code',code,'table',rubric_table,'first',effective_from,'last',effective_until,'description',description,'active',true),
          'switches',jsonb_build_object('include_value',include_value,'count_hours',count_hours))
         FROM esocial.overtime_reporting_rules WHERE company_id=$1 ORDER BY code,rubric_table,effective_from DESC LIMIT 501")
        .bind(company).fetch_all(&service.pool).await?;
    ensure(
        assignments.len() <= 500 && exceptions.len() <= 500,
        "Há regras demais para a empresa.",
    )?;
    Ok(Json(CompanyRules {
        assignments: assignments.into_iter().map(|x| x.0).collect(),
        exceptions: exceptions.into_iter().map(|x| x.0).collect(),
    }))
}

async fn catalog_links(
    State(service): State<Arc<Service>>,
    Extension(who): Extension<Principal>,
    Path(catalog): Path<i64>,
) -> Result<Json<CatalogLinks>> {
    let assignments = sqlx::query_scalar::<_, sqlx::types::Json<Assignment>>(
        r#"SELECT to_jsonb(a) FROM esocial.company_catalogs a
            WHERE catalog_id=$1 AND company_id=ANY($2) ORDER BY company_id,"first" DESC LIMIT 10001"#,
    )
    .bind(catalog)
    .bind(who.scope(&service.pool, "companies.access").await?)
    .fetch_all(&service.pool)
    .await?;
    ensure(
        assignments.len() <= 10000,
        "Há vínculos demais para listar neste catálogo.",
    )?;
    let profile_ids = sqlx::query_scalar(
        "SELECT id FROM esocial.calculation_profiles WHERE active AND id IN (
            SELECT r.profile_id FROM esocial.calculation_profile_rules r
              JOIN core.rubric_definitions d ON d.id=r.definition_id WHERE d.catalog_id=$1
            UNION SELECT a.profile_id FROM esocial.company_catalogs a WHERE a.catalog_id=$1 AND a.company_id=ANY($2))
          ORDER BY id",
    )
    .bind(catalog)
    .bind(who.scope(&service.pool, "companies.access").await?)
    .fetch_all(&service.pool)
    .await?;
    Ok(Json(CatalogLinks {
        assignments: assignments.into_iter().map(|item| item.0).collect(),
        profile_ids,
    }))
}

async fn assign(
    State(service): State<Arc<Service>>,
    Extension(who): Extension<Principal>,
    Path(company): Path<i64>,
    Json(a): Json<Assignment>,
) -> Result<Json<()>> {
    ensure(
        company > 0 && validity(&a.first, a.last.as_deref()),
        "Informe empresa e vigência válidas.",
    )?;
    let mut tx = write_tx(&service.pool, &who).await?;
    who.company_tx(&mut tx, "registry.write", company).await?;
    check_selection(&mut tx, a.catalog_id, Some(a.profile_id)).await?;
    let conflicts: bool = sqlx::query_scalar(
        r#"SELECT EXISTS(SELECT FROM esocial.company_catalogs
            WHERE company_id=$1 AND "first"<=coalesce($3,'9999-12') AND $2<=coalesce("last",'9999-12')
            AND ("first"<>$2 OR catalog_id<>$4 OR profile_id<>$5))"#)
        .bind(company).bind(&a.first).bind(&a.last).bind(a.catalog_id).bind(a.profile_id)
        .fetch_one(&mut *tx).await?;
    if conflicts {
        return Err(Problem::conflict(
            "Encerre a associação anterior antes de iniciar outra vigência.",
        ));
    }
    sqlx::query(r#"INSERT INTO esocial.company_catalogs(company_id,catalog_id,profile_id,"first","last")
             VALUES($1,$2,$3,$4,$5) ON CONFLICT(company_id,"first") DO UPDATE SET "last"=excluded."last""#)
        .bind(company).bind(a.catalog_id).bind(a.profile_id).bind(&a.first).bind(&a.last).execute(&mut *tx).await?;
    auth::audit_change(
        &mut tx,
        &who,
        "assign_catalog",
        "catalog_assignment",
        None,
        Some(company),
        None,
    )
    .await?;
    tx.commit().await?;
    Ok(Json(()))
}

async fn save_exception(
    State(service): State<Arc<Service>>,
    Extension(who): Extension<Principal>,
    Path(company): Path<i64>,
    Json(mut input): Json<Exception>,
) -> Result<Json<()>> {
    normalize(&mut input.definition)?;
    let flags = input
        .switches
        .ok_or_else(|| Problem::input("Informe as duas inclusões."))?;
    let d = input.definition;
    let mut tx = write_tx(&service.pool, &who).await?;
    who.company_tx(&mut tx, "registry.write", company).await?;
    sqlx::query("INSERT INTO esocial.overtime_reporting_rules(company_id,code,rubric_table,effective_from,effective_until,description,include_value,count_hours)
        VALUES($1,$2,$3,$4,$5,$6,$7,$8) ON CONFLICT(company_id,code,rubric_table,effective_from) DO UPDATE
        SET description=excluded.description,include_value=excluded.include_value,count_hours=excluded.count_hours,effective_until=excluded.effective_until")
        .bind(company).bind(d.code).bind(d.table).bind(d.first).bind(d.last).bind(d.description)
        .bind(flags.include_value).bind(flags.count_hours).execute(&mut *tx).await?;
    auth::audit_change(
        &mut tx,
        &who,
        "save_rubric_exception",
        "rubric_exception",
        None,
        Some(company),
        None,
    )
    .await?;
    tx.commit().await?;
    Ok(Json(()))
}

async fn observations(
    State(service): State<Arc<Service>>,
    Extension(who): Extension<Principal>,
    Path(company): Path<i64>,
    Query(filter): Query<Filter>,
) -> Result<Json<Vec<Observation>>> {
    who.company(&service.pool, "payroll.read", company).await?;
    let rows = sqlx::query_scalar::<_,sqlx::types::Json<Observation>>(
       r#"WITH evidence AS (
         SELECT x.code,x."table",x.description,x.nature,x.kind,coalesce(x."first",d.metadata->>'competence') "first",x."last",x.source,d.xml_hash
         FROM core.company_identifiers c JOIN esocial.imported_event_documents d
           ON d.metadata->>'employer_type'=c.kind AND d.metadata->>'employer_number'=c.number
         CROSS JOIN LATERAL jsonb_to_recordset(d.metadata->'rubric_evidence')
           AS x(code text,"table" text, description text,nature text,kind text,"first" text,"last" text,source text)
         WHERE c.company_id=$1 AND d.metadata ? 'rubric_evidence' AND d.metadata->>'environment'='1'
       ), observed AS (
         SELECT * FROM evidence
         UNION ALL
         SELECT e.code,e.rubric_table,NULL,n.nature,NULL,e.period,NULL,'Remuneração efetiva',e.xml_hash
         FROM esocial.effective_remuneration e
         LEFT JOIN LATERAL jsonb_array_elements_text(e.natures) n(nature) ON true
         WHERE e.company_id=$1 AND e.environment='1'
       ), grouped AS (
         SELECT code,"table",description,nature,kind,"first","last",source,min(xml_hash) AS hash FROM observed
         WHERE ($3='' OR strpos(lower(code||' '||"table"||' '||coalesce(description,'')||' '||coalesce(nature,'')),lower($3))>0)
         GROUP BY code,"table",description,nature,kind,"first","last",source
         ORDER BY "first" DESC NULLS LAST, code,"table", source,nature,kind,description,"last" LIMIT 501
       )
       SELECT to_jsonb(g)||jsonb_build_object('conflict', EXISTS(SELECT FROM core.rubric_definitions d
           WHERE d.catalog_id=$2 AND d.code=g.code AND (d."table"=g."table" OR d."table"='') AND d.active
             AND (g."first" IS NULL OR (d."first"<=coalesce(g."last",g."first") AND coalesce(d."last",'9999-12')>=g."first"))
             AND ((d.nature IS NOT NULL AND g.nature IS NOT NULL AND d.nature<>g.nature)
                OR (d.kind IS NOT NULL AND g.kind IS NOT NULL AND d.kind<>g.kind)
                OR (g.description IS NOT NULL AND d.description<>g.description))
             AND (d."table"<>'' OR NOT EXISTS(SELECT FROM core.rubric_definitions exact
                   WHERE exact.catalog_id=d.catalog_id AND exact.code=d.code AND exact.active AND exact."table"=g."table"
                    AND (g."first" IS NULL OR (exact."first"<=coalesce(g."last",g."first") AND coalesce(exact."last",'9999-12')>=g."first")))))
         ) FROM grouped g"#)
       .bind(company).bind(filter.catalog_id).bind(filter.q.trim()).fetch_all(&service.pool).await?;
    ensure(
        rows.len() <= 500,
        "Há muitas ocorrências. Pesquise por código, tabela ou natureza.",
    )?;
    Ok(Json(rows.into_iter().map(|row| row.0).collect()))
}

#[derive(Debug)]
struct Problem(StatusCode, String);
impl Problem {
    fn input(message: &str) -> Self {
        Self(StatusCode::BAD_REQUEST, message.into())
    }
    fn conflict(message: &str) -> Self {
        Self(StatusCode::CONFLICT, message.into())
    }
    fn unavailable() -> Self {
        Self(
            StatusCode::SERVICE_UNAVAILABLE,
            "O cadastro de rubricas está indisponível.".into(),
        )
    }
}
impl From<sqlx::Error> for Problem {
    fn from(error: sqlx::Error) -> Self {
        if let Some((status, message)) = crate::auth::mutation_error(&error) {
            return Self(status, message.into());
        }
        match error.as_database_error().and_then(|e| e.code()).as_deref() {
            Some("23505") => Self::conflict("Já existe um cadastro com essa identificação."),
            Some("23503" | "23514") => Self::input("Selecione cadastros e valores válidos."),
            _ => Self::unavailable(),
        }
    }
}
impl IntoResponse for Problem {
    fn into_response(self) -> Response {
        (self.0, Json(serde_json::json!({"message":self.1}))).into_response()
    }
}
fn ensure(condition: bool, message: &str) -> Result<()> {
    if condition {
        Ok(())
    } else {
        Err(Problem::input(message))
    }
}

impl From<auth::Error> for Problem {
    fn from(error: auth::Error) -> Self {
        match error {
            auth::Error::Database(error) => error.into(),
            auth::Error::Session => Self(
                StatusCode::UNAUTHORIZED,
                "Sua sessão terminou. Entre novamente para continuar.".into(),
            ),
            auth::Error::Denied => Self(
                StatusCode::FORBIDDEN,
                "Você não tem acesso a este recurso.".into(),
            ),
            _ => Self::unavailable(),
        }
    }
}

#[cfg(test)]
mod draft_tests {
    use super::*;
    use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
    use std::str::FromStr;

    async fn pool(name: &str) -> PgPool {
        let options = PgConnectOptions::from_str(&std::env::var(name).unwrap()).unwrap();
        assert!(options
            .get_database()
            .unwrap()
            .starts_with("auth_remediation_test"));
        PgPoolOptions::new().connect_with(options).await.unwrap()
    }

    #[tokio::test]
    #[ignore = "requires an isolated migrated auth_remediation_test database"]
    async fn confirmation_revalidates_expiry_after_waiting_on_catalog_lock() {
        let owner = pool("AUTH_TEST_OWNER").await;
        let runtime = pool("AUTH_TEST_URL").await;
        let user = Uuid::new_v4();
        let session = Uuid::new_v4();
        sqlx::query("INSERT INTO auth.users(id,login) VALUES($1,'fixture.rubric_expiry')")
            .bind(user)
            .execute(&owner)
            .await
            .unwrap();
        sqlx::query("INSERT INTO auth.global_roles VALUES($1,'administrator')")
            .bind(user)
            .execute(&owner)
            .await
            .unwrap();
        sqlx::query("INSERT INTO auth.sessions(id,user_id,digest,csrf_digest,credential_version,idle_until,absolute_until)
            VALUES($1,$2,decode(repeat('ab',32),'hex'),decode(repeat('bc',32),'hex'),0,now()+interval '1 hour',now()+interval '2 hours')")
            .bind(session).bind(user).execute(&owner).await.unwrap();
        let who:Principal=sqlx::query_as("SELECT user_id,id AS session_id,'fixture' AS login,csrf_digest,$2::uuid AS request_id FROM auth.sessions WHERE id=$1")
            .bind(session).bind(Uuid::new_v4()).fetch_one(&owner).await.unwrap();
        let catalog:i64=sqlx::query_scalar("INSERT INTO core.rubric_catalogs(name,source) VALUES('Fixture expiry','Fixture') RETURNING id")
            .fetch_one(&owner).await.unwrap();
        let id = Uuid::new_v4();
        let service = Arc::new(Service {
            pool: runtime,
            parsers: Arc::new(Semaphore::new(1)),
            drafts: Mutex::new(HashMap::from([(
                id,
                Draft {
                    expires_at: sqlx::query_scalar(
                        "SELECT clock_timestamp() + interval '20 minutes'",
                    )
                    .fetch_one(&owner)
                    .await
                    .unwrap(),
                    revision: 1,
                    owner: who.owner(),
                    catalog,
                    profile: None,
                    provenance: "fictional".into(),
                    rows: BTreeSet::from([1]),
                },
            )])),
        });
        let mut blocker = owner.begin().await.unwrap();
        sqlx::query("SELECT pg_advisory_xact_lock(1804411831)")
            .execute(&mut *blocker)
            .await
            .unwrap();
        let route_service = service.clone();
        let pending_actor = who.clone();
        let confirmation = tokio::spawn(async move {
            review(
                State(route_service),
                Extension(pending_actor),
                Path(id),
                Json(Review {
                    revision: 1,
                    confirm: true,
                    rows: vec![PreviewRow {
                        row: 1,
                        definition: Definition {
                            code: "EXPIRY".into(),
                            description: "Fixture".into(),
                            first: "2026-01".into(),
                            active: true,
                            ..Definition::default()
                        },
                        ..PreviewRow::default()
                    }],
                }),
            )
            .await
        });
        tokio::time::timeout(Duration::from_secs(5),async {
            loop {
                if sqlx::query_scalar::<_,bool>("SELECT EXISTS(SELECT FROM pg_locks WHERE locktype='advisory' AND objid=1804411831 AND NOT granted)")
                    .fetch_one(&owner).await.unwrap() {break;}
                tokio::task::yield_now().await;
            }
        }).await.unwrap();
        let expired = sqlx::query_scalar("SELECT clock_timestamp() - interval '1 second'")
            .fetch_one(&owner)
            .await
            .unwrap();
        service
            .drafts
            .lock()
            .unwrap()
            .get_mut(&id)
            .unwrap()
            .expires_at = expired;
        blocker.commit().await.unwrap();
        assert!(confirmation.await.unwrap().is_err());
        assert_eq!(
            sqlx::query_scalar::<_, i64>(
                "SELECT count(*) FROM core.rubric_definitions WHERE catalog_id=$1"
            )
            .bind(catalog)
            .fetch_one(&owner)
            .await
            .unwrap(),
            0
        );
        assert_eq!(
            sqlx::query_scalar::<_, i64>(
                "SELECT count(*) FROM esocial.rubric_draft_results WHERE draft_id=$1"
            )
            .bind(id)
            .fetch_one(&owner)
            .await
            .unwrap(),
            0
        );
        assert_eq!(
            sqlx::query_scalar::<_, i64>(
                "SELECT count(*) FROM audit.events WHERE action='confirm_rubrics' AND target=$1"
            )
            .bind(catalog.to_string())
            .fetch_one(&owner)
            .await
            .unwrap(),
            0
        );
        let mut stale = service.drafts.lock().unwrap().get(&id).unwrap().clone();
        stale.expires_at = sqlx::query_scalar("SELECT clock_timestamp() + interval '20 minutes'")
            .fetch_one(&owner)
            .await
            .unwrap();
        let committed = Uuid::new_v4();
        service
            .drafts
            .lock()
            .unwrap()
            .insert(committed, stale.clone());
        let submit = |confirm, revision| {
            review(
                State(service.clone()),
                Extension(who.clone()),
                Path(committed),
                Json(Review {
                    confirm,
                    revision,
                    rows: vec![PreviewRow {
                        row: 1,
                        definition: Definition {
                            code: "TERMINAL".into(),
                            description: "Fixture".into(),
                            first: "2026-01".into(),
                            active: true,
                            ..Definition::default()
                        },
                        ..PreviewRow::default()
                    }],
                }),
            )
        };
        let original = submit(true, 1).await.unwrap().0;
        // Restore the pre-commit cached copy to model a task paused before
        // post-commit cleanup. The persisted receipt must win every time.
        service.drafts.lock().unwrap().insert(committed, stale);
        assert_eq!(submit(false, 1).await.unwrap_err().0, StatusCode::CONFLICT);
        assert_eq!(submit(true, 2).await.unwrap_err().0, StatusCode::CONFLICT);
        assert_eq!(
            cancel_review(
                State(service.clone()),
                Extension(who.clone()),
                Path(committed)
            )
            .await
            .unwrap_err()
            .0,
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            serde_json::to_value(submit(true, 1).await.unwrap().0).unwrap(),
            serde_json::to_value(original).unwrap()
        );
        let effects: (i64, i64) = sqlx::query_as("SELECT
            (SELECT count(*) FROM core.rubric_definitions WHERE catalog_id=$1),
            (SELECT count(*) FROM audit.events WHERE action='confirm_rubrics' AND target=$1::bigint::text)")
            .bind(catalog).fetch_one(&owner).await.unwrap();
        assert_eq!(effects, (1, 1));
    }
}
