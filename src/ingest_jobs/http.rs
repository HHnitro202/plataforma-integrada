use super::{batches, multipart, repository as db, worker, Config};
use crate::auth::Principal;
use crate::{
    esocial::LocalFiles,
    esocial_http::{local::LocalDirectory, loopback_browser_request},
};
use axum::Extension;
use axum::{
    extract::{DefaultBodyLimit, Path, Request, State},
    http::{header, StatusCode},
    middleware,
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use serde::Deserialize;
use sqlx::PgPool;
use std::{sync::Arc, time::Duration};
use tokio::sync::Semaphore;
use uuid::Uuid;

const BASE: &str = "/api/esocial/import-jobs";

struct StateData {
    pool: PgPool,
    config: Option<Config>,
    uploads: Semaphore,
    sources: Arc<Semaphore>,
}

pub fn routes<S: Clone + Send + Sync + 'static>(pool: PgPool, config: Option<Config>) -> Router<S> {
    let state = Arc::new(StateData {
        pool,
        config,
        uploads: Semaphore::new(2),
        sources: Arc::new(Semaphore::new(1)),
    });
    Router::new()
        .route(BASE, get(history))
        .route("/api/esocial/import-jobs/files", get(files))
        .route("/api/esocial/import-jobs/upload", post(upload))
        .route("/api/esocial/import-jobs/batches", post(create_batch))
        .route(
            "/api/esocial/import-jobs/batches/local",
            post(create_local_batch),
        )
        .route(
            "/api/esocial/import-jobs/batches/{id}/submit",
            post(submit_batch),
        )
        .route(
            "/api/esocial/import-jobs/batches/{id}/cancel",
            post(cancel_batch),
        )
        .route(
            "/api/esocial/import-jobs/local",
            post(queue_local).layer(DefaultBodyLimit::max(2048)),
        )
        .route("/api/esocial/import-jobs/{id}/retry", post(retry))
        .route("/api/esocial/import-jobs/{id}/reprocess", post(reprocess))
        .route(
            "/api/esocial/import-jobs/{id}/absence-backfill",
            post(absence_backfill),
        )
        .route(
            "/api/esocial/import-jobs/{id}/cadastral-backfill",
            post(cadastral_backfill),
        )
        .route(
            "/api/esocial/import-jobs/{id}/publication",
            get(publication),
        )
        .route_layer(middleware::from_fn(loopback_browser_request))
        .route("/health/ready", get(readiness))
        .with_state(state)
}

async fn readiness(State(state): State<Arc<StateData>>) -> impl IntoResponse {
    let storage = state.config.as_ref().map(|config| config.store.clone());
    let storage_ready = tokio::task::spawn_blocking(move || {
        storage.is_some_and(|store| store.check_access().is_ok())
    });
    let database_and_processor = async {
        if crate::db::status_for(&state.pool).await.is_err()
            || sqlx::query("SELECT id FROM esocial.import_batches LIMIT 0")
                .execute(&state.pool)
                .await
                .is_err()
        {
            return (false, None);
        }
        let Some(config) = state.config.as_ref() else {
            return (true, None);
        };
        match worker::available(&state.pool, config).await {
            Ok(available) => (true, Some(available)),
            Err(_) => (false, None),
        }
    };
    let (storage, (database, processor)) = tokio::join!(storage_ready, database_and_processor);
    let storage = storage.unwrap_or(false);
    let status = if database && storage && processor == Some(true) {
        StatusCode::OK
    } else {
        StatusCode::SERVICE_UNAVAILABLE
    };
    let component = |ready| if ready { "ready" } else { "unavailable" };
    (
        status,
        [(header::CACHE_CONTROL, "no-store")],
        Json(serde_json::json!({
            "database": component(database),
            "storage": component(storage),
            "processor": processor.map(component).unwrap_or("unknown"),
        })),
    )
}

