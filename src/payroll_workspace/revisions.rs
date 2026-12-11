use super::{confirmation, repository, Problem, Scope, SAVE_PERMISSION};
use crate::auth::{self, Principal};
use module_esocial::payroll_review::{CalculationBasis, Draft, Save, Versioned, POLICY};
use sqlx::{types::Json, FromRow, PgConnection, PgPool};
use std::collections::BTreeMap;

#[derive(FromRow)]
struct Revision {
    relationship_id: i64,
    version: i64,
    next_state: Json<Draft>,
    reason: String,
    recorded: String,
    calculation_basis: Option<Json<CalculationBasis>>,
}

pub(super) async fn latest(
    conn: &mut PgConnection,
    scope: &Scope,
    ids: &[i64],
) -> sqlx::Result<BTreeMap<i64, Versioned>> {
    let rows = sqlx::query_as::<_, Revision>(
        "SELECT DISTINCT ON (relationship_id) relationship_id,version,next_state,reason,recorded_at::text AS recorded,calculation_basis
         FROM esocial.payroll_average_revisions
         WHERE company_id=$1 AND relationship_id=ANY($2) AND purpose=$3 AND reference_date=$4
            AND starts_on=$5 AND ends_on=$6 AND policy=$7 ORDER BY relationship_id,version DESC",
    )
    .bind(scope.window.empresa).bind(ids).bind(scope.window.finalidade.key()).bind(scope.reference)
    .bind(scope.calculation.dates().inicio).bind(scope.calculation.dates().fim).bind(POLICY)
    .fetch_all(conn).await?;
    Ok(rows
        .into_iter()
        .map(|row| {
            (
                row.relationship_id,
                Versioned {
                    versao: row.version,
                    estado: row.next_state.0,
                    justificativa: Some(row.reason),
                    alterada_em: Some(row.recorded),
                    base: row.calculation_basis.map(|basis| basis.0),
                },
            )
        })
        .collect())
}

pub(super) async fn save(
    pool: &PgPool,
    principal: &Principal,
    scope: &Scope,
    input: &Save,
    reason: &str,
) -> Result<Versioned, Problem> {
    let mut tx = auth::transaction::begin(pool).await?;
    principal.guard(&mut tx, None).await?;
    for permission in ["payroll.read", SAVE_PERMISSION] {
        principal
            .company_tx(&mut tx, permission, scope.window.empresa)
            .await?;
    }
    // Use the same lock order as publication and relationship resolution.
    crate::ingest_jobs::lock_published_review(&mut tx).await?;
    for lock in [
        crate::registry_http::REGISTRY_WRITE_LOCK,
        crate::rubric_http::CONFIGURATION_LOCK,
    ] {
        sqlx::query("SELECT pg_advisory_xact_lock_shared($1)")
            .bind(lock)
            .execute(&mut *tx)
            .await?;
    }
    for permission in ["payroll.read", SAVE_PERMISSION] {
        principal
            .company_tx(&mut tx, permission, scope.window.empresa)
            .await?;
    }
    let ids = [input.vinculo];
    let facts = repository::facts(&mut tx, scope, &ids)
        .await?
        .remove(&input.vinculo)
        .ok_or(auth::Error::Denied)?;

    let prior = latest(&mut tx, scope, &[input.vinculo])
        .await?
        .remove(&input.vinculo)
        .unwrap_or_default();
    if prior.versao != input.versao {
        return Err(Problem::Conflict);
    }
    let config = repository::configuration(&mut tx, scope).await.map_err(|error| match error {
        Problem::Configuration => Problem::Reconfirm("O catálogo ou perfil deixou de estar disponível. Selecione a configuração e recalcule."),
        other => other,
    })?;
    let applied = config.months();
    let rules = confirmation::rules(scope, &config, &applied)?;
    let signatures = facts.confirmation(scope, &input.estado, rules)?;
    confirmation::verify(input.confirmacao.as_ref(), &signatures)?;
    let basis = CalculationBasis {
        versao: confirmation::BASIS_VERSION,
        selecao: scope.configuration,
        aplicada: applied,
        assinaturas: signatures,
    };
    if prior.estado == input.estado && prior.base.as_ref() == Some(&basis) {
        tx.commit().await?;
        return Ok(prior);
    }
    let version = input.versao.checked_add(1).ok_or(Problem::Conflict)?;
    let timestamp = sqlx::query_scalar::<_, String>(
        "INSERT INTO esocial.payroll_average_revisions
         (company_id,relationship_id,purpose,reference_date,starts_on,ends_on,version,policy,author_id,reason,previous_state,next_state,calculation_basis)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13)
         ON CONFLICT DO NOTHING RETURNING recorded_at::text",
    )
    .bind(scope.window.empresa).bind(input.vinculo).bind(scope.window.finalidade.key()).bind(scope.reference)
    .bind(scope.calculation.dates().inicio).bind(scope.calculation.dates().fim).bind(version)
    .bind(POLICY).bind(principal.user_id).bind(reason).bind(Json(&prior.estado)).bind(Json(&input.estado)).bind(Json(&basis))
    .fetch_optional(&mut *tx).await?.ok_or(Problem::Conflict)?;

    auth::audit_change(
        &mut tx,
        principal,
        "payroll_average_review",
        "payroll_relationship",
        Some(format!(
            "{}/{}/{}/{}/{}/{}",
            input.vinculo,
            scope.window.finalidade.key(),
            scope.reference,
            scope.calculation.dates().inicio,
            scope.calculation.dates().fim,
            version
        )),
        Some(scope.window.empresa),
        None,
    )
    .await?;
    tx.commit().await?;
    Ok(Versioned {
        versao: version,
        estado: input.estado.clone(),
        justificativa: Some(reason.into()),
        alterada_em: Some(timestamp),
        base: Some(basis),
    })
}
