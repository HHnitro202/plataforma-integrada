pub(crate) mod configuration;
pub(crate) mod movements;
mod presentation;
pub(crate) mod repository;
#[cfg(test)]
mod workbook_check;

use crate::{
    auth::{self, Principal},
    consultation_period::{period_options, PeriodOptions},
    consultation_view::{ConsultationInput, ReportView},
    esocial_http::loopback_browser_request,
};
use axum::{
    extract::{rejection::JsonRejection, DefaultBodyLimit, Extension, State},
    http::{header, StatusCode},
    middleware,
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use chrono::{Months, NaiveDate};
use module_esocial::{business::is_month, consultation::*, model::Decimal};
use platform_core::identifier::{identifier_search_key, IdentifierKind};
use sqlx::PgPool;
use std::{collections::BTreeSet, sync::Arc};
use tokio::sync::Semaphore;

const PATH: &str = "/api/esocial/consulta";
struct Service {
    pool: PgPool,
    capacity: Arc<Semaphore>,
    export_capacity: Arc<Semaphore>,
}

pub fn routes<S: Clone + Send + Sync + 'static>(pool: PgPool) -> Router<S> {
    Router::new()
        .route("/api/esocial/consulta/empresas", get(companies))
        .route("/api/esocial/consulta/competencias", post(competences))
        .route(PATH, post(report))
        .route("/api/esocial/consulta/periodos", post(period_choices))
        .route("/api/esocial/consulta/tela", post(report_view))
        .route("/api/esocial/consulta/exportar/xlsx", post(export_xlsx))
        .layer(DefaultBodyLimit::max(64 * 1024))
        .route_layer(middleware::from_fn(loopback_browser_request))
        .with_state(Arc::new(Service {
            pool,
            capacity: Arc::new(Semaphore::new(3)),
            export_capacity: Arc::new(Semaphore::new(1)),
        }))
}

async fn companies(
    State(service): State<Arc<Service>>,
    Extension(who): Extension<Principal>,
) -> Result<Json<Vec<CompanyOption>>, Problem> {
    Ok(Json(
        repository::companies(
            &service.pool,
            &who.scope(&service.pool, "payroll.read").await?,
        )
        .await?,
    ))
}

#[derive(serde::Deserialize)]
struct CompanyRequest {
    company_id: i64,
}

async fn competences(
    State(service): State<Arc<Service>>,
    Extension(who): Extension<Principal>,
    data: Result<Json<CompanyRequest>, JsonRejection>,
) -> Result<Json<Vec<String>>, Problem> {
    let Json(input) = data.map_err(Problem::json)?;
    Ok(Json(
        company_periods(&service, &who, input.company_id).await?,
    ))
}

async fn period_choices(
    State(service): State<Arc<Service>>,
    Extension(who): Extension<Principal>,
    data: Result<Json<CompanyRequest>, JsonRejection>,
) -> Result<Json<PeriodOptions>, Problem> {
    let Json(input) = data.map_err(Problem::json)?;
    let months = company_periods(&service, &who, input.company_id).await?;
    Ok(Json(period_options(&months)))
}

async fn company_periods(
    service: &Service,
    who: &Principal,
    company_id: i64,
) -> Result<Vec<String>, Problem> {
    who.company(&service.pool, "payroll.read", company_id)
        .await?;
    Ok(repository::competences(&service.pool, company_id).await?)
}

async fn report(
    State(service): State<Arc<Service>>,
    Extension(who): Extension<Principal>,
    data: Result<Json<Query>, JsonRejection>,
) -> Result<Json<Report>, Problem> {
    let Json(query) = data.map_err(Problem::json)?;
    Ok(Json(
        load_report(&service, &who, query, |_, report, _| report).await?,
    ))
}

async fn report_view(
    State(service): State<Arc<Service>>,
    Extension(who): Extension<Principal>,
    data: Result<Json<ConsultationInput>, JsonRejection>,
) -> Result<Json<ReportView>, Problem> {
    let Json(input) = data.map_err(Problem::json)?;
    let query = parse_input(input)?;
    Ok(Json(
        load_report(&service, &who, query, presentation::report).await?,
    ))
}

