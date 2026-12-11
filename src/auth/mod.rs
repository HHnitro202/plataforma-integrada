mod accounts;
mod crypto;
mod guard;
mod network;
mod session;
pub(crate) mod transaction;

pub use self::guard::reload_route;
pub use accounts::{bootstrap_admin, provision, AdminRuntime};
pub use crypto::read_bootstrap_password;
pub use guard::{protect, routes, VerifiedOrigin};
pub use network::{Network, TransportMode};
mod policy;

use axum::{
    http::{header, StatusCode},
    response::{IntoResponse, Response},
};
use sqlx::{PgPool, Postgres, Transaction};
use std::{net::IpAddr, sync::Arc};
use tokio::sync::Semaphore;
use uuid::Uuid;

#[derive(Clone)]
pub struct Service {
    pool: PgPool,
    origin: String,
    authority: String,
    transport: Transport,
    clients: Option<Vec<ipnet::IpNet>>,
    development_reload: bool,

    idle: i32,
    absolute: i32,
    slots: Arc<Semaphore>,
}

#[derive(Clone)]
enum Transport {
    Proxy { peer: IpAddr, secret: String },
    Direct(TransportMode),
}

impl Service {
    pub fn from_network(pool: PgPool, network: &Network) -> anyhow::Result<Self> {
        let transport = match network.mode {
            TransportMode::Proxy => {
                let peer = crate::config::setting("PLATFORM_TRUSTED_PROXY")?
                    .map(|value| value.parse())
                    .transpose()?;
                let secret = crate::config::setting("PLATFORM_PROXY_SECRET")?;
                Self::proxy(peer.zip(secret))?
            }
            mode => Transport::Direct(mode),
        };
        Self::with_transport(
            pool,
            network.origin.clone(),
            transport,
            network.clients.clone(),
            network.reload_addr.is_some(),
            duration_setting("PLATFORM_SESSION_IDLE_SECONDS", 3_600)?,
            duration_setting("PLATFORM_SESSION_ABSOLUTE_SECONDS", 43_200)?,
        )
    }

    pub fn new(
        pool: PgPool,
        origin: String,
        proxy: Option<(IpAddr, String)>,
        idle: i32,
        absolute: i32,
    ) -> anyhow::Result<Self> {
        Self::with_transport(
            pool,
            origin,
            Self::proxy(proxy)?,
            None,
            false,
            idle,
            absolute,
        )
    }

    fn proxy(proxy: Option<(IpAddr, String)>) -> anyhow::Result<Transport> {
        match proxy {
            Some((peer, secret)) if peer.is_loopback() && crypto::canonical_token(&secret) =>
                Ok(Transport::Proxy { peer, secret }),
            _ => anyhow::bail!("Set PLATFORM_TRUSTED_PROXY to a loopback IP and PLATFORM_PROXY_SECRET to 64 lowercase hexadecimal characters"),
        }
    }

    fn with_transport(
        pool: PgPool,
        origin: String,
        transport: Transport,
        clients: Option<Vec<ipnet::IpNet>>,
        development_reload: bool,
        idle: i32,
        absolute: i32,
    ) -> anyhow::Result<Self> {
        let mode = match transport {
            Transport::Proxy { .. } => TransportMode::Proxy,
            Transport::Direct(mode) => mode,
        };
        let uri = network::parse_origin(&origin, mode)?;
        anyhow::ensure!(
            idle > 0 && absolute >= idle,
            "Invalid session expiration configuration"
        );
        Ok(Self {
            pool,
            authority: uri
                .authority()
                .expect("validated origin authority")
                .to_string(),
            origin,
            transport,
            clients,
            development_reload,
            idle,
            absolute,
            slots: Arc::new(Semaphore::new(4)),
        })
    }

    fn secure_cookies(&self) -> bool {
        !matches!(self.transport, Transport::Direct(TransportMode::Http))
    }

    fn client_allowed(&self, ip: IpAddr) -> bool {
        self.clients
            .as_ref()
            .is_none_or(|clients| clients.iter().any(|net| net.contains(&ip.to_canonical())))
    }
}

