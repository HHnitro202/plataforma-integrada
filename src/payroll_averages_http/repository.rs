use crate::{absence_http, auth};
use chrono::NaiveDate;
use module_esocial::payroll_averages::{
    CalculationWindow, CalendarMonth, Employment, MonthEvidence,
};
use sqlx::PgPool;

pub(super) async fn load(
    pool: &PgPool,
    principal: &auth::Principal,
    company: i64,
    relationship: i64,
    window: CalculationWindow,
    reference: NaiveDate,
) -> auth::Result<(Employment, Vec<MonthEvidence>)> {
    let mut tx = pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
        .execute(&mut *tx)
        .await?;
    principal
        .company_tx(&mut tx, "payroll.read", company)
        .await?;
    let (admissao, desligamento, desligamento_sem_data) = sqlx::query_as(
        "SELECT r.admission,r.termination,coalesce(s.status='terminated',false) AND r.termination IS NULL
         FROM esocial.employment_relationships r
         LEFT JOIN esocial.current_employment_status s ON s.relationship_id=r.id
         WHERE r.company_id=$1 AND r.id=$2 AND NOT r.cadastral_inactive",
    )
    .bind(company)
    .bind(relationship)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(auth::Error::Denied)?;
    let employment = Employment {
        admissao,
        desligamento,
        desligamento_sem_data,
    };

    let mut months = window.months();
    let reference_month = CalendarMonth::containing(reference);
    if !months.contains(&reference_month) {
        months.push(reference_month);
    }
    let evidence = absence_http::repository::load(&mut tx, company, relationship, &months).await?;
    tx.commit().await?;
    Ok((employment, evidence))
}
