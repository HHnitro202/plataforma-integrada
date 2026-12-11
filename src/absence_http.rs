//! Company-scoped documentary evidence, independent of payroll calculation.
mod repository;

use crate::{auth::Principal, esocial_http::loopback_browser_request};
use axum::{
    extract::{Query, State},
    middleware,
    routing::get,
    Extension, Json, Router,
};
use chrono::{Months, NaiveDate};
use serde::Deserialize;
use sqlx::PgPool;

pub fn routes<S: Clone + Send + Sync + 'static>(pool: PgPool) -> Router<S> {
    Router::new()
        .route("/api/esocial/afastamentos/evidencia", get(evidence))
        .route_layer(middleware::from_fn(loopback_browser_request))
        .with_state(pool)
}

#[derive(Deserialize)]
struct Filter {
    empresa: i64,
    vinculo: i64,
    competencia: String,
}

async fn evidence(
    State(pool): State<PgPool>,
    Extension(who): Extension<Principal>,
    Query(filter): Query<Filter>,
) -> crate::auth::Result<Json<serde_json::Value>> {
    who.company(&pool, "payroll.read", filter.empresa).await?;
    let first = NaiveDate::parse_from_str(&format!("{}-01", filter.competencia), "%Y-%m-%d")
        .ok()
        .filter(|date| date.format("%Y-%m").to_string() == filter.competencia)
        .ok_or(crate::auth::Error::Input)?;
    let next = first
        .checked_add_months(Months::new(1))
        .ok_or(crate::auth::Error::Input)?;
    let row = repository::load(
        &pool,
        filter.empresa,
        filter.vinculo,
        &filter.competencia,
        first,
        next,
    )
    .await?
    .ok_or(crate::auth::Error::Denied)?;
    Ok(Json(row))
}