async fn history(
    State(state): State<Arc<StateData>>,
    Extension(who): Extension<Principal>,
) -> Result<impl IntoResponse, Problem> {
    let scope = who
        .scope(&state.pool, "imports.history")
        .await
        .map_err(|_| Problem::unavailable())?;
    let rows = db::history(&state.pool, who.user_id, &scope).await?;
    let store = state.config.as_ref().map(|config| config.store.clone());
    let (storage_ready, jobs) = tokio::task::spawn_blocking(move || {
        let store = store.filter(|store| store.check_access().is_ok());
        let jobs = rows
            .into_iter()
            .map(|(mut summary, object)| {
                summary.retained = store
                    .as_ref()
                    .zip(object)
                    .is_some_and(|(store, id)| store.read(id).is_ok());
                summary.0
            })
            .collect::<Vec<_>>();
        (store.is_some(), jobs)
    })
    .await
    .map_err(|_| Problem::storage())?;
    let issue = match &state.config {
        None => Some("storage_unavailable"),
        Some(_) if !storage_ready => Some("storage_unavailable"),
        Some(config) if !worker::available(&state.pool, config).await? => {
            Some("processor_unavailable")
        }
        Some(_) => None,
    };
    Ok(Json(
        serde_json::json!({"enabled":storage_ready,"issue":issue,"jobs":jobs}),
    ))
}

async fn files(State(state): State<Arc<StateData>>) -> Result<Json<LocalFiles>, Problem> {
    let Some(local) = state
        .config
        .as_ref()
        .and_then(|config| config.local.clone())
    else {
        return Ok(Json(LocalFiles::default()));
    };
    let Ok(files) = source_request(&state, move || {
        LocalDirectory::open(&local)
            .map_err(|_| Problem::unavailable())?
            .files()
            .map_err(|_| Problem::unavailable())
    })
    .await
    else {
        return Ok(Json(LocalFiles::default()));
    };
    Ok(Json(LocalFiles {
        enabled: true,
        files,
    }))
}

async fn source_request<T: Send + 'static>(
    state: &StateData,
    work: impl FnOnce() -> Result<T, Problem> + Send + 'static,
) -> Result<T, Problem> {
    let permit = state
        .sources
        .clone()
        .try_acquire_owned()
        .map_err(|_| Problem::unavailable())?;
    tokio::time::timeout(
        Duration::from_secs(3),
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            work()
        }),
    )
    .await
    .map_err(|_| Problem::unavailable())?
    .map_err(|_| Problem::unavailable())?
}

#[derive(Deserialize)]
struct LocalRequest {
    id: String,
}

async fn queue_local(
    State(state): State<Arc<StateData>>,
    Extension(who): Extension<Principal>,
    Json(request): Json<LocalRequest>,
) -> Result<impl IntoResponse, Problem> {
    let config = state.config.as_ref().ok_or_else(Problem::unavailable)?;
    if config.local.is_none() {
        return Err(Problem::unavailable());
    }
    if request.id.len() != 64 || !request.id.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(Problem::invalid());
    }
    let id = Uuid::new_v4();
    if !db::reserve(
        &state.pool,
        &who,
        id,
        Some(&request.id),
        config.max_bytes,
        config.retained_budget,
    )
    .await?
    {
        return Err(Problem::quota());
    }
    Ok((StatusCode::ACCEPTED, Json(serde_json::json!({"id":id}))))
}

