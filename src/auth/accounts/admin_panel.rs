use super::{pages, Error, Principal, Result, Service};
use axum::{
    extract::{Extension, Query, State},
    http::HeaderMap,
    response::Html,
};
use serde::Deserialize;
use std::fmt::Write;
use uuid::Uuid;

const IDLE_MINUTES: i64 = 5;
const PAGE_SIZE: i64 = 50;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Section {
    Overview,
    Users,
    Sessions,
    Audit,
}

pub(super) fn render(section: Section, title: &str, body: &str) -> Html<String> {
    let mut content = String::from(r#"<nav class="admin-nav" aria-label="Painel administrativo">"#);
    for (item, href, label) in [
        (Section::Overview, "/administracao", "Visão geral"),
        (
            Section::Users,
            "/administracao/usuarios",
            "Usuários e permissões",
        ),
        (Section::Sessions, "/administracao/sessoes", "Sessões"),
        (Section::Audit, "/administracao/auditoria", "Auditoria"),
    ] {
        let current = if item == section {
            r#" aria-current="page""#
        } else {
            ""
        };
        write!(content, r#"<a href="{href}"{current}>{label}</a>"#).expect("String");
    }
    content.push_str("</nav>");
    content.push_str(body);
    pages::page(title, &content)
}

const LIVE_SESSIONS: &str = "FROM auth.sessions s JOIN auth.users u ON u.id=s.user_id
    WHERE s.revoked_at IS NULL AND u.disabled_at IS NULL
      AND s.credential_version=u.credential_version
      AND s.idle_until>clock_timestamp() AND s.absolute_until>clock_timestamp()";

pub(super) async fn overview(
    State(service): State<Service>,
    Extension(who): Extension<Principal>,
) -> Result<Html<String>> {
    who.global(&service.pool, "users.manage").await?;
    who.global(&service.pool, "audit.read").await?;
    let (active, recent, online_users): (i64, i64, i64) = sqlx::query_as(&format!(
        "SELECT count(*),
                count(*) FILTER (WHERE s.seen_at>clock_timestamp()-make_interval(mins=>$1)),
                count(DISTINCT s.user_id) {LIVE_SESSIONS}"
    ))
    .bind(IDLE_MINUTES as i32)
    .fetch_one(&service.pool)
    .await?;
    let (enabled, awaiting_activation): (i64, i64) = sqlx::query_as(
        "SELECT count(*) FILTER (WHERE disabled_at IS NULL AND password_phc IS NOT NULL),
                count(*) FILTER (WHERE disabled_at IS NULL AND password_phc IS NULL)
         FROM auth.users",
    )
    .fetch_one(&service.pool)
    .await?;
    let (signed_in, rejected, limited): (i64, i64, i64) = sqlx::query_as(
        "SELECT count(DISTINCT actor_id) FILTER (WHERE action='login' AND outcome='success'),
                count(*) FILTER (WHERE action='login' AND outcome='failure'
                    AND occurred_at>=now()-interval '24 hours'),
                count(*) FILTER (WHERE action='login_rate_limited'
                    AND occurred_at>=now()-interval '24 hours')
         FROM audit.events WHERE scope_kind='platform' AND occurred_at>=now()-interval '7 days'",
    )
    .fetch_one(&service.pool)
    .await?;

    let mut body = String::from(r#"<dl class="admin-metrics">"#);
    for (label, value) in [
        ("Usuários habilitados", enabled),
        ("Contas aguardando ativação", awaiting_activation),
        ("Usuários com sessão vigente", online_users),
        ("Sessões com atividade recente", recent),
        ("Sessões ociosas", active - recent),
        ("Usuários que entraram · últimos 7 dias", signed_in),
        ("Credenciais recusadas · últimas 24 h", rejected),
        ("Bloqueios por limite de login · últimas 24 h", limited),
    ] {
        write!(body, "<div><dt>{label}</dt><dd>{value}</dd></div>").expect("String");
    }
    body.push_str("</dl><p>Uma sessão fica ociosa após 5 minutos sem atividade. A sessão continua disponível até expirar ou ser encerrada.</p>");

    let days: Vec<(String, i64, i64, i64)> = sqlx::query_as(
        "SELECT to_char(day.start_at,'DD/MM/YYYY'),
                count(e.id) FILTER (WHERE e.action='login' AND e.outcome='success'),
                count(e.id) FILTER (WHERE e.action='login' AND e.outcome='failure'),
                count(e.id) FILTER (WHERE e.action='login_rate_limited')
         FROM generate_series(date_trunc('day',now())-interval '6 days',
                              date_trunc('day',now()),interval '1 day') AS day(start_at)
         LEFT JOIN audit.events e ON e.scope_kind='platform'
             AND e.occurred_at>=day.start_at AND e.occurred_at<day.start_at+interval '1 day'
             AND e.action IN ('login','login_rate_limited')
         GROUP BY day.start_at ORDER BY day.start_at DESC",
    )
    .fetch_all(&service.pool)
    .await?;
    body.push_str(r#"<h2>Entradas nos últimos 7 dias</h2><div class="auth-table-wrap" tabindex="0" role="region" aria-label="Entradas por dia"><table><thead><tr><th>Data</th><th>Entradas</th><th>Recusas</th><th>Bloqueios por limite</th></tr></thead><tbody>"#);
    for (day, success, failures, blocks) in days {
        write!(body, "<tr><th scope=\"row\">{day}</th><td>{success}</td><td>{failures}</td><td>{blocks}</td></tr>").expect("String");
    }
    body.push_str("</tbody></table></div><p>Bloqueios são agrupados por endereço e minuto. O total de entradas conta logins, inclusive os de uma mesma pessoa.</p>");
    Ok(render(Section::Overview, "Painel administrativo", &body))
}

#[derive(Default, Deserialize)]
pub(super) struct Filters {
    page: Option<u32>,
    security: Option<bool>,
    days: Option<u32>,
}

impl Filters {
    fn page(&self) -> u32 {
        self.page.unwrap_or(1).clamp(1, 10_000)
    }

    fn offset(&self) -> i64 {
        (i64::from(self.page()) - 1) * PAGE_SIZE
    }
}

fn pagination(path: &str, query: &str, page: u32, more: bool) -> String {
    let mut body = format!(
        r#"<nav class="admin-pagination" aria-label="Paginação"><span>Página {page}</span>"#
    );
    if page > 1 {
        write!(
            body,
            r#"<a href="{path}?page={}{}">Anterior</a>"#,
            page - 1,
            query
        )
        .expect("String");
    }
    if more {
        write!(
            body,
            r#"<a href="{path}?page={}{}">Próxima</a>"#,
            page + 1,
            query
        )
        .expect("String");
    }
    body.push_str("</nav>");
    body
}

#[derive(sqlx::FromRow)]
struct SessionRow {
    id: Uuid,
    user_id: Uuid,
    login: String,
    ip: Option<String>,
    age_seconds: i64,
    idle_seconds: i64,
    expires: String,
}

fn duration(seconds: i64) -> String {
    if seconds < 60 {
        format!("{} s", seconds.max(0))
    } else if seconds < 3600 {
        format!("{} min", seconds / 60)
    } else {
        format!("{} h {:02} min", seconds / 3600, seconds % 3600 / 60)
    }
}

pub(super) async fn sessions(
    State(service): State<Service>,
    Extension(who): Extension<Principal>,
    Query(filters): Query<Filters>,
    headers: HeaderMap,
) -> Result<Html<String>> {
    who.global(&service.pool, "users.manage").await?;
    let rows = sqlx::query_as::<_, SessionRow>(&format!(
        "SELECT s.id,s.user_id,u.login,host(s.last_ip) AS ip,
                extract(epoch FROM clock_timestamp()-s.created_at)::bigint AS age_seconds,
                extract(epoch FROM clock_timestamp()-s.seen_at)::bigint AS idle_seconds,
                to_char(least(s.idle_until,s.absolute_until),'DD/MM/YYYY HH24:MI:SS TZ') AS expires
         {LIVE_SESSIONS} ORDER BY s.seen_at DESC,s.id LIMIT $1 OFFSET $2"
    ))
    .bind(PAGE_SIZE + 1)
    .bind(filters.offset())
    .fetch_all(&service.pool)
    .await?;

    let mut body = String::from("<p>Sessões vigentes de todas as contas. O IP corresponde à última atividade registrada. Uma sessão é considerada ociosa após 5 minutos sem uso. Para encerrar uma sessão, o administrador precisa ter entrado nos últimos 15 minutos.</p>");
    if rows.is_empty() {
        body.push_str("<p>Nenhuma sessão vigente nesta página.</p>");
    } else {
        body.push_str(r#"<div class="auth-table-wrap" tabindex="0" role="region" aria-label="Sessões vigentes"><table><thead><tr><th>Usuário</th><th>Endereço IP</th><th>Duração</th><th>Última atividade</th><th>Situação</th><th>Expira em</th><th>Ação</th></tr></thead><tbody>"#);
        for row in rows.iter().take(PAGE_SIZE as usize) {
            let state = if row.idle_seconds >= IDLE_MINUTES * 60 {
                "Ociosa"
            } else {
                "Atividade recente"
            };
            let current = if row.id == who.session_id {
                " (sua sessão)"
            } else {
                ""
            };
            write!(body, r#"<tr><th scope="row">{}{current}</th><td>{}</td><td>{}</td><td>há {}</td><td>{state}</td><td>{}</td><td><form method="post" action="/administracao/sessoes"><input type="hidden" name="user" value="{}"><input type="hidden" name="session" value="{}"><button name="action" value="revoke">Encerrar sessão</button></form></td></tr>"#,
                pages::escape(&row.login), pages::escape(row.ip.as_deref().unwrap_or("Não registrado")),
                duration(row.age_seconds), duration(row.idle_seconds), pages::escape(&row.expires), row.user_id, row.id).expect("String");
        }
        body.push_str("</tbody></table></div>");
    }
    body.push_str(&pagination(
        "/administracao/sessoes",
        "",
        filters.page(),
        rows.len() > PAGE_SIZE as usize,
    ));
    let body = pages::protect_forms(&service, body, &headers, &who)?;
    Ok(render(Section::Sessions, "Sessões da plataforma", &body))
}

fn event_label<'a>(action: &'a str, outcome: &str) -> &'a str {
    match (action, outcome) {
        ("login", "success") => "Entrada bem-sucedida",
        ("login", "failure") => "Credenciais recusadas",
        ("login_rate_limited", _) => "Limite de tentativas de entrada atingido",
        ("activation_rate_limited", _) => "Limite de tentativas de ativação atingido",
        ("password_rate_limited", _) => "Limite de tentativas de troca de senha atingido",
        ("activation", "failure") => "Código de ativação ou recuperação inválido ou vencido",
        ("change_password", "failure") => "Senha atual recusada",
        ("csrf", _) => "Validação de segurança da solicitação recusada",
        ("permission" | "resource", "denied") => "Acesso negado por permissão",
        ("revoke", "success") => "Sessão encerrada pela administração",
        ("disable", "success") => "Conta desabilitada",
        ("enable", "success") => "Conta habilitada",
        ("reset_password", "success") => "Senha redefinida",
        _ => action,
    }
}

#[derive(sqlx::FromRow)]
struct AuditRow {
    time: String,
    action: String,
    outcome: String,
    account: Option<String>,
    ip: Option<String>,
    request: String,
}

pub(super) async fn audit(
    State(service): State<Service>,
    Extension(who): Extension<Principal>,
    Query(filters): Query<Filters>,
) -> Result<Html<String>> {
    who.global(&service.pool, "audit.read").await?;
    let scope = who.scope(&service.pool, "companies.access").await?;
    let days = match filters.days {
        None => 30,
        Some(days @ (1 | 7 | 30)) => days as i32,
        _ => return Err(Error::Input),
    };
    let security = filters.security.unwrap_or(false);
    let rows = sqlx::query_as::<_, AuditRow>(
        "SELECT to_char(e.occurred_at,'DD/MM/YYYY HH24:MI:SS TZ') AS time,e.action,e.outcome,
                coalesce(subject.login,actor.login) AS account,host(e.source_ip) AS ip,e.request_id::text AS request
         FROM audit.events e
         LEFT JOIN auth.users subject ON subject.id=e.subject_id
         LEFT JOIN auth.users actor ON actor.id=e.actor_id
         WHERE (e.scope_kind='platform' OR (e.scope_kind='companies' AND e.company_scope <@ $1::bigint[]))
           AND e.occurred_at>=now()-make_interval(days=>$2)
           AND (NOT $3 OR e.resource='access' OR e.action IN ('login','logout','change_password',
               'reset_password','revoke','disable','enable','enroll','recover_admin',
               'grant_company','remove_company','grant_global','remove_global'))
         ORDER BY e.occurred_at DESC,e.id DESC LIMIT $4 OFFSET $5",
    )
    .bind(scope)
    .bind(days)
    .bind(security)
    .bind(PAGE_SIZE + 1)
    .bind(filters.offset())
    .fetch_all(&service.pool)
    .await?;
    let mut body = String::from(
        r#"<form method="get" class="admin-filters"><label>Eventos <select name="security">"#,
    );
    for (value, label) in [(false, "Todos"), (true, "Segurança e acesso")] {
        let selected = if value == security { " selected" } else { "" };
        write!(
            body,
            r#"<option value="{value}"{selected}>{label}</option>"#
        )
        .expect("String");
    }
    body.push_str(r#"</select></label><label>Intervalo <select name="days">"#);
    for (value, label) in [
        (1, "Últimas 24 horas"),
        (7, "Últimos 7 dias"),
        (30, "Últimos 30 dias"),
    ] {
        let selected = if value == days { " selected" } else { "" };
        write!(
            body,
            r#"<option value="{value}"{selected}>{label}</option>"#
        )
        .expect("String");
    }
    body.push_str(r#"</select></label><button>Filtrar</button></form>"#);
    if rows.is_empty() {
        body.push_str("<p>Nenhum evento encontrado nesta página.</p>");
    } else {
        body.push_str(r#"<div class="auth-table-wrap" tabindex="0" role="region" aria-label="Eventos de auditoria"><table><thead><tr><th>Horário</th><th>Evento</th><th>Resultado</th><th>Conta</th><th>Endereço IP</th><th>Solicitação</th></tr></thead><tbody>"#);
        for row in rows.iter().take(PAGE_SIZE as usize) {
            let result = match row.outcome.as_str() {
                "success" => "Sucesso",
                "failure" => "Falha",
                _ => "Negado",
            };
            write!(
                body,
                "<tr><td>{}</td><td>{}</td><td>{result}</td><td>{}</td><td>{}</td><td>{}</td></tr>",
                pages::escape(&row.time),
                pages::escape(event_label(&row.action, &row.outcome)),
                pages::escape(row.account.as_deref().unwrap_or("—")),
                pages::escape(row.ip.as_deref().unwrap_or("—")),
                pages::escape(&row.request)
            )
            .expect("String");
        }
        body.push_str("</tbody></table></div>");
    }
    body.push_str(&pagination(
        "/administracao/auditoria",
        &format!("&amp;security={security}&amp;days={days}"),
        filters.page(),
        rows.len() > PAGE_SIZE as usize,
    ));
    Ok(render(Section::Audit, "Auditoria da plataforma", &body))
}
