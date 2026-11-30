//! Axum transport for the in-memory eSocial service.
pub(crate) mod local;

use crate::esocial::{ApiProblem, LocalFiles, FILES_ENDPOINT, PREVIEW_ENDPOINT, REQUEST_HEADER};
use anyhow::{ensure, Context};
use axum::{
    extract::{
        multipart::{Field, MultipartError, MultipartRejection},
        DefaultBodyLimit, Multipart, Request, State,
    },
    http::{header, uri::Authority, HeaderValue, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use local::LocalDirectory;
use module_esocial::{
    model::{ErrorCode, PayrollPreview, ProcessingRequest},
    payroll::{parse_percentage, process, ProcessingError, REFERENCE_PROFILE},
    MAX_ARCHIVE_BYTES,
};
use std::{io::Cursor, net::IpAddr, path::PathBuf, sync::Arc, time::Duration};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

const DEFAULT_UPLOAD_BYTES: usize = 32 * 1024 * 1024;
const DEFAULT_CONCURRENT: usize = 2;
const MULTIPART_OVERHEAD: usize = 16 * 1024;
const FIELD_BYTES: usize = 256;
const UPLOAD_TIMEOUT: Duration = Duration::from_secs(30);

pub struct ImportConfig {
    directory: Option<PathBuf>,
    upload_bytes: usize,
    concurrency: usize,
}

impl ImportConfig {
    pub fn new(
        directory: Option<PathBuf>,
        upload_bytes: usize,
        concurrency: usize,
    ) -> anyhow::Result<Self> {
        ensure!(
            (1..=MAX_ARCHIVE_BYTES as usize).contains(&upload_bytes),
            "ESOCIAL_UPLOAD_MAX_BYTES must be between 1 and {MAX_ARCHIVE_BYTES}"
        );
        ensure!(
            (1..=8).contains(&concurrency),
            "ESOCIAL_MAX_CONCURRENT must be between 1 and 8"
        );
        let directory = directory.map(std::path::absolute).transpose()?;
        Ok(Self {
            directory,
            upload_bytes,
            concurrency,
        })
    }

    pub fn from_env() -> anyhow::Result<Self> {
        let directory = crate::config::setting("ESOCIAL_IMPORT_DIR")?
            .filter(|value| !value.trim().is_empty())
            .map(PathBuf::from);
        Self::new(
            directory,
            configured_limit("ESOCIAL_UPLOAD_MAX_BYTES", DEFAULT_UPLOAD_BYTES)?,
            configured_limit("ESOCIAL_MAX_CONCURRENT", DEFAULT_CONCURRENT)?,
        )
    }
}

fn configured_limit(name: &'static str, fallback: usize) -> anyhow::Result<usize> {
    crate::config::setting(name)?
        .filter(|value| !value.trim().is_empty())
        .map(|value| {
            value
                .parse()
                .with_context(|| format!("{name} must be an integer"))
        })
        .transpose()
        .map(|limit| limit.unwrap_or(fallback))
}

struct ImportState {
    local: Option<PathBuf>,
    upload_bytes: usize,
    workers: Arc<Semaphore>,
}

impl ImportState {
    fn directory(&self) -> ApiResult<LocalDirectory> {
        let path = self.local.as_ref().ok_or(ErrorCode::LocalDisabled)?;
        LocalDirectory::open(path).map_err(|_| ErrorCode::LocalUnavailable.into())
    }

    fn permit(&self) -> ApiResult<OwnedSemaphorePermit> {
        self.workers
            .clone()
            .try_acquire_owned()
            .map_err(|_| ErrorCode::Busy.into())
    }
}

pub fn routes<S: Clone + Send + Sync + 'static>(config: ImportConfig) -> Router<S> {
    let state = Arc::new(ImportState {
        local: config.directory,
        upload_bytes: config.upload_bytes,
        workers: Arc::new(Semaphore::new(config.concurrency)),
    });
    Router::new()
        .route(FILES_ENDPOINT, get(list_files))
        .route(
            PREVIEW_ENDPOINT,
            post(preview).layer(DefaultBodyLimit::max(
                config.upload_bytes + MULTIPART_OVERHEAD,
            )),
        )
        .route_layer(middleware::from_fn(loopback_browser_request))
        .with_state(state)
}

pub(crate) async fn loopback_browser_request(request: Request, next: Next) -> Response {
    let authority = request.uri().authority().cloned().or_else(|| {
        request
            .headers()
            .get(header::HOST)?
            .to_str()
            .ok()?
            .parse::<Authority>()
            .ok()
    });
    let loopback = authority.as_ref().is_some_and(|authority| {
        let host = authority.host().trim_matches(['[', ']']);
        host.eq_ignore_ascii_case("localhost")
            || host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
    });
    let browser_request = request
        .headers()
        .get(REQUEST_HEADER)
        .is_some_and(|value| value == "1");
    let same_origin = request
        .headers()
        .get("sec-fetch-site")
        .is_none_or(|value| value == "same-origin");
    let mut response = if (loopback
        || request
            .extensions()
            .get::<crate::auth::VerifiedOrigin>()
            .is_some())
        && browser_request
        && same_origin
    {
        next.run(request).await
    } else {
        ApiError(ErrorCode::RequestOrigin).into_response()
    };
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

async fn list_files(State(state): State<Arc<ImportState>>) -> ApiResult<Json<LocalFiles>> {
    if state.local.is_none() {
        return Ok(Json(LocalFiles {
            enabled: false,
            files: Vec::new(),
        }));
    }
    let permit = state.permit()?;
    let files = blocking(permit, move || state.directory()?.files()).await?;
    Ok(Json(LocalFiles {
        enabled: true,
        files,
    }))
}

async fn preview(
    State(state): State<Arc<ImportState>>,
    multipart: Result<Multipart, MultipartRejection>,
) -> ApiResult<Json<PayrollPreview>> {
    let mut multipart = multipart.map_err(|_| ErrorCode::InvalidRequest)?;
    let permit = state.permit()?;
    let parts = tokio::time::timeout(
        UPLOAD_TIMEOUT,
        read_parts(&mut multipart, state.upload_bytes),
    )
    .await
    .map_err(|_| ErrorCode::Timeout)??;
    let request = ProcessingRequest {
        competence: parts.competence.unwrap_or_default(),
        matricula: parts.matricula.unwrap_or_default(),
        additional_rate: parse_percentage(parts.percentage.as_deref()).map_err(processing_error)?,
    };
    let result = blocking(permit, move || {
        let result = match (parts.file, parts.local_file) {
            (Some(file), None) if !file.is_empty() => {
                process(Cursor::new(file), &request, REFERENCE_PROFILE)
            }
            (None, Some(id)) => process(state.directory()?.file(&id)?, &request, REFERENCE_PROFILE),
            _ => return Err(ErrorCode::InvalidRequest.into()),
        };
        result.map_err(processing_error)
    })
    .await?;
    Ok(Json(result))
}

async fn blocking<T: Send + 'static>(
    permit: OwnedSemaphorePermit,
    operation: impl FnOnce() -> ApiResult<T> + Send + 'static,
) -> ApiResult<T> {
    // Keep the permit alive if the client disconnects while processing is underway.
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        operation()
    })
    .await
    .map_err(|_| ErrorCode::Internal)?
}