async fn load_report<T: Send + 'static>(
    service: &Service,
    who: &Principal,
    mut query: Query,
    render: impl FnOnce(&Query, Report, Vec<AppliedMonth>) -> T + Send + 'static,
) -> Result<T, Problem> {
    who.company(&service.pool, "payroll.read", query.company_id)
        .await?;
    let periods = validate(&mut query)?;
    let capacity = service.capacity.clone().try_acquire_owned().map_err(|_| {
        Problem(
            StatusCode::TOO_MANY_REQUESTS,
            "Há consultas em andamento. Tente novamente.",
        )
    })?;
    let (input, worker_data, applied) =
        repository::snapshot(&service.pool, &query, &periods).await?;
    let result = tokio::task::spawn_blocking(move || {
        let _capacity = capacity;
        let mut result = calculate(&query, periods, input).map_err(|error| {
            if error.is::<TooManyRubrics>() {
                return Problem::input(
                    "Há rubricas demais para este intervalo. Reduza o período ou aplique filtros.",
                );
            }
            Problem(
                StatusCode::UNPROCESSABLE_ENTITY,
                "Os totais excedem a precisão suportada.",
            )
        })?;
        if query.worker.is_some() {
            let detail = result.detail.as_mut().ok_or(Problem::missing())?;
            detail.sources = worker_data.sources;
            detail.more_sources = worker_data.more_sources;
            detail.original_items = worker_data.original_items;
        }
        Ok::<_, Problem>(render(&query, result, applied))
    })
    .await
    .map_err(|_| Problem::unavailable())??;
    Ok(result)
}

async fn export_xlsx(
    State(service): State<Arc<Service>>,
    Extension(who): Extension<Principal>,
    data: Result<Json<ConsultationInput>, JsonRejection>,
) -> Result<Response, Problem> {
    let Json(input) = data.map_err(Problem::json)?;
    let mut query = parse_input(input)?;
    who.company(&service.pool, "payroll.export", query.company_id)
        .await?;
    query.page = 1;
    query.worker = None;
    let periods = validate(&mut query)?;
    let permit = service
        .export_capacity
        .clone()
        .try_acquire_owned()
        .map_err(|_| {
            Problem(
                StatusCode::TOO_MANY_REQUESTS,
                "Já há uma exportação em andamento. Tente novamente.",
            )
        })?;
    let (input, registration) =
        repository::export_snapshot(&service.pool, &query, &periods).await?;
    let filename = format!(
        "horas-extras-empresa-{}-{}-{}.xlsx",
        query.company_id, query.first, query.last
    );
    let company_id = query.company_id;
    let timestamp = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let bytes = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        let report = calculate_all(&query, periods, input)?;
        let metadata = crate::consultation_export::Metadata {
            timestamp,
            employer_kind: registration.employer_kind,
            employer_number: registration.employer_number,
            cnpj: registration.cnpj,
            establishments: registration.establishments,
        };
        crate::consultation_export::xlsx(&query, &report, metadata)
    })
    .await
    .map_err(|_| Problem::unavailable())?
    .map_err(|error| {
        if error.is::<crate::consultation_export::ExportLimit>() || error.is::<TooManyRubrics>() {
            Problem::input("A exportação é grande demais. Reduza o período ou aplique filtros.")
        } else {
            Problem(
                StatusCode::UNPROCESSABLE_ENTITY,
                "Não foi possível gerar uma planilha consistente com os totais desta consulta.",
            )
        }
    })?;
    let mut tx = auth::transaction::begin(&service.pool).await?;
    who.guard(&mut tx, None).await?;
    who.company_tx(&mut tx, "payroll.export", company_id)
        .await?;
    auth::audit_change(
        &mut tx,
        &who,
        "export_xlsx",
        "report",
        None,
        Some(company_id),
        None,
    )
    .await?;
    tx.commit().await?;
    Ok((
        [
            (
                header::CONTENT_TYPE,
                "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet".to_owned(),
            ),
            (
                header::CONTENT_DISPOSITION,
                format!("attachment; filename=\"{filename}\""),
            ),
            (header::CACHE_CONTROL, "no-store".to_owned()),
        ],
        bytes,
    )
        .into_response())
}

