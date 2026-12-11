use crate::auth::{self, Principal};
use axum::Extension;
mod repository;
pub(crate) use repository::WRITE_LOCK as REGISTRY_WRITE_LOCK;
mod review;

use axum::{
    extract::{rejection::JsonRejection, DefaultBodyLimit, Multipart, Path, State},
    http::StatusCode,
    middleware,
    response::{IntoResponse, Response},
    routing::{delete, get, post, put},
    Json, Router,
};
use module_esocial::{
    registry::{PendingReview, PersonEdit, ReviewEdit, Status, WorkerEdit},
    registry_xlsx::{parse, MAX_WORKBOOK},
};
use platform_core::registry::CompanyEdit;
use review::Draft;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use std::{
    collections::HashMap,
    io::Read,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::sync::{Mutex as AsyncMutex, Semaphore};
use uuid::Uuid;

use crate::{
    esocial::LocalFiles,
    esocial_http::{local::LocalDirectory, loopback_browser_request},
};
const MAX_PREVIEWS: usize = 8;
const TTL: Duration = Duration::from_secs(20 * 60);
type Result<T> = std::result::Result<T, Problem>;
type PendingCell = Arc<AsyncMutex<Option<Pending>>>;

struct StateData {
    pool: PgPool,
    directory: Option<PathBuf>,
    slots: Arc<Semaphore>,
    previews: Mutex<HashMap<Uuid, ((Uuid, Uuid), Instant, PendingCell)>>,
}

struct Pending {
    draft: Draft,
    revision: u64,
    fingerprint: String,
    hash: String,
    source: &'static str,
    expires: Instant,
}

impl StateData {
    fn cleanup(&self) {
        self.previews
            .lock()
            .unwrap()
            .retain(|_, (_, end, _)| *end > Instant::now());
    }

    fn pending(&self, owner: (Uuid, Uuid), id: Uuid) -> Result<PendingCell> {
        self.cleanup();
        self.previews
            .lock()
            .unwrap()
            .get(&id)
            .filter(|(session, _, _)| *session == owner)
            .map(|(_, _, preview)| preview.clone())
            .ok_or(Problem::missing(
                "A revisão expirou ou pertence a outra sessão.",
            ))
    }
}

pub fn directory_setting() -> anyhow::Result<Option<PathBuf>> {
    Ok(crate::config::setting("ESOCIAL_IMPORT_DIR")?
        .filter(|value| !value.trim().is_empty())
        .map(PathBuf::from))
}

pub fn routes<S: Clone + Send + Sync + 'static>(
    pool: PgPool,
    directory: Option<PathBuf>,
) -> Router<S> {
    let state = Arc::new(StateData {
        pool,
        directory,
        slots: Arc::new(Semaphore::new(2)),
        previews: Mutex::new(HashMap::new()),
    });
    let weak = Arc::downgrade(&state);
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(60)).await;
            let Some(state) = weak.upgrade() else {
                break;
            };
            state.cleanup();
        }
    });
    Router::new()
        .route("/api/working-companies", post(working_companies))
        .route("/api/registry/companies/search", post(list_companies))
        .route("/api/registry/companies", post(save_company))
        .route("/api/registry/workers/search", post(list_workers))
        .route("/api/registry/workers", post(save_worker))
        .route("/api/registry/people/search", post(list_people))
        .route("/api/registry/people", post(save_person))
        .route("/api/registry/files", get(local_files))
        .route(
            "/api/registry/previews",
            post(upload).layer(DefaultBodyLimit::max(MAX_WORKBOOK + 16 * 1024)),
        )
        .route(
            "/api/registry/previews/{id}",
            put(update)
                .merge(delete(cancel))
                .layer(DefaultBodyLimit::max(4 * 1024 * 1024)),
        )
        .route("/api/registry/previews/{id}/confirm", post(confirm))
        .route_layer(middleware::from_fn(loopback_browser_request))
        .with_state(state)
}