#[derive(Default)]
struct Parts {
    file: Option<Vec<u8>>,
    local_file: Option<String>,
    competence: Option<String>,
    matricula: Option<String>,
    percentage: Option<String>,
}

async fn read_parts(multipart: &mut Multipart, upload_bytes: usize) -> ApiResult<Parts> {
    let mut parts = Parts::default();
    while let Some(field) = multipart.next_field().await.map_err(multipart_error)? {
        let target = match field.name() {
            Some("file") if parts.file.is_none() => {
                parts.file = Some(read_field(field, upload_bytes, ErrorCode::UploadLimit).await?);
                continue;
            }
            Some("local_file") => &mut parts.local_file,
            Some("competence") => &mut parts.competence,
            Some("matricula") => &mut parts.matricula,
            Some("additional_percentage") => &mut parts.percentage,
            _ => return Err(ErrorCode::InvalidRequest.into()),
        };
        if target.is_some() {
            return Err(ErrorCode::InvalidRequest.into());
        }
        let value = read_field(field, FIELD_BYTES, ErrorCode::InvalidRequest).await?;
        *target = Some(String::from_utf8(value).map_err(|_| ErrorCode::InvalidRequest)?);
    }
    Ok(parts)
}

async fn read_field(mut field: Field<'_>, limit: usize, error: ErrorCode) -> ApiResult<Vec<u8>> {
    let mut data = Vec::new();
    while let Some(chunk) = field.chunk().await.map_err(multipart_error)? {
        if chunk.len() > limit - data.len() {
            return Err(error.into());
        }
        data.extend_from_slice(&chunk);
    }
    Ok(data)
}

fn multipart_error(error: MultipartError) -> ApiError {
    if error.status() == StatusCode::PAYLOAD_TOO_LARGE {
        ErrorCode::UploadLimit.into()
    } else {
        ErrorCode::InvalidRequest.into()
    }
}