fn parse_input(input: ConsultationInput) -> Result<Query, Problem> {
    let ConsultationInput {
        mut query,
        percentage_input,
    } = input;
    if let Some(text) = percentage_input {
        let invalid = || Problem::input("Informe um percentual de zero a 100%.");
        if text.len() > 24 || query.rate.is_some() {
            return Err(invalid());
        }
        let text = text.trim();
        if !text.is_empty() {
            let percentage = Decimal::from_str_exact(&text.replace(',', "."))
                .map_err(|_| invalid())?
                .normalize();
            if percentage.is_sign_negative() || percentage > 100.into() {
                return Err(invalid());
            }
            query.rate = Some(
                Decimal::try_from_i128_with_scale(percentage.mantissa(), percentage.scale() + 2)
                    .map_err(|_| invalid())?,
            );
        }
    }
    Ok(query)
}

fn validate(query: &mut Query) -> Result<Vec<String>, Problem> {
    if query.company_id <= 0
        || !is_month(&query.first)
        || !is_month(&query.last)
        || query.first > query.last
    {
        return Err(Problem::input(
            "Selecione uma empresa e um intervalo de competências válido.",
        ));
    }
    let mut date = NaiveDate::parse_from_str(&format!("{}-01", query.first), "%Y-%m-%d")
        .map_err(|_| Problem::input("Competência inválida."))?;
    let mut periods = vec![];
    loop {
        let period = date.format("%Y-%m").to_string();
        periods.push(period.clone());
        if periods.len() > crate::consultation_period::MAX_MONTHS {
            return Err(Problem::input(
                "Selecione um intervalo de até 60 competências.",
            ));
        }
        if period == query.last {
            break;
        }
        date = date
            .checked_add_months(Months::new(1))
            .ok_or(Problem::input("Competência inválida."))?;
    }
    if query.name.len() > 300 || query.matricula.len() > 30 || query.cpf.len() > 40 {
        return Err(Problem::input("Um dos filtros excede o tamanho permitido."));
    }
    query.name = query.name.trim().to_lowercase();
    query.matricula = query.matricula.trim().to_lowercase();
    if !query.cpf.trim().is_empty() {
        query.cpf = identifier_search_key(&query.cpf)
            .filter(|key| key.len() <= 11 && key.bytes().all(|byte| byte.is_ascii_digit()))
            .ok_or(Problem::input(
                "Informe apenas os dígitos do CPF ou seu formato usual.",
            ))?;
    } else {
        query.cpf.clear();
    }
    if let Some(worker) = query.worker.as_mut() {
        worker.cpf = IdentifierKind::Cpf
            .normalize(&worker.cpf)
            .ok_or(Problem::missing())?;
        match (&worker.contract, query.group) {
            (None, GroupBy::Person) => {}
            (Some(ContractKey::Registered(id)), GroupBy::Relationship) if *id > 0 => {}
            (Some(ContractKey::Unregistered(matricula)), GroupBy::Relationship)
                if matricula.as_ref().is_none_or(|value| value.len() <= 128) => {}
            (Some(ContractKey::SourceGroup(group)), GroupBy::Relationship)
                if group.split_once(':').is_some_and(|(hash, group)| {
                    hash.len() == 64
                        && hash.bytes().all(|byte| byte.is_ascii_hexdigit())
                        && group.parse::<i32>().is_ok()
                }) => {}
            _ => return Err(Problem::missing()),
        }
    }
    if query
        .rate
        .is_some_and(|rate| rate.is_sign_negative() || rate > 1.into())
    {
        return Err(Problem::input("Informe um percentual de zero a 100%."));
    }
    if query.overrides.len() > 512
        || query.overrides.iter().any(|rule| {
            rule.rubric.code.is_empty()
                || rule.rubric.code.len() > 128
                || rule
                    .rubric
                    .table
                    .as_ref()
                    .is_some_and(|table| table.len() > 128)
        })
        || query
            .overrides
            .iter()
            .map(|rule| &rule.rubric)
            .collect::<BTreeSet<_>>()
            .len()
            != query.overrides.len()
    {
        return Err(Problem::input(
            "Os ajustes de rubricas são inválidos ou excedem o limite.",
        ));
    }
    Ok(periods)
}