#[derive(Deserialize)]
struct Search {
    #[serde(default)]
    text: String,
    company_id: Option<i64>,
    status: Option<Status>,
}

async fn working_companies(
    State(state): State<Arc<StateData>>,
    Extension(who): Extension<Principal>,
    Json(request): Json<crate::working_company::Search>,
) -> Result<Json<crate::working_company::Page>> {
    use crate::working_company::{Choice, Page};
    const SIZE: i64 = 25;
    if request.text.len() > 300 || request.offset < 0 || request.offset % SIZE != 0 {
        return Err(Problem::input("Confira os filtros da busca de empresas."));
    }
    let (scope, writes, exports, create, people, rubrics) = tokio::try_join!(
        who.company_scope(&state.pool, request.area.permission(), true),
        who.company_scope(&state.pool, "registry.write", true),
        who.company_scope(&state.pool, "payroll.export", true),
        who.has_global(&state.pool, "companies.create"),
        who.has_global(&state.pool, "people.identity"),
        who.has_global(&state.pool, "rubrics.manage"),
    )?;
    if !scope.authorized() && !(request.area == crate::working_company::Area::Registry && create) {
        return Err(auth::Error::Denied.into());
    }
    let mut conn = state.pool.acquire().await?;
    let choice = |company: platform_core::registry::Company| Choice {
        edit: writes.ids.contains(&company.id),
        export: exports.ids.contains(&company.id),
        company,
    };
    let mut companies = repository::companies_page(
        &mut conn,
        request.text.trim(),
        None,
        scope.filter(),
        request.offset,
        SIZE + 1,
    )
    .await?;
    let more = companies.len() > SIZE as usize;
    companies.truncate(SIZE as usize);
    let active = match request.company {
        Some(id) => repository::companies_page(&mut conn, "", Some(id), scope.filter(), 0, 1)
            .await?
            .pop(),
        None if request.area == crate::working_company::Area::Payroll && scope.ids.len() == 1 => {
            repository::companies_page(
                &mut conn,
                "",
                scope.ids.first().copied(),
                scope.filter(),
                0,
                1,
            )
            .await?
            .pop()
        }
        None => None,
    }
    .map(choice);
    Ok(Json(Page {
        choices: companies.into_iter().map(choice).collect(),
        active,
        more,
        create,
        people,
        rubrics,
        editable: writes.ids,
    }))
}

async fn list_companies(
    State(state): State<Arc<StateData>>,
    Extension(who): Extension<Principal>,
    Json(query): Json<Search>,
) -> Result<impl IntoResponse> {
    let scope = who.scope(&state.pool, "registry.read").await?;
    let mut conn = state.pool.acquire().await?;
    Ok(Json(
        repository::companies(&mut conn, query.text.trim(), None, Some(&scope)).await?,
    ))
}
async fn list_workers(
    State(state): State<Arc<StateData>>,
    Extension(who): Extension<Principal>,
    Json(query): Json<Search>,
) -> Result<impl IntoResponse> {
    let scope = who.scope(&state.pool, "registry.read").await?;
    let mut conn = state.pool.acquire().await?;
    Ok(Json(
        repository::workers(
            &mut conn,
            query.text.trim(),
            query.company_id,
            query.status,
            None,
            Some(&scope),
        )
        .await?,
    ))
}
async fn save_company(
    State(state): State<Arc<StateData>>,
    Extension(who): Extension<Principal>,
    Json(edit): Json<CompanyEdit>,
) -> Result<impl IntoResponse> {
    Ok(Json(
        repository::save_company(&state.pool, &who, edit).await?,
    ))
}
async fn save_worker(
    State(state): State<Arc<StateData>>,
    Extension(who): Extension<Principal>,
    Json(edit): Json<WorkerEdit>,
) -> Result<impl IntoResponse> {
    Ok(Json(
        repository::save_worker(&state.pool, &who, edit).await?,
    ))
}

