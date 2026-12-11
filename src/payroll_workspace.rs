mod confirmation;
mod repository;
mod revisions;

use crate::{
    auth::{self, Principal},
    esocial_http::loopback_browser_request,
};
use axum::{
    extract::{
        rejection::{JsonRejection, QueryRejection},
        Query, State,
    },
    http::StatusCode,
    middleware,
    response::{IntoResponse, Response},
    routing::{get, post},
    Extension, Json, Router,
};
use chrono::NaiveDate;
use module_esocial::{
    consultation::RuleSelection,
    payroll_averages::{CalculationWindow, CalendarMonth},
    payroll_review::{Batch, Choices, Consult, Divisor, Draft, Save, Versioned, Window, MAX_LINKS},
};
use serde::Deserialize;
use sqlx::PgPool;
use std::collections::BTreeSet;

pub(crate) const SAVE_PERMISSION: &str = "relationships.resolve";

pub fn routes<S: Clone + Send + Sync + 'static>(pool: PgPool) -> Router<S> {
    Router::new()
        .route("/api/esocial/medias/vinculos", get(choices))
        .route("/api/esocial/medias/conferir", post(consult))
        .route("/api/esocial/medias/revisao", post(save))
        .route_layer(middleware::from_fn(loopback_browser_request))
        .with_state(pool)
}

#[derive(Deserialize)]
struct Search {
    empresa: i64,
    #[serde(default)]
    busca: String,
    #[serde(default)]
    pagina: u32,
}

async fn choices(
    State(pool): State<PgPool>,
    Extension(principal): Extension<Principal>,
    search: Result<Query<Search>, QueryRejection>,
) -> Result<Json<Choices>, Problem> {
    let Query(search) = search.map_err(|_| Problem::Input)?;
    if search.busca.chars().count() > 120 {
        return Err(Problem::Input);
    }
    principal
        .company(&pool, "payroll.read", search.empresa)
        .await?;
    let company = search.empresa;
    let choices = repository::choices(&pool, search).await?;
    principal.company(&pool, "payroll.read", company).await?;
    Ok(Json(choices))
}

async fn consult(
    State(pool): State<PgPool>,
    Extension(principal): Extension<Principal>,
    form: Result<Json<Consult>, JsonRejection>,
) -> Result<Json<Batch>, Problem> {
    let Json(form) = form.map_err(|_| Problem::Input)?;
    let mut scope = Scope::new(form.janela)?;
    scope.configuration = form.configuracao;
    let ids: Vec<_> = form.vinculos.iter().map(|row| row.vinculo).collect();
    if ids.len() > MAX_LINKS || ids.iter().collect::<BTreeSet<_>>().len() != ids.len() {
        return Err(Problem::Input);
    }
    for draft in form
        .vinculos
        .iter()
        .filter_map(|item| item.rascunho.as_ref())
    {
        scope.validate_draft(draft)?;
    }
    let reviews = repository::consult(&pool, &principal, &scope, form.vinculos, &ids).await?;
    principal
        .company(&pool, "payroll.read", scope.window.empresa)
        .await?;
    Ok(Json(reviews))
}

async fn save(
    State(pool): State<PgPool>,
    Extension(principal): Extension<Principal>,
    form: Result<Json<Save>, JsonRejection>,
) -> Result<Json<Versioned>, Problem> {
    let Json(save) = form.map_err(|_| Problem::Input)?;
    let mut scope = Scope::new(save.janela.clone())?;
    scope.configuration = save.configuracao;
    let reason = save.justificativa.trim();
    if !(1..=1000).contains(&reason.chars().count()) || save.versao < 0 {
        return Err(Problem::Input);
    }
    scope.validate_draft(&save.estado)?;
    Ok(Json(
        revisions::save(&pool, &principal, &scope, &save, reason).await?,
    ))
}

struct Scope {
    window: Window,
    configuration: RuleSelection,
    reference: NaiveDate,
    calculation: CalculationWindow,
    months: Vec<CalendarMonth>,
    labels: Vec<String>,
}

impl Scope {
    fn new(window: Window) -> Result<Self, Problem> {
        let parse = |value: &str| {
            value
                .parse::<NaiveDate>()
                .ok()
                .filter(|date| CalculationWindow::supported_date(*date))
                .ok_or(Problem::Input)
        };
        let reference = parse(&window.referencia)?;
        let calculation =
            CalculationWindow::new(parse(&window.inicio_calculo)?, parse(&window.fim_calculo)?)
                .ok_or(Problem::Input)?;
        let mut months = calculation.months();
        let labels = months.iter().map(|month| month.competence()).collect();
        let anchor = CalendarMonth::containing(reference);
        if !months.contains(&anchor) {
            months.push(anchor);
        }
        Ok(Self {
            window,
            configuration: RuleSelection::default(),
            reference,
            calculation,
            months,
            labels,
        })
    }

    fn validate_draft(&self, draft: &Draft) -> Result<(), Problem> {
        if draft
            .competencias
            .keys()
            .any(|month| !self.labels.contains(month))
            || matches!(draft.divisor, Divisor::Fixo(value) if value.is_sign_negative())
        {
            return Err(Problem::Input);
        }
        Ok(())
    }
}

enum Problem {
    Auth(auth::Error),
    Input,
    Conflict,
    Configuration,
    Reconfirm(&'static str),
    Capacity,
    Calculation,
}

impl From<auth::Error> for Problem {
    fn from(value: auth::Error) -> Self {
        Self::Auth(value)
    }
}

impl From<sqlx::Error> for Problem {
    fn from(value: sqlx::Error) -> Self {
        Self::Auth(value.into())
    }
}

impl IntoResponse for Problem {
    fn into_response(self) -> Response {
        let (status, message) = match self {
            Self::Auth(error) => return error.into_response(),
            Self::Input => (StatusCode::BAD_REQUEST, "Confira as datas, os vínculos, o divisor e a justificativa."),
            Self::Reconfirm(message) => (StatusCode::CONFLICT, message),
            Self::Configuration => (StatusCode::BAD_REQUEST, "Selecione um catálogo e um perfil disponíveis."),
            Self::Conflict => (StatusCode::CONFLICT, "Outra sessão salvou esta revisão. Seu rascunho continua disponível. Recarregue a revisão para conferir a versão salva."),
            Self::Capacity => (StatusCode::UNPROCESSABLE_ENTITY, "O lote contém muitos lançamentos. Reduza a quantidade de vínculos ou a janela."),
            Self::Calculation => (StatusCode::UNPROCESSABLE_ENTITY, "Não foi possível representar o resultado com a precisão disponível."),
        };
        (status, Json(serde_json::json!({ "message": message }))).into_response()
    }
}
