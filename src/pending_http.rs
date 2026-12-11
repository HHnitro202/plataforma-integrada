use crate::auth::{self, Principal};
use crate::esocial_http::loopback_browser_request;
use axum::Extension;
use axum::{
    extract::{Query, State},
    http::StatusCode,
    middleware,
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use serde::Deserialize;
use sqlx::PgPool;

const SCOPE: &str = "SELECT DISTINCT e.company_id,e.person_id,e.matricula
    FROM esocial.effective_remuneration e WHERE e.xml_hash=$1 AND e.declaration_group=$2
    AND e.environment='1' AND e.identity_state IN ('matricula_missing','relationship_unresolved','person_unresolved')";

pub fn routes<S: Clone + Send + Sync + 'static>(pool: PgPool) -> Router<S> {
    Router::new()
        .route("/api/esocial/pendencias", get(list))
        .route("/api/esocial/pendencias/vinculos", get(relationships))
        .route("/api/esocial/pendencias/vincular", post(resolve))
        .route_layer(middleware::from_fn(loopback_browser_request))
        .with_state(pool)
}

#[derive(Deserialize)]
struct Page {
    offset: Option<i64>,
    empresa: Option<i64>,
}

async fn list(
    State(pool): State<PgPool>,
    Extension(who): Extension<Principal>,
    Query(page): Query<Page>,
) -> Result<Json<serde_json::Value>, Problem> {
    let scope = who.scope(&pool, "relationships.resolve").await?;
    let offset = page.offset.unwrap_or_default().clamp(0, 100_000);
    let items = sqlx::query_scalar::<_,serde_json::Value>(
        "WITH pending_groups AS (
            SELECT e.xml_hash,e.declaration_group,e.company_id,e.cpf,e.competence,
                e.matricula,e.category,e.demonstrative,e.identity_state
            FROM esocial.effective_remuneration e
            WHERE e.environment='1' AND e.identity_state<>'resolved'
            GROUP BY e.xml_hash,e.declaration_group,e.company_id,e.cpf,e.competence,
                e.matricula,e.category,e.demonstrative,e.identity_state
         ), combined AS (
            SELECT g.xml_hash AS hash,g.declaration_group AS group,g.company_id,g.cpf,g.competence,
                g.matricula,g.category,g.demonstrative,g.identity_state AS issue,TRUE AS effective,
                NULL::text AS event_type,NULL::text AS event_date,NULL::text AS evidence_name,
                NULL::text AS evidence_birth,NULL::uuid AS import_id
             FROM pending_groups g
            UNION ALL
            SELECT e.xml_hash,NULL,c.company_id,e.cpf,e.competence,NULL,NULL,NULL,
                coalesce(e.header->>'issue',d.reason,d.state),FALSE,NULL,NULL,NULL,NULL,NULL
             FROM esocial.remuneration_decisions d
             JOIN esocial.remuneration_events e USING(xml_hash)
             LEFT JOIN core.company_identifiers c ON c.kind=e.employer_kind AND c.number=e.employer_number
             WHERE d.state IN ('pending','conflict') AND (e.environment='1' OR e.environment IS NULL)
            UNION ALL
            SELECT e.xml_hash,NULL,c.company_id,e.cpf,NULL,e.evidence->>'matricula',NULL,NULL,
                i.reason,FALSE,
                CASE WHEN e.evidence #>> '{header,kind}'='exclusion' THEN 'S-3000'
                     ELSE 'S-'||(e.evidence #>> '{header,assessment}') END,
                e.evidence->>'effective_on',e.evidence->>'name',e.evidence->>'birth',e.first_import_id
             FROM esocial.cadastral_events e
             JOIN esocial.cadastral_decisions d USING(xml_hash)
             LEFT JOIN core.company_identifiers c ON c.kind=e.employer_kind AND c.number=e.employer_number
             JOIN LATERAL (
                SELECT coalesce(e.evidence #>> '{header,issue}',d.reason,d.state) AS reason
                WHERE d.state IN ('pending','conflict')
                UNION SELECT code FROM esocial.cadastral_issues i WHERE i.xml_hash=e.xml_hash
             ) i ON true
             WHERE e.environment='1' OR e.environment IS NULL
         ), page AS (
           SELECT h.*,c.legal_name AS company,p.name AS worker
           FROM combined h LEFT JOIN core.companies c ON c.id=h.company_id
           LEFT JOIN core.people p ON p.cpf=h.cpf WHERE h.company_id=ANY($2) AND ($3::bigint IS NULL OR h.company_id=$3)
           ORDER BY coalesce(h.competence,h.event_date) DESC NULLS LAST,h.hash,h.group,h.issue LIMIT 51 OFFSET $1
         ) SELECT to_jsonb(page) FROM page",
    ).bind(offset).bind(scope).bind(page.empresa).fetch_all(&pool).await?;
    let more = items.len() > 50;
    Ok(Json(
        serde_json::json!({"items":items.into_iter().take(50).collect::<Vec<_>>(),"more":more}),
    ))
}

#[derive(Deserialize)]
struct Source {
    hash: String,
    group: i32,
}

impl Source {
    fn valid(&self) -> bool {
        self.hash.len() == 64 && self.hash.bytes().all(|byte| byte.is_ascii_hexdigit())
    }
}

async fn relationships(
    State(pool): State<PgPool>,
    Extension(who): Extension<Principal>,
    Query(source): Query<Source>,
) -> Result<Json<Vec<serde_json::Value>>, Problem> {
    if !source.valid() {
        return Err(Problem::Invalid);
    }
    let rows = sqlx::query_scalar(&format!("WITH scope AS ({SCOPE}), choices AS (
        SELECT DISTINCT r.id,r.matricula,r.admission,r.termination,s.status FROM scope e
        JOIN esocial.employment_relationships r ON r.company_id=e.company_id AND r.person_id=e.person_id
          AND NOT r.cadastral_inactive AND (e.matricula IS NULL OR r.matricula=e.matricula)
        LEFT JOIN esocial.current_employment_status s ON s.relationship_id=r.id WHERE e.company_id=ANY($3) ORDER BY r.id LIMIT 101)
        SELECT to_jsonb(choices) FROM choices"))
        .bind(source.hash).bind(source.group).bind(who.scope(&pool, "relationships.resolve").await?).fetch_all(&pool).await?;
    if rows.len() > 100 {
        return Err(Problem::TooMany);
    }
    Ok(Json(rows))
}

#[derive(Deserialize)]
struct Resolution {
    #[serde(flatten)]
    source: Source,
    relationship_id: i64,
}

async fn resolve(
    State(pool): State<PgPool>,
    Extension(who): Extension<Principal>,
    Json(input): Json<Resolution>,
) -> Result<Json<()>, Problem> {
    if !input.source.valid() || input.relationship_id <= 0 {
        return Err(Problem::Invalid);
    }
    let mut tx = auth::transaction::begin(&pool).await?;
    who.guard(&mut tx, None).await?;
    crate::ingest_jobs::lock_publication(&mut tx).await?;
    sqlx::query("SELECT pg_advisory_xact_lock($1)")
        .bind(crate::registry_http::REGISTRY_WRITE_LOCK)
        .execute(&mut *tx)
        .await?;

    let scope = who.scope_tx(&mut tx, "relationships.resolve").await?;
    if scope.is_empty() {
        return Err(auth::Error::Denied.into());
    }
    let inserted=sqlx::query("INSERT INTO esocial.remuneration_relationship_resolution(xml_hash,ordinal,relationship_id)
      SELECT p.xml_hash,p.ordinal,r.id FROM esocial.effective_remuneration p
      JOIN esocial.employment_relationships r ON r.id=$3 AND r.person_id=p.person_id AND r.company_id=p.company_id
         AND NOT r.cadastral_inactive AND (p.matricula IS NULL OR p.matricula=r.matricula)
      WHERE p.xml_hash=$1 AND p.declaration_group=$2 AND p.company_id=ANY($4) AND p.environment='1'
          AND p.identity_state IN ('matricula_missing','relationship_unresolved')
      ON CONFLICT DO NOTHING")
      .bind(input.source.hash).bind(input.source.group).bind(input.relationship_id).bind(&scope)
      .execute(&mut *tx).await?.rows_affected();
    if inserted == 0 {
        return Err(Problem::Conflict);
    }
    let company: i64 =
        sqlx::query_scalar("SELECT company_id FROM esocial.employment_relationships WHERE id=$1")
            .bind(input.relationship_id)
            .fetch_one(&mut *tx)
            .await?;
    auth::audit_change(
        &mut tx,
        &who,
        "resolve_relationship",
        "relationship",
        Some(input.relationship_id.to_string()),
        Some(company),
        None,
    )
    .await?;
    tx.commit().await?;
    Ok(Json(()))
}

enum Problem {
    Denied,
    Invalid,
    Conflict,
    TooMany,
    Write(StatusCode, &'static str),
    Database,
}
impl From<sqlx::Error> for Problem {
    fn from(error: sqlx::Error) -> Self {
        if let Some((status, message)) = crate::auth::mutation_error(&error) {
            return Self::Write(status, message);
        }
        Self::Database
    }
}
impl IntoResponse for Problem {
    fn into_response(self) -> Response {
        let (status, message) = match self {
            Self::Write(status, message) => (status, message),
            Self::Denied => (StatusCode::FORBIDDEN, "Você não tem acesso a este recurso."),
            Self::Invalid => (
                StatusCode::BAD_REQUEST,
                "Selecione uma origem e um vínculo válidos.",
            ),
            Self::Conflict => (
                StatusCode::CONFLICT,
                "A pendência mudou ou o vínculo não corresponde ao empregador e à pessoa.",
            ),
            Self::TooMany => (
                StatusCode::CONFLICT,
                "Há mais de 100 vínculos elegíveis. Revise o cadastro antes de vincular.",
            ),
            Self::Database => (
                StatusCode::SERVICE_UNAVAILABLE,
                "Não foi possível consultar as pendências. Confira as migrações do banco.",
            ),
        };
        (status, Json(serde_json::json!({"message":message}))).into_response()
    }
}

impl From<auth::Error> for Problem {
    fn from(error: auth::Error) -> Self {
        match error {
            auth::Error::Database(error) => error.into(),
            auth::Error::Denied | auth::Error::Session => Self::Denied,
            _ => Self::Database,
        }
    }
}