async fn list_people(
    State(state): State<Arc<StateData>>,
    Extension(who): Extension<Principal>,
    Json(query): Json<Search>,
) -> Result<impl IntoResponse> {
    let mut conn = state.pool.acquire().await?;
    who.global(&state.pool, "people.identity").await?;
    Ok(Json(
        repository::unlinked_people(&mut conn, query.text.trim()).await?,
    ))
}

async fn save_person(
    State(state): State<Arc<StateData>>,
    Extension(who): Extension<Principal>,
    Json(edit): Json<PersonEdit>,
) -> Result<impl IntoResponse> {
    Ok(Json(
        repository::save_person(&state.pool, &who, edit).await?,
    ))
}

async fn local_files(State(state): State<Arc<StateData>>) -> Result<Json<LocalFiles>> {
    let Some(path) = state.directory.clone() else {
        return Ok(Json(LocalFiles::default()));
    };
    let permit = state
        .slots
        .clone()
        .try_acquire_owned()
        .map_err(|_| Problem::busy())?;
    let files = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        let directory = LocalDirectory::for_extensions(&path, &["xlsx"]).ok()?;
        directory.files().ok()
    })
    .await
    .map_err(|_| Problem::internal())?;
    let Some(files) = files else {
        return Ok(Json(LocalFiles::default()));
    };
    Ok(Json(LocalFiles {
        enabled: true,
        files,
    }))
}

async fn fields(mut multipart: Multipart) -> Result<(Option<Vec<u8>>, Option<String>)> {
    let (mut file, mut local) = (None, None);
    while let Some(mut part) = multipart.next_field().await.map_err(multipart_problem)? {
        let name = part.name().unwrap_or("");
        let cap = match name {
            "file" if file.is_none() => MAX_WORKBOOK,
            "local_file" if local.is_none() => 64,
            _ => return Err(Problem::input("Selecione um único arquivo XLSX.")),
        };
        let mut data = Vec::new();
        while let Some(chunk) = part.chunk().await.map_err(multipart_problem)? {
            if chunk.len() > cap - data.len() {
                return Err(Problem::limit());
            }
            data.extend_from_slice(&chunk);
        }
        if cap == MAX_WORKBOOK {
            file = Some(data);
        } else {
            local = Some(
                String::from_utf8(data)
                    .map_err(|_| Problem::input("Identificador de arquivo inválido."))?,
            );
        }
    }
    Ok((file, local))
}
fn multipart_problem(error: axum::extract::multipart::MultipartError) -> Problem {
    if error.status() == StatusCode::PAYLOAD_TOO_LARGE {
        Problem::limit()
    } else {
        Problem::input("Envio XLSX inválido.")
    }
}

