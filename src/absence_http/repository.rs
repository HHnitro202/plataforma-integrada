use module_esocial::payroll_averages::CalendarMonth;
use serde::de::DeserializeOwned;
use sqlx::{types::Json, PgConnection};

pub(crate) async fn load<T: DeserializeOwned + Send + Unpin + 'static>(
    conn: &mut PgConnection,
    company: i64,
    relationship: i64,
    months: &[CalendarMonth],
) -> sqlx::Result<Vec<T>> {
    let labels = months
        .iter()
        .map(|month| month.competence())
        .collect::<Vec<_>>();
    let first_days = months
        .iter()
        .map(|month| month.dates().inicio)
        .collect::<Vec<_>>();
    let last_days = months
        .iter()
        .map(|month| month.dates().fim)
        .collect::<Vec<_>>();
    let rows = sqlx::query_scalar::<_, Json<T>>(include_str!("evidence.sql"))
        .bind(company)
        .bind(relationship)
        .bind(labels)
        .bind(first_days)
        .bind(last_days)
        .fetch_all(conn)
        .await?;
    Ok(rows.into_iter().map(|row| row.0).collect())
}