fn processing_error(error: anyhow::Error) -> ApiError {
    error
        .downcast_ref::<ProcessingError>()
        .map_or(ErrorCode::Internal, |error| error.code)
        .into()
}

pub(crate) type ApiResult<T> = Result<T, ApiError>;

pub(crate) struct ApiError(ErrorCode);

impl From<ErrorCode> for ApiError {
    fn from(code: ErrorCode) -> Self {
        Self(code)
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        use ErrorCode::*;
        let (status, message) = match self.0 {
            InvalidArchive => (StatusCode::UNPROCESSABLE_ENTITY, "O arquivo ZIP está inválido ou danificado."),
            InvalidXml => (StatusCode::UNPROCESSABLE_ENTITY, "O XML está inválido ou não é um documento eSocial."),
            UnsupportedFormat => (StatusCode::UNPROCESSABLE_ENTITY, "Selecione um arquivo ZIP ou XML do eSocial."),
            MissingCompetence => (StatusCode::UNPROCESSABLE_ENTITY, "Informe uma competência que conste no arquivo como remuneração mensal S-1200."),
            InvalidCompetence => (StatusCode::UNPROCESSABLE_ENTITY, "Informe a competência no formato AAAA-MM."),
            MissingEmployee => (StatusCode::UNPROCESSABLE_ENTITY, "Nenhuma remuneração foi encontrada para a matrícula informada nessa competência."),
            AmbiguousSelection => (StatusCode::CONFLICT, "A matrícula corresponde a mais de um empregador ou trabalhador nessa competência."),
            ConflictingEvents => (StatusCode::CONFLICT, "O arquivo contém eventos S-1200 conflitantes para essa seleção."),
            UnsupportedRetification => (StatusCode::CONFLICT, "Uma retificação S-1200 impede o cálculo para essa seleção."),
            RelevantExclusion => (StatusCode::CONFLICT, "Uma exclusão S-3000 impede o cálculo para essa seleção."),
            InvalidRemuneration => (StatusCode::UNPROCESSABLE_ENTITY, "Os dados de remuneração ou o recibo estão ausentes, inválidos ou fora da precisão suportada."),
            InvalidRate => (StatusCode::UNPROCESSABLE_ENTITY, "Informe um percentual adicional válido, maior ou igual a zero."),
            ArchiveLimit => (StatusCode::PAYLOAD_TOO_LARGE, "O arquivo excede os limites de tamanho, expansão, entradas ou níveis de compactação."),
            UploadLimit => (StatusCode::PAYLOAD_TOO_LARGE, "O arquivo excede o tamanho máximo permitido para envio."),
            InvalidRequest => (StatusCode::BAD_REQUEST, "Selecione um único arquivo e confira os dados do formulário."),
            LocalDisabled => (StatusCode::NOT_FOUND, "A importação pelo servidor está desativada."),
            LocalUnavailable => (StatusCode::SERVICE_UNAVAILABLE, "A pasta de importação do servidor está indisponível."),
            LocalFileUnavailable => (StatusCode::NOT_FOUND, "O arquivo selecionado está indisponível na pasta de importação."),
            Busy => (StatusCode::TOO_MANY_REQUESTS, "Há importações em andamento. Tente novamente em instantes."),
            Timeout => (StatusCode::REQUEST_TIMEOUT, "O envio demorou demais. Tente novamente."),
            RequestOrigin => (StatusCode::FORBIDDEN, "A solicitação deve partir da interface local da plataforma."),
            Internal => (StatusCode::INTERNAL_SERVER_ERROR, "Não foi possível processar o arquivo."),
        };
        (
            status,
            Json(ApiProblem {
                code: self.0,
                message: message.into(),
            }),
        )
            .into_response()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn keeps_blocking_capacity_reserved_after_client_cancellation() {
        let slots = Arc::new(Semaphore::new(1));
        let permit = slots.clone().try_acquire_owned().unwrap();
        let (started, beginning) = tokio::sync::oneshot::channel();
        let (finish, ending) = std::sync::mpsc::channel();
        let request = tokio::spawn(blocking(permit, move || {
            started.send(()).unwrap();
            ending.recv().unwrap();
            Ok(())
        }));
        beginning.await.unwrap();
        request.abort();
        assert!(slots.try_acquire().is_err());
        finish.send(()).unwrap();
        let _permit = tokio::time::timeout(Duration::from_secs(2), slots.acquire())
            .await
            .unwrap()
            .unwrap();
    }
}