async fn upload(
    State(state): State<Arc<StateData>>,
    Extension(who): Extension<Principal>,
    multipart: Multipart,
) -> Result<Response> {
    let owner = who.owner();
    state.cleanup();
    if state.previews.lock().unwrap().len() >= MAX_PREVIEWS {
        return Err(Problem::busy());
    }
    let permit = state
        .slots
        .clone()
        .try_acquire_owned()
        .map_err(|_| Problem::busy())?;
    let (file, local) = tokio::time::timeout(Duration::from_secs(30), fields(multipart))
        .await
        .map_err(|_| Problem::input("O envio demorou demais."))??;
    let source_state = state.clone();
    let (rows, hash, source) = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        let (bytes, source) = match (file, local) {
            (Some(bytes), None) => (bytes, "upload"),
            (None, Some(id)) => {
                let directory = source_state
                    .directory
                    .as_ref()
                    .ok_or(Problem::missing("A pasta de importação está desativada."))?;
                let directory = LocalDirectory::for_extensions(directory, &["xlsx"])
                    .map_err(|_| Problem::missing("A pasta de importação está indisponível."))?;
                let file = directory.file(&id).map_err(|_| {
                    Problem::missing("Arquivo indisponível na pasta de importação.")
                })?;
                let mut bytes = Vec::new();
                file.take(MAX_WORKBOOK as u64 + 1)
                    .read_to_end(&mut bytes)
                    .map_err(|_| Problem::input("Não foi possível ler o arquivo."))?;
                if bytes.len() > MAX_WORKBOOK {
                    return Err(Problem::limit());
                }
                (bytes, "local")
            }
            _ => return Err(Problem::input("Selecione um único arquivo XLSX.")),
        };
        let rows = parse(&bytes).map_err(|error| Problem::input_owned(error.to_string()))?;
        Ok((rows, format!("{:x}", Sha256::digest(&bytes)), source))
    })
    .await
    .map_err(|_| Problem::internal())??;

    let id = Uuid::new_v4();
    let draft = Draft::from_workbook(rows, hash.clone());
    let mut tx = repository::begin_authorized(&state.pool, &who).await?;
    let plan = review::plan(&mut tx, &draft).await?;
    who.global_tx(&mut tx, "people.identity").await?;
    review::check_scope(
        &plan.review,
        &who.scope_tx(&mut tx, "registry.write").await?,
        who.has_global_tx(&mut tx, "companies.create").await?,
    )?;
    let expires = Instant::now() + TTL;
    let pending = Pending {
        draft,
        revision: 1,
        fingerprint: plan.fingerprint,
        hash,
        source,
        expires,
    };
    {
        let mut previews = state.previews.lock().unwrap();
        if previews.len() >= MAX_PREVIEWS {
            return Err(Problem::busy());
        }
        previews.insert(
            id,
            (owner, expires, Arc::new(AsyncMutex::new(Some(pending)))),
        );
    }
    Ok(Json(PendingReview {
        id: id.to_string(),
        revision: 1,
        review: plan.review,
    })
    .into_response())
}

fn preview_id(id: &str) -> Result<Uuid> {
    id.parse()
        .map_err(|_| Problem::missing("Revisão não encontrada."))
}
fn current(entry: &mut Option<Pending>) -> Result<&mut Pending> {
    entry
        .as_mut()
        .filter(|entry| entry.expires > Instant::now())
        .ok_or(Problem::missing("A revisão expirou."))
}
fn revision(pending: &Pending, revision: u64) -> Result<()> {
    if pending.revision == revision {
        Ok(())
    } else {
        Err(Problem::conflict(
            "A revisão foi alterada. Atualize a proposta.",
        ))
    }
}

async fn update(
    State(state): State<Arc<StateData>>,
    Extension(who): Extension<Principal>,
    Path(id): Path<String>,
    body: std::result::Result<Json<ReviewEdit>, JsonRejection>,
) -> Result<Json<PendingReview>> {
    let edit = body
        .map_err(|_| Problem::input("Dados da revisão inválidos."))?
        .0;
    let id = preview_id(&id)?;
    let entry = state.pending(who.owner(), id)?;
    let mut entry = entry.lock().await;
    let pending = current(&mut entry)?;
    revision(pending, edit.revision)?;
    let draft = pending.draft.edit(edit)?;
    let mut tx = repository::begin_authorized(&state.pool, &who).await?;
    let plan = review::plan(&mut tx, &draft).await?;
    who.global_tx(&mut tx, "people.identity").await?;
    review::check_scope(
        &plan.review,
        &who.scope_tx(&mut tx, "registry.write").await?,
        who.has_global_tx(&mut tx, "companies.create").await?,
    )?;
    pending.draft = draft;
    pending.fingerprint = plan.fingerprint;
    pending.revision += 1;
    Ok(Json(PendingReview {
        id: id.to_string(),
        revision: pending.revision,
        review: plan.review,
    }))
}

#[derive(Deserialize)]
struct Revision {
    revision: u64,
}

async fn confirm(
    State(state): State<Arc<StateData>>,
    Extension(who): Extension<Principal>,
    Path(id): Path<String>,
    Json(version): Json<Revision>,
) -> Result<impl IntoResponse> {
    let id = preview_id(&id)?;
    let entry = state.pending(who.owner(), id)?;
    let mut entry = entry.lock().await;
    let pending = current(&mut entry)?;
    revision(pending, version.revision)?;
    let counts = review::confirm(
        &state.pool,
        &who,
        &pending.draft,
        &pending.fingerprint,
        id,
        pending.source,
        &pending.hash,
    )
    .await?;
    *entry = None;
    state.previews.lock().unwrap().remove(&id);
    Ok(Json(counts))
}

