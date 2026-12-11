use chrono::NaiveDate;
use serde_json::Value;
use sqlx::PgPool;

pub(super) async fn load(
    pool: &PgPool,
    company: i64,
    relationship: i64,
    month: &str,
    first: NaiveDate,
    next: NaiveDate,
) -> sqlx::Result<Option<Value>> {
    sqlx::query_scalar(include_str!("evidence.sql"))
        .bind(company)
        .bind(relationship)
        .bind(month)
        .bind(first)
        .bind(next)
        .fetch_optional(pool)
        .await
}