async fn upload(
    State(state): State<Arc<StateData>>,
    request: Request,
) -> Result<impl IntoResponse, Problem> {
    let config = state.config.as_ref().ok_or_else(Problem::unavailable)?;
    let _permit = state
        .uploads
        .try_acquire()
        .map_err(|_| Problem(StatusCode::TOO_MANY_REQUESTS, "busy"))?;
    let who = request
        .extensions()
        .get::<Principal>()
        .cloned()
        .ok_or(Problem(StatusCode::UNAUTHORIZED, "access_required"))?;
    if let Some(value) = request.headers().get("x-esocial-upload-id") {
        let id = value
            .to_str()
            .ok()
            .and_then(|value| Uuid::parse_str(value).ok())
            .ok_or_else(Problem::invalid)?;
        let boundary = multipart::boundary(request.headers(), config.max_bytes)?;
        match batches::start_upload(&state.pool, id, &who).await? {
            batches::Upload::Missing => {
                return Err(Problem(StatusCode::CONFLICT, "batch_unavailable"))
            }
            batches::Upload::Ready => {}
            batches::Upload::Write { transaction, bytes } => {
                transaction.rollback().await?;
                let scratch_directory = config.store.root.clone();
                let scratch = tokio::task::spawn_blocking(move || {
                    rustix::fs::open(
                        scratch_directory,
                        rustix::fs::OFlags::TMPFILE
                            | rustix::fs::OFlags::RDWR
                            | rustix::fs::OFlags::CLOEXEC,
                        rustix::fs::Mode::RUSR | rustix::fs::Mode::WUSR,
                    )
                })
                .await
                .map_err(|_| Problem::storage())?
                .map_err(|_| Problem::storage())?;
                let mut scratch = tokio::fs::File::from_std(scratch.into());
                let (size, hash) = tokio::time::timeout(
                    Duration::from_secs(30 * 60),
                    multipart::stream_into(
                        request.into_body(),
                        &boundary,
                        &mut scratch,
                        bytes.min(config.max_bytes),
                    ),
                )
                .await
                .map_err(|_| Problem(StatusCode::REQUEST_TIMEOUT, "upload_timeout"))??;
                if size as u64 != bytes {
                    return Err(Problem(StatusCode::UNPROCESSABLE_ENTITY, "source_changed"));
                }
                match batches::start_upload(&state.pool, id, &who).await? {
                    batches::Upload::Write { transaction, bytes } if bytes == size as u64 => {
                        let store = config.store.clone();
                        let staged = scratch.into_std().await;
                        tokio::task::spawn_blocking(move || {
                            use std::os::fd::AsRawFd;
                            staged.set_permissions(store.retained_permissions())?;
                            store.remove(id)?;
                            rustix::fs::linkat(
                                rustix::fs::CWD,
                                format!("/proc/self/fd/{}", staged.as_raw_fd()),
                                rustix::fs::CWD,
                                store.name(id),
                                rustix::fs::AtFlags::SYMLINK_FOLLOW,
                            )?;
                            store.sync()
                        })
                        .await
                        .map_err(|_| Problem::storage())?
                        .map_err(|_| Problem::storage())?;
                        batches::stage(transaction, id, size, hash).await?;
                    }
                    batches::Upload::Ready => {}
                    _ => return Err(Problem(StatusCode::CONFLICT, "batch_unavailable")),
                }
            }
        }
        return Ok((StatusCode::ACCEPTED, Json(serde_json::json!({"id":id}))));
    }
    let boundary = multipart::boundary(request.headers(), config.max_bytes)?;
    let id = Uuid::new_v4();
    if !db::reserve(
        &state.pool,
        &who,
        id,
        None,
        config.max_bytes,
        config.retained_budget,
    )
    .await?
    {
        return Err(Problem::quota());
    }

    let result = receive(request, boundary, config, id, config.max_bytes).await;
    let source = match result {
        Ok(source) => source,
        Err(problem) => {
            let store = config.store.clone();
            let release = tokio::task::spawn_blocking(move || store.remove(id).is_ok())
                .await
                .unwrap_or(false);
            let _ = db::cleanup_upload(&state.pool, id, release, problem.1).await;
            return Err(problem);
        }
    };
    // On a connection error, commit may already have succeeded. Leave the file
    // in place and let the reaper check whether the reservation has a job.
    let pool = state.pool.clone();
    if !tokio::spawn(async move { db::finish_upload(&pool, id, source, &who).await })
        .await
        .map_err(|_| Problem::unavailable())??
    {
        return Err(Problem::unavailable());
    }
    Ok((StatusCode::ACCEPTED, Json(serde_json::json!({"id":id}))))
}

async fn receive(
    request: Request,
    boundary: String,
    config: &Config,
    id: Uuid,
    bytes: u64,
) -> Result<(i64, String), Problem> {
    tokio::time::timeout(
        Duration::from_secs(30 * 60),
        multipart::stream(request.into_body(), boundary, config, id, bytes),
    )
    .await
    .unwrap_or_else(|_| Err(Problem(StatusCode::REQUEST_TIMEOUT, "upload_timeout")))
}

#[derive(Deserialize)]
struct Selection {
    files: Vec<SelectedFile>,
}

#[derive(Deserialize)]
struct SelectedFile {
    name: String,
    bytes: u64,
}

fn eligible_name(name: &str) -> bool {
    name.len() <= 255
        && !name
            .chars()
            .any(|ch| ch.is_control() || matches!(ch, '/' | '\\'))
        && name.rsplit_once('.').is_some_and(|(base, ext)| {
            !base.is_empty() && (ext.eq_ignore_ascii_case("xml") || ext.eq_ignore_ascii_case("zip"))
        })
}

async fn create_batch(
    State(state): State<Arc<StateData>>,
    Extension(who): Extension<Principal>,
    Json(selection): Json<Selection>,
) -> Result<impl IntoResponse, Problem> {
    let config = state.config.as_ref().ok_or_else(Problem::unavailable)?;
    if selection.files.is_empty()
        || selection.files.len() > batches::MAX_FILES
        || selection
            .files
            .iter()
            .any(|file| !eligible_name(&file.name))
    {
        return Err(Problem::invalid());
    }
    if selection
        .files
        .iter()
        .any(|file| file.bytes == 0 || file.bytes > config.max_bytes)
    {
        return Err(Problem::limit());
    }
    let files = selection
        .files
        .into_iter()
        .map(|file| batches::FileSpec {
            name: crate::esocial_http::local::redact_filename(&file.name),
            bytes: file.bytes,
            local_id: None,
        })
        .collect();
    let batch = batches::create(&state.pool, &who, files, config.retained_budget, false)
        .await?
        .ok_or_else(Problem::quota)?;
    Ok((StatusCode::CREATED, Json(batch)))
}

