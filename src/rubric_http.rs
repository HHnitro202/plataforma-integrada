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
    time::{Duration, Instant},
};
use tokio::sync::Semaphore;
use uuid::Uuid;

const MAX_FILE: usize = module_esocial::registry_xlsx::MAX_WORKBOOK;
const MAX_ROWS: usize = module_esocial::registry_xlsx::MAX_ROWS;
const TTL: Duration = Duration::from_secs(20 * 60);
type Result<T> = std::result::Result<T, Problem>;

struct Service {
    pool: PgPool,
    drafts: Mutex<HashMap<Uuid, Draft>>,
    parsers: Arc<Semaphore>,
}

#[derive(Clone)]
struct Draft {
    started: Instant,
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
    let mut tx = write_tx(&service.pool).await?;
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
    let mut tx = write_tx(&service.pool).await?;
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

async fn write_tx(pool: &PgPool) -> Result<Transaction<'_, Postgres>> {
    let mut tx = pool.begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock(1804411831)")
        .execute(&mut *tx)
        .await?;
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
    let mut tx = write_tx(&service.pool).await?;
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
    let mut conn = service.pool.acquire().await?;
    check_selection(&mut conn, catalog, filter.profile_id).await?;
    let existing = catalog_rows(&mut conn, catalog, filter.profile_id, "", false).await?;
    inspect_rows(&mut rows, &existing, filter.profile_id, &provenance);
    let id = Uuid::new_v4();
    let mut drafts = service.drafts.lock().unwrap();
    drafts.retain(|_, draft| draft.started.elapsed() < TTL);
    if drafts.len() >= 8 {
        return Err(Problem::conflict(
            "Há muitas revisões abertas. Aguarde a expiração de uma delas.",
        ));
    }
    drafts.insert(
        id,
        Draft {
            started: Instant::now(),
            owner: who.owner(),
            catalog,
            profile: filter.profile_id,
            provenance,
            rows: rows.iter().map(|row| row.row).collect(),
        },
    );
    Ok(Json(Preview {
        id: id.to_string(),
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

#[derive(Deserialize)]
struct Review {
    rows: Vec<PreviewRow>,
    confirm: bool,
}

async fn cancel_review(
    State(service): State<Arc<Service>>,
    Extension(who): Extension<Principal>,
    Path(id): Path<Uuid>,
) -> Result<StatusCode> {
    let mut drafts = service.drafts.lock().unwrap();
    if !drafts
        .get(&id)
        .is_some_and(|draft| who.owns(draft.owner) && draft.started.elapsed() < TTL)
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
    let draft = service
        .drafts
        .lock()
        .unwrap()
        .get(&id)
        .filter(|draft| draft.started.elapsed() < TTL && who.owns(draft.owner))
        .cloned()
        .ok_or_else(|| Problem::conflict("A revisão expirou. Envie o arquivo novamente."))?;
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
    let mut tx = write_tx(&service.pool).await?;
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
    tx.commit().await?;
    if input.confirm {
        service.drafts.lock().unwrap().remove(&id);
    }
    Ok(Json(Preview {
        id: id.to_string(),
        rows: input.rows,
    }))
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
    who.company(&service.pool, "registry.write", company)
        .await?;
    ensure(
        company > 0 && validity(&a.first, a.last.as_deref()),
        "Informe empresa e vigência válidas.",
    )?;
    let mut tx = write_tx(&service.pool).await?;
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
    who.company(&service.pool, "registry.write", company)
        .await?;
    normalize(&mut input.definition)?;
    let flags = input
        .switches
        .ok_or_else(|| Problem::input("Informe as duas inclusões."))?;
    let d = input.definition;
    let mut tx = write_tx(&service.pool).await?;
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
            auth::Error::Denied => Self(
                StatusCode::FORBIDDEN,
                "Você não tem acesso a este recurso.".into(),
            ),
            _ => Self::unavailable(),
        }
    }
}