fn duration_setting(name: &'static str, fallback: i32) -> anyhow::Result<i32> {
    Ok(crate::config::setting(name)?
        .map(|value| value.parse())
        .transpose()?
        .unwrap_or(fallback))
}

#[derive(Clone, sqlx::FromRow)]
pub struct Principal {
    pub user_id: Uuid,
    pub session_id: Uuid,
    pub login: String,
    #[sqlx(default)]
    must_change_password: bool,
    csrf_digest: Vec<u8>,
    pub request_id: Uuid,
}

#[derive(sqlx::FromRow)]
pub(crate) struct CompanyScope {
    unrestricted: bool,
    assigned: bool,
    pub(crate) ids: Vec<i64>,
}

impl CompanyScope {
    pub(crate) fn authorized(&self) -> bool {
        self.unrestricted || self.assigned
    }

    pub(crate) fn filter(&self) -> Option<&[i64]> {
        (!self.unrestricted).then_some(&self.ids)
    }
}

impl Principal {
    pub(crate) fn must_change_password(&self) -> bool {
        self.must_change_password
    }

    pub async fn scope<'e>(
        &self,
        db: impl sqlx::PgExecutor<'e>,
        permission: &str,
    ) -> Result<Vec<i64>> {
        Ok(self.company_scope(db, permission, true).await?.ids)
    }

    pub(crate) async fn can_use_company_permission(
        &self,
        db: &PgPool,
        permission: &str,
    ) -> Result<bool> {
        Ok(self
            .company_scope(db, permission, false)
            .await?
            .authorized())
    }

    pub(crate) async fn company_scope<'e>(
        &self,
        db: impl sqlx::PgExecutor<'e>,
        permission: &str,
        expand: bool,
    ) -> Result<CompanyScope> {
        Ok(sqlx::query_as(
            "WITH actor AS (
                SELECT s.user_id FROM auth.sessions s JOIN auth.users u ON u.id=s.user_id
                WHERE s.id=$3 AND s.user_id=$1 AND s.revoked_at IS NULL AND u.disabled_at IS NULL
                  AND NOT u.must_change_password AND s.credential_version=u.credential_version
                  AND s.idle_until>clock_timestamp() AND s.absolute_until>clock_timestamp()
             ), requested AS (
                SELECT code FROM auth.permissions WHERE code=$2 AND NOT global_only
             )
             , global_scope AS (
                 SELECT EXISTS (
                     SELECT FROM actor a JOIN auth.global_roles gr ON gr.user_id=a.user_id
                     JOIN auth.role_permissions rp ON rp.role=gr.role
                     JOIN requested r ON r.code=rp.permission
                     JOIN auth.role_permissions access ON access.role=gr.role
                         AND access.permission='companies.access'
                 ) AS unrestricted
             ), company_scope AS (
                 SELECT cr.company_id FROM actor a
                 JOIN auth.company_roles cr ON cr.user_id=a.user_id
                 JOIN auth.role_permissions rp ON rp.role=cr.role
                 JOIN requested r ON r.code=rp.permission
                 WHERE EXISTS (
                     SELECT FROM auth.company_roles ar
                     JOIN auth.role_permissions access ON access.role=ar.role
                     WHERE ar.user_id=a.user_id AND ar.company_id=cr.company_id
                       AND access.permission='companies.access'
                 )
             )
             SELECT unrestricted, EXISTS (SELECT FROM company_scope) AS assigned,
                    ARRAY(SELECT id FROM core.companies WHERE $4 AND unrestricted
                          UNION SELECT company_id FROM company_scope WHERE $4 AND NOT unrestricted) AS ids
             FROM global_scope",
        )
        .bind(self.user_id)
        .bind(permission)
        .bind(self.session_id)
        .bind(expand)
        .fetch_one(db)
        .await?)
    }

    pub async fn company(&self, db: &PgPool, permission: &str, id: i64) -> Result<()> {
        self.scope(db, permission)
            .await?
            .contains(&id)
            .then_some(())
            .ok_or(Error::Denied)
    }

    pub async fn has_global(&self, db: &PgPool, permission: &str) -> Result<bool> {
        global(db, self.user_id, self.session_id, permission).await
    }

    pub async fn global(&self, db: &PgPool, permission: &str) -> Result<()> {
        global(db, self.user_id, self.session_id, permission)
            .await?
            .then_some(())
            .ok_or(Error::Denied)
    }

    pub(crate) async fn can_open_admin_console(&self, db: &PgPool) -> Result<bool> {
        Ok(!self.must_change_password && self.has_global(db, "users.manage").await?)
    }

    async fn require_admin_console(&self, db: &PgPool) -> Result<()> {
        self.can_open_admin_console(db)
            .await?
            .then_some(())
            .ok_or(Error::Denied)
    }

    pub fn owns(&self, owner: (Uuid, Uuid)) -> bool {
        owner == self.owner()
    }

    pub async fn dashboard(&self, db: &PgPool) -> Result<platform_core::PlatformStatus> {
        let companies = self.scope(db, "companies.access").await?.len();
        let (queued, completed) = sqlx::query_as(
            "SELECT count(*) FILTER (WHERE i.state IN ('queued','running')),
                    count(*) FILTER (WHERE i.state='completed' AND EXISTS
                     (SELECT FROM auth.published_import_companies v WHERE v.import_id=i.id)
                       AND NOT EXISTS (SELECT FROM auth.published_import_companies v WHERE v.import_id=i.id
                        AND (v.company_id IS NULL OR NOT(v.company_id=ANY($2)))))
             FROM esocial.archive_imports i JOIN esocial.import_batches b ON b.id=i.batch_id WHERE b.owner_user=$1")
            .bind(self.user_id).bind(self.scope(db, "imports.history").await?).fetch_one(db).await?;
        Ok(platform_core::PlatformStatus {
            companies: companies as i64,
            queued,
            completed,
        })
    }

    pub fn owner(&self) -> (Uuid, Uuid) {
        (self.user_id, self.session_id)
    }
}

