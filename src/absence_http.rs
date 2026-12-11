//! Company-scoped documentary evidence, independent of payroll calculation.
pub(crate) mod repository;

use crate::{auth::Principal, esocial_http::loopback_browser_request};
use axum::{
    extract::{Query, State},
    middleware,
    routing::get,
    Extension, Json, Router,
};
use chrono::NaiveDate;
use module_esocial::payroll_averages::{CalculationWindow, CalendarMonth};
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
        .filter(|date| {
            CalculationWindow::supported_date(*date)
                && date.format("%Y-%m").to_string() == filter.competencia
        })
        .ok_or(crate::auth::Error::Input)?;
    let mut conn = pool.acquire().await?;
    let rows = repository::load(
        &mut conn,
        filter.empresa,
        filter.vinculo,
        &[CalendarMonth::containing(first)],
    )
    .await?;
    rows.into_iter()
        .next()
        .map(Json)
        .ok_or(crate::auth::Error::Denied)
}