async fn cancel(
    State(state): State<Arc<StateData>>,
    Extension(who): Extension<Principal>,
    Path(id): Path<String>,
) -> Result<StatusCode> {
    let id = preview_id(&id)?;
    let entry = state.pending(who.owner(), id)?;
    let mut entry = entry.lock().await;
    let pending = current(&mut entry)?;
    let mut tx = repository::begin_authorized(&state.pool, &who).await?;
    let plan = review::plan(&mut tx, &pending.draft).await?;
    who.global_tx(&mut tx, "people.identity").await?;
    review::check_scope(
        &plan.review,
        &who.scope_tx(&mut tx, "registry.write").await?,
        who.has_global_tx(&mut tx, "companies.create").await?,
    )?;
    review::audit(
        &mut tx,
        id,
        pending.source,
        &pending.hash,
        "cancelled",
        &Default::default(),
        plan.review.company_id,
    )
    .await?;
    auth::audit_change(
        &mut tx,
        &who,
        "cancel_registry",
        "registry_import",
        Some(id.to_string()),
        plan.review.company_id,
        None,
    )
    .await?;
    tx.commit().await?;
    *entry = None;
    state.previews.lock().unwrap().remove(&id);
    Ok(StatusCode::NO_CONTENT)
}

const IDENTITY_REFERRAL: &str =
    "Encaminhe os dados para revisão com um administrador de cadastros.";

struct Problem(StatusCode, String);
impl Problem {
    fn input(message: &str) -> Self {
        Self::input_owned(message.into())
    }
    fn input_owned(message: String) -> Self {
        Self(StatusCode::UNPROCESSABLE_ENTITY, message)
    }
    fn conflict(message: &str) -> Self {
        Self(StatusCode::CONFLICT, message.into())
    }
    fn referral() -> Self {
        Self::conflict(IDENTITY_REFERRAL)
    }
    fn missing(message: &str) -> Self {
        Self(StatusCode::NOT_FOUND, message.into())
    }
    fn busy() -> Self {
        Self(
            StatusCode::TOO_MANY_REQUESTS,
            "Há revisões em andamento. Cancele uma revisão ou aguarde.".into(),
        )
    }
    fn limit() -> Self {
        Self(
            StatusCode::PAYLOAD_TOO_LARGE,
            "O arquivo excede o limite de 8 MiB.".into(),
        )
    }
    fn internal() -> Self {
        Self(
            StatusCode::INTERNAL_SERVER_ERROR,
            "Não foi possível concluir a operação no cadastro.".into(),
        )
    }
}
impl From<sqlx::Error> for Problem {
    fn from(error: sqlx::Error) -> Self {
        if let Some((status, message)) = crate::auth::mutation_error(&error) {
            return Self(status, message.into());
        }
        if let sqlx::Error::Database(error) = error {
            if matches!(error.code().as_deref(), Some("23505" | "23514" | "23503")) {
                return Self::conflict(
                    "Os dados entram em conflito com o cadastro. Revise a proposta.",
                );
            }
        }
        Self::internal()
    }
}
impl IntoResponse for Problem {
    fn into_response(self) -> Response {
        (self.0, Json(serde_json::json!({"message":self.1}))).into_response()
    }
}

impl From<auth::Error> for Problem {
    fn from(error: auth::Error) -> Self {
        match error {
            auth::Error::Database(error) => error.into(),
            auth::Error::Session => Self(
                StatusCode::UNAUTHORIZED,
                "Sua sessão terminou. Entre novamente para continuar.".into(),
            ),
            auth::Error::Denied => Self(
                StatusCode::FORBIDDEN,
                "Você não tem acesso a este registro.".into(),
            ),
            _ => Self::internal(),
        }
    }
}
