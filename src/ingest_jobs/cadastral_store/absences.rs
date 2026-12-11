//! Publish documentary intervals without creating or changing registry links.
use super::Issues;
use anyhow::Result;
use module_esocial::{
    business::{Authority, Decision, Kind},
    cadastral::{self, EventType, Evidence},
};
use sqlx::{PgConnection, Postgres, QueryBuilder};
use std::collections::BTreeMap;

pub(super) async fn project<'a>(
    conn: &mut PgConnection,
    evidence: &'a [Evidence],
    companies: &[Option<i64>],
    decisions: &BTreeMap<&str, &Decision>,
    issues: &mut Issues<'a>,
) -> Result<()> {
    let hashes: Vec<_> = evidence
        .iter()
        .filter(|e| e.event == EventType::Absence)
        .map(|e| e.header.xml_hash.as_str())
        .collect();
    if hashes.is_empty() {
        return Ok(());
    }
    sqlx::query("DELETE FROM esocial.absence_periods WHERE start_document=ANY($1)")
        .bind(hashes)
        .execute(&mut *conn)
        .await?;
    let mut links = BTreeMap::<((i64, &str, &str), &Authority), Vec<&Evidence>>::new();
    for (event, company) in evidence.iter().zip(companies) {
        let hash = event.header.xml_hash.as_str();
        let Some(authority) = event.header.authority.as_ref() else {
            continue;
        };
        if event.event != EventType::Absence
            || event.header.kind == Kind::Exclusion
            || authority.environment != "1"
            || decisions[hash].state != "effective"
        {
            continue;
        }
        match (
            company,
            event.header.cpf.as_deref(),
            event.matricula.as_deref(),
        ) {
            (Some(company), Some(cpf), Some(matricula)) => links
                .entry(((*company, cpf, matricula), authority))
                .or_default()
                .push(event),
            (None, _, _) => {
                issues.insert((hash, "company_unresolved"));
            }
            _ => {
                issues.insert((hash, "absence_unresolved_link"));
            }
        }
    }
    let keys = links.keys().map(|(identity, _)| identity);
    let rows: Vec<(i64, String, String, i64)> = sqlx::query_as(
        "SELECT r.company_id,p.cpf,r.matricula,r.id
         FROM unnest($1::bigint[],$2::text[],$3::text[]) k(company_id,cpf,matricula)
         JOIN esocial.employment_relationships r ON r.company_id=k.company_id
            AND r.matricula=k.matricula AND NOT r.cadastral_inactive
         JOIN core.people p ON p.id=r.person_id AND p.cpf=k.cpf",
    )
    .bind(keys.clone().map(|key| key.0).collect::<Vec<_>>())
    .bind(keys.clone().map(|key| key.1).collect::<Vec<_>>())
    .bind(keys.map(|key| key.2).collect::<Vec<_>>())
    .fetch_all(&mut *conn)
    .await?;
    let ids: BTreeMap<_, _> = rows
        .iter()
        .map(|(id, cpf, matricula, relationship)| {
            ((*id, cpf.as_str(), matricula.as_str()), *relationship)
        })
        .collect();
    let mut intervals = Vec::new();
    for ((key, _), events) in links {
        let Some(&relationship) = ids.get(&key) else {
            issues.extend(
                events
                    .iter()
                    .map(|e| (e.header.xml_hash.as_str(), "absence_unresolved_link")),
            );
            continue;
        };
        let (periods, unresolved) = cadastral::reconcile_periods(&events);
        issues.extend(unresolved);
        intervals.extend(periods.into_iter().map(|period| (relationship, period)));
    }
    for batch in intervals.chunks(256) {
        let mut query = QueryBuilder::<Postgres>::new(
            "INSERT INTO esocial.absence_periods (relationship_id,start_document,end_document,starts_on,ends_on) ");
        query.push_values(batch, |mut row, (relationship, period)| {
            row.push_bind(relationship)
                .push_bind(period.start_document)
                .push_bind(period.end_document)
                .push_bind(period.start)
                .push_bind(period.end);
        });
        query.build().execute(&mut *conn).await?;
    }
    Ok(())
}