#[derive(Deserialize)]
struct LocalSelection {
    ids: Vec<String>,
}

async fn create_local_batch(
    State(state): State<Arc<StateData>>,
    Extension(who): Extension<Principal>,
    Json(selection): Json<LocalSelection>,
) -> Result<impl IntoResponse, Problem> {
    let config = state.config.as_ref().ok_or_else(Problem::unavailable)?;
    let directory = config.local.clone().ok_or_else(Problem::unavailable)?;
    if selection.ids.is_empty()
        || selection.ids.len() > batches::MAX_FILES
        || selection
            .ids
            .iter()
            .collect::<std::collections::BTreeSet<_>>()
            .len()
            != selection.ids.len()
    {
        return Err(Problem::invalid());
    }
    let limit = config.max_bytes;
    let files = source_request(&state, move || {
        let directory = LocalDirectory::open(&directory).map_err(|_| Problem::unavailable())?;
        let listed = directory.files().map_err(|_| Problem::unavailable())?;
        selection
            .ids
            .into_iter()
            .map(|id| {
                let item = listed
                    .iter()
                    .find(|item| item.id == id)
                    .ok_or_else(Problem::unavailable)?;
                let source = directory.file(&id).map_err(|_| Problem::unavailable())?;
                let bytes = source.metadata().map_err(|_| Problem::unavailable())?.len();
                if bytes == 0 || bytes > limit {
                    return Err(Problem::limit());
                }
                Ok(batches::FileSpec {
                    name: item.name.clone(),
                    bytes,
                    local_id: Some(id),
                })
            })
            .collect::<Result<Vec<_>, Problem>>()
    })
    .await?;
    let batch = batches::create(&state.pool, &who, files, config.retained_budget, true)
        .await?
        .ok_or_else(Problem::quota)?;
    Ok((StatusCode::ACCEPTED, Json(batch)))
}