pub(crate) async fn authorize_screen(service: &Service, who: &Principal, path: &str) -> Result<()> {
    policy::authorize(&service.pool, who, &axum::http::Method::GET, path).await
}

pub(crate) fn form_csrf(
    service: &Service,
    headers: &axum::http::HeaderMap,
    who: &Principal,
) -> Option<String> {
    session::cookie(service, headers, session::Cookie::Csrf)
        .filter(|value| session::csrf_matches(value, who))
}

async fn global<'e>(
    db: impl sqlx::PgExecutor<'e>,
    user: Uuid,
    session: Uuid,
    permission: &str,
) -> Result<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM auth.global_roles a JOIN auth.role_permissions rp ON rp.role=a.role
         JOIN auth.permissions p ON p.code=rp.permission AND p.global_only
         JOIN auth.users u ON u.id=a.user_id JOIN auth.sessions s ON s.user_id=u.id
         WHERE a.user_id=$1 AND rp.permission=$2 AND s.id=$3
           AND s.revoked_at IS NULL AND u.disabled_at IS NULL AND s.credential_version=u.credential_version
           AND s.idle_until>clock_timestamp() AND s.absolute_until>clock_timestamp())"
    ).bind(user).bind(permission).bind(session).fetch_one(db).await?)
}

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug)]
pub enum Error {
    Session,
    Authentication,
    Denied,
    Origin,
    Busy,
    Unavailable,
    Password,
    Input,
    Conflict,
    Database(sqlx::Error),
}

impl From<sqlx::Error> for Error {
    fn from(error: sqlx::Error) -> Self {
        Self::Database(error)
    }
}

pub(crate) const WRITE_CONFLICT: &str =
    "Outro processamento bloqueou a alteração. Revise os dados e tente novamente.";
pub(crate) const WRITE_UNAVAILABLE: &str =
    "Não foi possível confirmar a alteração. Confira o registro antes de tentar novamente.";