#[derive(Debug)]
pub(super) struct Problem(StatusCode, &'static str);
impl Problem {
    fn input(message: &'static str) -> Self {
        Self(StatusCode::BAD_REQUEST, message)
    }
    fn missing() -> Self {
        Self(
            StatusCode::NOT_FOUND,
            "Empresa ou trabalhador não encontrado nesta consulta.",
        )
    }
    fn unavailable() -> Self {
        Self(
            StatusCode::SERVICE_UNAVAILABLE,
            "A consulta está indisponível. Confira se o banco está atualizado.",
        )
    }
    fn too_large() -> Self {
        Self::input("O resultado excede o limite da consulta. Reduza o intervalo ou use filtros mais específicos.")
    }
    pub(crate) fn is_capacity(&self) -> bool {
        self.1 == Self::too_large().1
    }

    fn json(error: JsonRejection) -> Self {
        Self(
            error.status(),
            "Não foi possível ler os filtros da consulta.",
        )
    }
}
impl From<sqlx::Error> for Problem {
    fn from(error: sqlx::Error) -> Self {
        if let Some((status, message)) = crate::auth::mutation_error(&error) {
            return Self(status, message);
        }
        Self::unavailable()
    }
}
impl IntoResponse for Problem {
    fn into_response(self) -> Response {
        (self.0, Json(serde_json::json!({"message": self.1}))).into_response()
    }
}

impl From<auth::Error> for Problem {
    fn from(error: auth::Error) -> Self {
        match error {
            auth::Error::Database(error) => error.into(),
            auth::Error::Session => Self(
                StatusCode::UNAUTHORIZED,
                "Sua sessão terminou. Entre novamente para continuar.",
            ),
            auth::Error::Denied => {
                Self(StatusCode::FORBIDDEN, "Você não tem acesso a esta empresa.")
            }
            _ => Self::unavailable(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_browser_percentage_on_the_server_and_preserves_fraction_api() {
        let browser = |text: &str| ConsultationInput {
            query: Query::default(),
            percentage_input: Some(text.into()),
        };
        assert_eq!(
            parse_input(browser("4,5")).unwrap().rate,
            Some(Decimal::new(45, 3))
        );
        assert_eq!(parse_input(browser("0")).unwrap().rate, Some(Decimal::ZERO));
        assert_eq!(
            parse_input(browser("100")).unwrap().rate,
            Some(Decimal::ONE)
        );
        assert_eq!(parse_input(browser(" ")).unwrap().rate, None);
        for text in [
            "100,01",
            "-0,01",
            "4,5%",
            "4,5.1",
            "1234567890123456789012345",
        ] {
            assert!(parse_input(browser(text)).is_err());
        }
        let mut api = ConsultationInput {
            query: Query {
                rate: Some(Decimal::new(27, 3)),
                ..Query::default()
            },
            percentage_input: None,
        };
        assert_eq!(parse_input(api.clone()).unwrap().rate, api.query.rate);
        api.percentage_input = Some("4,5".into());
        assert!(parse_input(api).is_err());
    }

    #[test]
    fn keeps_wire_rate_and_applies_the_effective_reference_rate() {
        let mut query = Query {
            company_id: 1,
            first: "2028-01".into(),
            last: "2028-09".into(),
            reference_profile: true,
            ..Query::default()
        };
        validate(&mut query).unwrap();
        assert_eq!(query.rate, None);
        assert_eq!(effective_rate(&query), Some(Decimal::new(45, 3)));
        query.rate = Some(Decimal::ZERO);
        validate(&mut query).unwrap();
        assert_eq!(effective_rate(&query), Some(Decimal::ZERO));
    }
}
