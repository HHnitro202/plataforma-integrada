use super::{admin_panel::render, pages::escape, Principal, Result, Service};
use crate::app_shell::{Screen, ShellSession};
use crate::{auth::TransportMode, ingest_jobs};
use axum::{
    extract::{Extension, State},
    response::Html,
};
use std::{
    fmt::Write,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::{
    sync::{Mutex, Semaphore},
    time::timeout,
};

#[derive(Clone)]
pub struct AdminRuntime {
    ingestion: Option<ingest_jobs::Config>,
    mode: TransportMode,
    start: Instant,
    cache: Arc<Mutex<Option<(Instant, Checks)>>>,
    disk_probe: Arc<Semaphore>,
}

impl AdminRuntime {
    pub fn new(ingestion: Option<ingest_jobs::Config>, mode: TransportMode) -> Self {
        Self {
            ingestion,
            mode,
            start: Instant::now(),
            cache: Arc::new(Mutex::new(None)),
            disk_probe: Arc::new(Semaphore::new(1)),
        }
    }

    async fn checks(&self, service: &Service) -> Checks {
        let mut cache = self.cache.lock().await;
        if let Some((checked, result)) = &*cache {
            if checked.elapsed() < Duration::from_secs(30) {
                return result.clone();
            }
        }
        let database = async {
            let start = Instant::now();
            query(sqlx::query_scalar::<_, i32>("SELECT 1").fetch_one(&service.pool)).await?;
            Some(start.elapsed().as_millis())
        };
        let worker = async {
            match &self.ingestion {
                Some(config) => query(ingest_jobs::admin_worker(&service.pool, config)).await,
                None => Some(false),
            }
        };
        let disk = async {
            let Some(config) = self.ingestion.clone() else {
                return Disk::Unavailable;
            };
            let Ok(permit) = self.disk_probe.clone().try_acquire_owned() else {
                return Disk::Unknown;
            };
            match timeout(
                Duration::from_secs(1),
                tokio::task::spawn_blocking(move || {
                    let _permit = permit;
                    config.admin_disk()
                }),
            )
            .await
            {
                Ok(Ok(Ok(bytes))) => Disk::Available(bytes),
                Ok(Ok(Err(_))) => Disk::Unavailable,
                _ => Disk::Unknown,
            }
        };
        let migrations = query(sqlx::query_scalar::<_,Option<bool>>(
            "SELECT CASE WHEN has_table_privilege(to_regclass('public._sqlx_migrations'), 'SELECT')
                    THEN true ELSE NULL END").fetch_one(&service.pool));
        let (database, worker, disk, ledger_visible) =
            tokio::join!(database, worker, disk, migrations);
        // The application role normally cannot read the SQLx migration ledger.
        let schema = if ledger_visible.flatten() == Some(true) {
            query(
                sqlx::query_scalar::<_, Option<i64>>(
                    "SELECT max(version) FROM public._sqlx_migrations WHERE success",
                )
                .fetch_one(&service.pool),
            )
            .await
            .flatten()
        } else {
            None
        };
        let checked = Checks {
            database,
            worker,
            disk,
            schema,
        };
        *cache = Some((Instant::now(), checked.clone()));
        checked
    }

    fn mode(&self) -> &'static str {
        match self.mode {
            TransportMode::Http => "HTTP direto",
            TransportMode::Https => "HTTPS nativo",
            TransportMode::Proxy => "Proxy confiável com HTTPS",
        }
    }
}

async fn query<T>(f: impl std::future::Future<Output = sqlx::Result<T>>) -> Option<T> {
    timeout(Duration::from_secs(2), f).await.ok()?.ok()
}

#[derive(Clone)]
struct Checks {
    database: Option<u128>,
    worker: Option<bool>,
    disk: Disk,
    schema: Option<i64>,
}

#[derive(Clone)]
enum Disk {
    Available(u64),
    Unavailable,
    Unknown,
}

fn status(worker: Option<bool>) -> &'static str {
    match worker {
        Some(true) => "Disponível",
        Some(false) => "Indisponível",
        None => "Desconhecido",
    }
}

fn disk_display(value: &Disk) -> String {
    match value {
        Disk::Available(bytes) => format!(
            "Disponível · {:.2} GiB livres no volume",
            *bytes as f64 / 1073741824.0
        ),
        Disk::Unavailable => "Indisponível".into(),
        Disk::Unknown => "Desconhecido".into(),
    }
}

fn app_metadata(
    runtime: &AdminRuntime,
    service: &Service,
    checks: &Checks,
) -> Vec<(&'static str, String)> {
    let build = option_env!("PLATFORM_BUILD_ID").unwrap_or("Não informado nesta compilação");
    let expected = sqlx::migrate!()
        .iter()
        .last()
        .map(|migration| migration.version);
    vec![
        (
            "Aplicação",
            format!("Disponível · versão {}", env!("CARGO_PKG_VERSION")),
        ),
        ("Identificador da compilação", build.into()),
        (
            "Tempo de atividade",
            format!("{} min", runtime.start.elapsed().as_secs() / 60),
        ),
        ("Transporte", runtime.mode().into()),
        (
            "Banco de dados",
            checks.database.map_or_else(
                || "Indisponível ou tempo limite atingido".into(),
                |ms| format!("Disponível · consulta em {ms} ms"),
            ),
        ),
        (
            "Conexões do banco",
            format!(
                "{} abertas · {} ociosas · limite {}",
                service.pool.size(),
                service.pool.num_idle(),
                service.pool.options().get_max_connections()
            ),
        ),
        ("Processador eSocial", status(checks.worker).into()),
        ("Armazenamento gerenciado", disk_display(&checks.disk)),
        (
            "Versão do esquema",
            match checks.schema.zip(expected) {
                Some((actual, expected)) if actual == expected => {
                    format!("Versão registrada {actual} · coincide com a aplicação")
                }
                Some((actual, expected)) => {
                    format!("Atenção · instalada {actual}, esperada {expected}")
                }
                None => "Desconhecida · histórico de migração fora do alcance do serviço".into(),
            },
        ),
        (
            "Cópias de segurança",
            "Não monitoradas pela aplicação".into(),
        ),
    ]
}

pub(super) async fn health_card(service: &Service, runtime: Option<&AdminRuntime>) -> String {
    let Some(runtime) = runtime else {
        return "<p>Verificações de infraestrutura indisponíveis.</p>".into();
    };
    let checks = runtime.checks(service).await;
    format!(
        "<p>Aplicação disponível · Banco {} · Processador eSocial {} · Armazenamento {}</p>",
        if checks.database.is_some() {
            "disponível"
        } else {
            "indisponível"
        },
        status(checks.worker).to_lowercase(),
        disk_display(&checks.disk)
    )
}

pub(super) async fn health(
    State(service): State<Service>,
    Extension(who): Extension<Principal>,
    Extension(shell): Extension<ShellSession>,
    runtime: Option<Extension<AdminRuntime>>,
) -> Result<Html<String>> {
    who.global(&service.pool, "users.manage").await?;
    let mut body=String::from("<p>As verificações são reutilizadas por até 30 segundos. Uma falha no processador eSocial não impede consultas existentes.</p>");
    if let Some(Extension(runtime)) = runtime {
        body.push_str(r#"<div class="auth-table-wrap" tabindex="0" role="region" aria-label="Componentes"><table><thead><tr><th>Componente</th><th>Situação</th></tr></thead><tbody>"#);
        for (label, value) in app_metadata(&runtime, &service, &runtime.checks(&service).await) {
            write!(
                body,
                "<tr><th scope=\"row\">{label}</th><td>{}</td></tr>",
                escape(&value)
            )
            .unwrap();
        }
        body.push_str("</tbody></table></div>");
    } else {
        body.push_str("<p>Verificações de infraestrutura indisponíveis.</p>");
    }
    body.push_str(r#"<p><a href="/administracao/processamentos">Consultar fila visível</a> · <a href="/administracao/diagnostico">Abrir diagnóstico</a></p>"#);
    Ok(render(&shell, Screen::Health, "Saúde do sistema", &body))
}

pub(super) async fn diagnostics(
    State(service): State<Service>,
    Extension(who): Extension<Principal>,
    Extension(shell): Extension<ShellSession>,
    runtime: Option<Extension<AdminRuntime>>,
) -> Result<Html<String>> {
    who.global(&service.pool, "users.manage").await?;
    let mut body=String::from("<p>Copie este resumo ao solicitar suporte. Ele contém somente o estado operacional da aplicação.</p>");
    if let Some(Extension(runtime)) = runtime {
        body.push_str(r#"<pre tabindex="0" aria-label="Resumo técnico">"#);
        for (label, value) in app_metadata(&runtime, &service, &runtime.checks(&service).await) {
            writeln!(body, "{label} — {}", escape(&value)).unwrap();
        }
        body.push_str("</pre>");
    } else {
        body.push_str("<p>Resumo indisponível.</p>");
    }
    Ok(render(&shell, Screen::Diagnostics, "Diagnóstico", &body))
}

pub(super) async fn settings(
    State(service): State<Service>,
    Extension(who): Extension<Principal>,
    Extension(shell): Extension<ShellSession>,
    runtime: Option<Extension<AdminRuntime>>,
) -> Result<Html<String>> {
    who.global(&service.pool, "users.manage").await?;
    let mode = runtime
        .as_ref()
        .map_or("Desconhecido", |runtime| runtime.0.mode());
    let body=format!("<p>Os valores abaixo vêm da configuração do serviço. Alterações de implantação exigem reinício.</p><dl class=\"admin-key-values\"><dt>Transporte</dt><dd>{mode}</dd><dt>Prazo de inatividade da sessão</dt><dd>{} min</dd><dt>Prazo máximo da sessão</dt><dd>{} min</dd><dt>Credenciais, chaves e armazenamento</dt><dd>Gerenciados no servidor</dd></dl><p>Ajustes de usuários e permissões ficam nas respectivas seções administrativas.</p>",service.idle/60,service.absolute/60);
    Ok(render(&shell, Screen::Settings, "Configurações", &body))
}

pub(super) async fn help(
    State(service): State<Service>,
    Extension(who): Extension<Principal>,
    Extension(shell): Extension<ShellSession>,
) -> Result<Html<String>> {
    who.global(&service.pool, "users.manage").await?;
    Ok(render(
        &shell,
        Screen::AdminHelp,
        "Ajuda administrativa",
        include_str!("admin_help.html"),
    ))
}