pub(crate) fn mutation_error(error: &sqlx::Error) -> Option<(StatusCode, &'static str)> {
    match error
        .as_database_error()
        .and_then(|error| error.code())
        .as_deref()
    {
        Some("55P03" | "40P01" | "40001") => Some((StatusCode::CONFLICT, WRITE_CONFLICT)),
        Some("57014" | "25P04") => Some((StatusCode::SERVICE_UNAVAILABLE, WRITE_UNAVAILABLE)),
        _ if matches!(
            error,
            sqlx::Error::Io(_) | sqlx::Error::Protocol(_) | sqlx::Error::PoolTimedOut
        ) =>
        {
            Some((StatusCode::SERVICE_UNAVAILABLE, WRITE_UNAVAILABLE))
        }
        _ => None,
    }
}

impl IntoResponse for Error {
    fn into_response(self) -> Response {
        let (status, message) = match self {
            Self::Session => (StatusCode::UNAUTHORIZED, "Sua sessão terminou. Entre novamente para continuar."),
            Self::Authentication => (StatusCode::UNAUTHORIZED, "Não foi possível entrar. Confira os dados ou solicite acesso novamente."),
            Self::Denied => (StatusCode::FORBIDDEN, "Você não tem permissão para esta operação."),
            Self::Origin => (StatusCode::FORBIDDEN, "A solicitação não pôde ser validada. Abra a plataforma pelo endereço configurado e recarregue a página."),
            Self::Busy => (StatusCode::TOO_MANY_REQUESTS, "Muitas tentativas. Aguarde antes de tentar novamente."),
            Self::Password => (StatusCode::BAD_REQUEST, "Use uma senha de 8 a 1024 caracteres, com até 1024 bytes."),
            Self::Input => (StatusCode::BAD_REQUEST, "Confira os dados informados."),
            Self::Conflict => (StatusCode::CONFLICT, "A alteração deixaria a plataforma sem administrador recuperável ou conflita com um cadastro existente."),
            Self::Database(ref error) => mutation_error(error).unwrap_or((StatusCode::SERVICE_UNAVAILABLE, "A plataforma está temporariamente indisponível.")),
            Self::Unavailable => (StatusCode::SERVICE_UNAVAILABLE, "A plataforma está temporariamente indisponível."),
        };
        (
            status,
            [(header::CACHE_CONTROL, "no-store")],
            axum::Json(serde_json::json!({ "message": message })),
        )
            .into_response()
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}
impl std::error::Error for Error {}

pub async fn audit_change(
    tx: &mut Transaction<'_, Postgres>,
    who: &Principal,
    action: &str,
    resource: &str,
    target: Option<String>,
    company: Option<i64>,
    job: Option<i64>,
) -> sqlx::Result<()> {
    sqlx::query("INSERT INTO audit.events(actor_id,actor_kind,action,resource,target,company_id,outcome,request_id,job_id,scope_kind,company_scope)
                 VALUES($1,'user',$2,$3,$4,$5,'success',$6,$7, CASE WHEN $5 IS NOT NULL THEN 'companies' WHEN $3 IN ('access','user','session','catalog','profile','rubric','person') THEN 'platform' ELSE 'unknown' END, CASE WHEN $5 IS NOT NULL THEN ARRAY[$5] ELSE ARRAY[]::bigint[] END)")
        .bind(who.user_id).bind(action).bind(resource).bind(target).bind(company)
        .bind(who.request_id).bind(job).execute(&mut **tx).await?;
    Ok(())
}

async fn audit_denial(
    db: &PgPool,
    who: Option<&Principal>,
    entry: accounts::Entry,
    action: &str,
    outcome: &str,
    subject: Option<Uuid>,
) {
    let _ = sqlx::query(
        "INSERT INTO audit.events(actor_id,actor_kind,action,resource,outcome,request_id,scope_kind,source_ip,subject_id)
                        VALUES($1,$2,$3,'access',$4,$5,'platform',$6::inet,$7)",
    )
    .bind(who.map(|p| p.user_id))
    .bind(if who.is_some() { "user" } else { "anonymous" })
    .bind(action)
    .bind(outcome)
    .bind(entry.request)
    .bind(entry.source.to_string())
    .bind(subject)
    .execute(db)
    .await;
}