async fn submit_batch(
    State(state): State<Arc<StateData>>,
    Extension(who): Extension<Principal>,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, Problem> {
    state.config.as_ref().ok_or_else(Problem::unavailable)?;
    if batches::submit(&state.pool, id, &who).await? {
        Ok(StatusCode::ACCEPTED)
    } else {
        Err(Problem(StatusCode::CONFLICT, "batch_incomplete"))
    }
}

async fn cancel_batch(
    State(state): State<Arc<StateData>>,
    Extension(who): Extension<Principal>,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, Problem> {
    let config = state.config.as_ref().ok_or_else(Problem::unavailable)?;
    let files = batches::cancel(&state.pool, id, &who)
        .await?
        .ok_or(Problem(StatusCode::CONFLICT, "batch_unavailable"))?;
    let store = config.store.clone();
    let removed = tokio::task::spawn_blocking(move || {
        files
            .into_iter()
            .filter(|id| store.remove(*id).is_ok())
            .collect::<Vec<_>>()
    })
    .await
    .map_err(|_| Problem::storage())?;
    for id in removed {
        db::cleanup_upload(&state.pool, id, true, "batch_cancelled").await?;
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn retry(
    State(state): State<Arc<StateData>>,
    Extension(who): Extension<Principal>,
    Path(id): Path<String>,
) -> Result<StatusCode, Problem> {
    state.config.as_ref().ok_or_else(Problem::unavailable)?;
    let id = Uuid::parse_str(&id).map_err(|_| Problem::invalid())?;
    check_job(&state, &who, id, "imports.submit", true).await?;
    if db::retry(&state.pool, id, &who).await? {
        Ok(StatusCode::ACCEPTED)
    } else {
        Err(Problem(StatusCode::CONFLICT, "cannot_retry"))
    }
}

async fn publication(
    State(state): State<Arc<StateData>>,
    Extension(who): Extension<Principal>,
    Path(id): Path<String>,
) -> Result<impl IntoResponse, Problem> {
    let id = Uuid::parse_str(&id).map_err(|_| Problem::invalid())?;
    check_job(&state, &who, id, "imports.history", false).await?;
    db::publication(&state.pool, id)
        .await?
        .map(Json)
        .ok_or(Problem(StatusCode::NOT_FOUND, "publication_unavailable"))
}

async fn reprocess(
    State(state): State<Arc<StateData>>,
    Extension(who): Extension<Principal>,
    Path(parent): Path<String>,
) -> Result<impl IntoResponse, Problem> {
    recover(&state, &who, &parent, db::Recovery::Payroll).await
}

async fn cadastral_backfill(
    State(state): State<Arc<StateData>>,
    Extension(who): Extension<Principal>,
    Path(parent): Path<String>,
) -> Result<impl IntoResponse, Problem> {
    recover(&state, &who, &parent, db::Recovery::Registry).await
}

async fn absence_backfill(
    State(state): State<Arc<StateData>>,
    Extension(who): Extension<Principal>,
    Path(parent): Path<String>,
) -> Result<impl IntoResponse, Problem> {
    recover(&state, &who, &parent, db::Recovery::Absences).await
}

async fn recover(
    state: &StateData,
    who: &Principal,
    parent: &str,
    recovery: db::Recovery,
) -> Result<impl IntoResponse, Problem> {
    let config = state.config.as_ref().ok_or_else(Problem::unavailable)?;
    let parent = Uuid::parse_str(parent).map_err(|_| Problem::invalid())?;
    check_job(state, who, parent, "imports.replay", false).await?;
    let unavailable = || Problem(StatusCode::CONFLICT, "source_not_retained");
    let (object, size) = db::recovery_source(&state.pool, parent)
        .await?
        .ok_or_else(unavailable)?;
    if size as u64 > config.max_bytes {
        return Err(Problem::limit());
    }
    let store = config.store.clone();
    let retained = tokio::task::spawn_blocking(move || store.read(object).is_ok())
        .await
        .map_err(|_| Problem::storage())?;
    if !retained {
        return Err(unavailable());
    }
    let id = Uuid::new_v4();
    if !db::reprocess(&state.pool, id, parent, object, recovery, who).await? {
        return Err(Problem(StatusCode::CONFLICT, "cannot_reprocess"));
    }
    Ok((StatusCode::ACCEPTED, Json(serde_json::json!({"id":id}))))
}

pub(super) struct Problem(StatusCode, &'static str);

impl Problem {
    pub(super) fn invalid() -> Self {
        Self(StatusCode::BAD_REQUEST, "invalid_request")
    }
    pub(super) fn limit() -> Self {
        Self(StatusCode::PAYLOAD_TOO_LARGE, "source_limit")
    }
    fn quota() -> Self {
        Self(StatusCode::INSUFFICIENT_STORAGE, "storage_quota")
    }
    pub(super) fn storage() -> Self {
        Self(StatusCode::SERVICE_UNAVAILABLE, "storage_unavailable")
    }
    fn unavailable() -> Self {
        Self(StatusCode::SERVICE_UNAVAILABLE, "source_unavailable")
    }
}
impl From<sqlx::Error> for Problem {
    fn from(error: sqlx::Error) -> Self {
        if let Some((status, _)) = crate::auth::mutation_error(&error) {
            return Self(
                status,
                if status == StatusCode::CONFLICT {
                    "write_conflict"
                } else {
                    "write_unconfirmed"
                },
            );
        }
        Self(StatusCode::SERVICE_UNAVAILABLE, "database_unavailable")
    }
}
impl IntoResponse for Problem {
    fn into_response(self) -> Response {
        (self.0, Json(serde_json::json!({"code":self.1}))).into_response()
    }
}

async fn check_job(
    state: &StateData,
    who: &Principal,
    id: Uuid,
    permission: &str,
    unpublished: bool,
) -> Result<(), Problem> {
    let scope = who
        .company_scope(&state.pool, permission, true)
        .await
        .map_err(|_| Problem::unavailable())?;
    if !scope.authorized()
        || !db::job_access(&state.pool, id, who.user_id, &scope.ids, unpublished).await?
    {
        return Err(Problem(StatusCode::FORBIDDEN, "job_access_denied"));
    }
    Ok(())
}

impl From<crate::auth::Error> for Problem {
    fn from(error: crate::auth::Error) -> Self {
        match error {
            crate::auth::Error::Database(error) => error.into(),
            crate::auth::Error::Denied | crate::auth::Error::Session => {
                Self(StatusCode::FORBIDDEN, "access_required")
            }
            _ => Self::unavailable(),
        }
    }
}
