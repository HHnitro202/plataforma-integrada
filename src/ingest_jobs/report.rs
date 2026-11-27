use anyhow::{ensure, Context, Result};
use chrono::NaiveDate;
use futures_util::TryStreamExt;
use module_esocial::{
    business::is_month,
    model::Decimal,
    payroll::{bulk_totals, BulkItem, BulkTotals, REFERENCE_PROFILE},
};
use platform_core::identifier::normalize_esocial_employer;
use serde::Serialize;
use sha2::{Digest, Sha256};
use sqlx::{FromRow, PgPool};
use std::collections::BTreeSet;

#[derive(FromRow)]
struct Item {
    cpf: String,
    period: String,
    code: String,
    rubric_table: String,
    quantity: Option<Decimal>,
    amount: Decimal,
    factor: Option<Decimal>,
}

#[derive(Serialize)]
pub struct Check {
    pub distinct_s1200: i64,
    pub reconciled_retifications: i64,
    pub remaining_remuneration: i64,
    pub remaining_in_period: i64,
    pub effective_records_sha256: String,
    #[serde(flatten)]
    pub report: BulkTotals,
}

pub async fn check(pool: PgPool, from: &str, to: &str, scope: &[String]) -> Result<Check> {
    ensure!(
        is_month(from) && is_month(to) && from <= to,
        "Expected an ascending YYYY-MM period range"
    );
    let mut cursor = NaiveDate::parse_from_str(&format!("{from}-01"), "%Y-%m-%d")?;
    let end = NaiveDate::parse_from_str(&format!("{to}-01"), "%Y-%m-%d")?;
    let mut periods = Vec::new();
    while cursor <= end {
        periods.push(cursor.format("%Y-%m").to_string());
        ensure!(periods.len() <= 120, "Bulk report range exceeds 120 months");
        let Some(next) = cursor.checked_add_months(chrono::Months::new(1)) else {
            break;
        };
        cursor = next;
    }
    let mut tx = pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
        .execute(&mut *tx)
        .await?;
    let (kind, number, environment) = match scope {
        [] => {
            let candidates: Vec<(String, String, String)> = sqlx::query_as(
                "SELECT DISTINCT employer_kind,employer_number,environment
                FROM esocial.effective_remuneration_events LIMIT 2",
            )
            .fetch_all(&mut *tx)
            .await?;
            ensure!(
                candidates.len() == 1,
                "Select an employer type, registration and environment explicitly"
            );
            candidates
                .into_iter()
                .next()
                .context("no effective employer")?
        }
        [kind, number, environment] => (
            kind.trim().to_owned(),
            normalize_esocial_employer(kind.trim(), number)
                .context("Invalid employer registration")?,
            environment.clone(),
        ),
        _ => anyhow::bail!("Supply employer type, registration and environment together"),
    };
    let (distinct_s1200,reconciled_retifications,remaining_remuneration,remaining_in_period)=
        sqlx::query_as("SELECT count(DISTINCT e.header->>'event_id'),
            count(*) FILTER (WHERE d.state='superseded'),
            count(*) FILTER (WHERE d.state='effective'),
            count(*) FILTER (WHERE d.state='effective' AND e.assessment='1' AND e.competence BETWEEN $4 AND $5)
            FROM esocial.remuneration_events e JOIN esocial.remuneration_decisions d USING(xml_hash)
            WHERE e.employer_kind=$1 AND e.employer_number=$2 AND e.environment=$3 AND e.kind='remuneration'")
            .bind(&kind).bind(&number).bind(&environment).bind(from).bind(to).fetch_one(&mut *tx).await?;
    let roster: BTreeSet<String> = sqlx::query_scalar(
        "SELECT DISTINCT cpf FROM esocial.effective_remuneration_events
        WHERE employer_kind=$1 AND employer_number=$2 AND environment=$3 AND assessment='1'
          AND competence BETWEEN $4 AND $5 LIMIT 10001",
    )
    .bind(&kind)
    .bind(&number)
    .bind(&environment)
    .bind(from)
    .bind(to)
    .fetch_all(&mut *tx)
    .await?
    .into_iter()
    .collect();
    ensure!(
        !roster.is_empty() && roster.len() <= 10000,
        "The selected report has no workers or exceeds the worker limit"
    );
    let items:Vec<Item>=sqlx::query_as("SELECT cpf,period,code,rubric_table,quantity,amount,factor
        FROM esocial.effective_remuneration WHERE employer_kind=$1 AND employer_number=$2 AND environment=$3
         AND period_kind='monthly' AND period BETWEEN $4 AND $5 ORDER BY xml_hash,ordinal LIMIT 100001")
        .bind(&kind).bind(&number).bind(&environment).bind(from).bind(to).fetch_all(&mut *tx).await?;
    ensure!(
        items.len() <= 100000,
        "The selected report exceeds the item limit"
    );
    let mut fingerprint = Sha256::new();
    {
        let mut rows=sqlx::query_scalar::<_,String>("SELECT jsonb_build_array(xml_hash,ordinal,cpf,
            competence,assessment,period_kind,period,matricula,category,demonstrative,establishment_kind,establishment_number,
            lotation,code,rubric_table,quantity,amount,factor,natures)::text
            FROM esocial.effective_remuneration WHERE employer_kind=$1 AND employer_number=$2 AND environment=$3
            ORDER BY xml_hash,ordinal")
            .bind(&kind).bind(&number).bind(&environment).fetch(&mut *tx);
        while let Some(row) = rows.try_next().await? {
            fingerprint.update((row.len() as u64).to_be_bytes());
            fingerprint.update(row.as_bytes());
        }
    }
    tx.commit().await?;
    let report = bulk_totals(
        &roster,
        &periods,
        items
            .into_iter()
            .map(|item| BulkItem {
                worker: item.cpf,
                period: item.period,
                code: item.code,
                rubric_table: item.rubric_table,
                quantity: item.quantity,
                amount: item.amount,
                factor: item.factor,
            })
            .collect(),
        REFERENCE_PROFILE,
    )?;
    Ok(Check {
        distinct_s1200,
        reconciled_retifications,
        remaining_remuneration,
        remaining_in_period,
        effective_records_sha256: format!("{:x}", fingerprint.finalize()),
        report,
    })
}
