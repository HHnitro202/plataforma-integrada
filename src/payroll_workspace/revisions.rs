use super::{Problem, Scope, SAVE_PERMISSION};
use crate::auth::{self, Principal};
use module_esocial::payroll_review::{Draft, Save, Versioned, POLICY};
use sqlx::{types::Json, PgConnection, PgPool};
use std::collections::BTreeMap;

pub(super) async fn latest(
    conn: &mut PgConnection,
    scope: &Scope,
    ids: &[i64],
) -> sqlx::Result<BTreeMap<i64, Versioned>> {
    let rows = sqlx::query_as::<_, (i64, i64, Json<Draft>, String, String)>(
        "SELECT DISTINCT ON (relationship_id) relationship_id,version,next_state,reason,recorded_at::text
         FROM esocial.payroll_average_revisions
         WHERE company_id=$1 AND relationship_id=ANY($2) AND purpose=$3 AND reference_date=$4
            AND starts_on=$5 AND ends_on=$6 AND policy=$7 ORDER BY relationship_id,version DESC",
    )
    .bind(scope.window.empresa).bind(ids).bind(scope.window.finalidade.key()).bind(scope.reference)
    .bind(scope.calculation.dates().inicio).bind(scope.calculation.dates().fim).bind(POLICY)
    .fetch_all(conn).await?;
    Ok(rows
        .into_iter()
        .map(|(id, versao, estado, reason, date)| {
            (
                id,
                Versioned {
                    versao,
                    estado: estado.0,
                    justificativa: Some(reason),
                    alterada_em: Some(date),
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
    let exists: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM esocial.employment_relationships
         WHERE id=$1 AND company_id=$2 AND NOT cadastral_inactive)",
    )
    .bind(input.vinculo)
    .bind(scope.window.empresa)
    .fetch_one(&mut *tx)
    .await?;
    if !exists {
        return Err(auth::Error::Denied.into());
    }

    let prior = latest(&mut tx, scope, &[input.vinculo])
        .await?
        .remove(&input.vinculo)
        .unwrap_or_default();
    if prior.versao != input.versao {
        return Err(Problem::Conflict);
    }
    if prior.estado == input.estado {
        tx.commit().await?;
        return Ok(prior);
    }
    let version = input.versao.checked_add(1).ok_or(Problem::Conflict)?;
    let timestamp = sqlx::query_scalar::<_, String>(
        "INSERT INTO esocial.payroll_average_revisions
         (company_id,relationship_id,purpose,reference_date,starts_on,ends_on,version,policy,author_id,reason,previous_state,next_state)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12)
         ON CONFLICT DO NOTHING RETURNING recorded_at::text",
    )
    .bind(scope.window.empresa).bind(input.vinculo).bind(scope.window.finalidade.key()).bind(scope.reference)
    .bind(scope.calculation.dates().inicio).bind(scope.calculation.dates().fim).bind(version)
    .bind(POLICY).bind(principal.user_id).bind(reason).bind(Json(&prior.estado)).bind(Json(&input.estado))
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
    })
}
