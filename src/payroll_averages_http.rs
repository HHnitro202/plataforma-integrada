//! Company-scoped period and competence review for payroll averages.
mod repository;

use crate::{auth, esocial_http::loopback_browser_request};
use axum::{
    extract::{rejection::QueryRejection, Query, State},
    middleware,
    routing::get,
    Extension, Json, Router,
};
use chrono::NaiveDate;
use module_esocial::payroll_averages::{self, Assessment, CalculationWindow, ReviewPolicy};
use serde::{Deserialize, Serialize};
use sqlx::PgPool;

pub fn routes<S: Clone + Send + Sync + 'static>(pool: PgPool) -> Router<S> {
    Router::new()
        .route("/api/esocial/medias/periodos", get(periods))
        .route_layer(middleware::from_fn(loopback_browser_request))
        .with_state(pool)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Input {
    empresa: i64,
    vinculo: i64,
    referencia: NaiveDate,
    inicio_calculo: NaiveDate,
    fim_calculo: NaiveDate,
    politica: ReviewPolicy,
}

#[derive(Serialize)]
struct Review {
    empresa: i64,
    vinculo: i64,
    #[serde(flatten)]
    assessment: Assessment,
}

async fn periods(
    State(pool): State<PgPool>,
    Extension(principal): Extension<auth::Principal>,
    input: Result<Query<Input>, QueryRejection>,
) -> auth::Result<Json<Review>> {
    let Query(input) = input.map_err(|_| auth::Error::Input)?;
    let window = CalculationWindow::new(input.inicio_calculo, input.fim_calculo)
        .filter(|_| CalculationWindow::supported_date(input.referencia))
        .ok_or(auth::Error::Input)?;
    let (employment, evidence) = repository::load(
        &pool,
        &principal,
        input.empresa,
        input.vinculo,
        window,
        input.referencia,
    )
    .await?;
    let assessment = payroll_averages::assess(
        window,
        input.referencia,
        employment,
        input.politica,
        &evidence,
    );
    principal
        .company(&pool, "payroll.read", input.empresa)
        .await?;
    Ok(Json(Review {
        empresa: input.empresa,
        vinculo: input.vinculo,
        assessment,
    }))
}
