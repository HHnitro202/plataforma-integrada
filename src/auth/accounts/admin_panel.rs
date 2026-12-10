use super::{
    admin_access::url_value,
    admin_jobs,
    admin_system::{self, AdminRuntime},
    pages, Error, Principal, Result, Service,
};
use axum::{
    extract::{Extension, Query, State},
    http::HeaderMap,
    response::Html,
};
use serde::Deserialize;
use std::fmt::Write;
use uuid::Uuid;

const IDLE_MINUTES: i64 = 5;
pub(super) const PAGE_SIZE: i64 = 50;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Section {
    Overview,
    Users,
    Sessions,
    Audit,
    Roles,
    Companies,
    Jobs,
    Security,
    Health,
    Settings,
    Diagnostics,
    Help,
}

pub(super) async fn render(
    service: &Service,
    who: &Principal,
    section: Section,
    title: &str,
    body: &str,
) -> Html<String> {
    let (console, audit) = tokio::join!(
        bounded_read(who.can_open_admin_console(&service.pool)),
        bounded_read(who.has_global(&service.pool, "audit.read")),
    );
    render_navigation(
        section,
        title,
        body,
        console.unwrap_or_default(),
        audit.unwrap_or_default(),
    )
}

fn render_navigation(
    section: Section,
    title: &str,
    body: &str,
    console: bool,
    audit: bool,
) -> Html<String> {
    let entry = if console {
        "/administracao"
    } else {
        "/administracao/auditoria"
    };
    let mut content = format!(
        r#"<p class="admin-crumb"><a href="/">Plataforma</a> / <a href="{entry}">Administração</a> / {title}</p><nav class="admin-nav" aria-label="Painel administrativo">"#,
    );
    for (item, href, label) in [
        (Section::Overview, "/administracao", "Visão geral"),
        (Section::Users, "/administracao/usuarios", "Usuários"),
        (
            Section::Roles,
            "/administracao/funcoes",
            "Funções e permissões",
        ),
        (
            Section::Companies,
            "/administracao/empresas",
            "Acesso às empresas",
        ),
        (
            Section::Jobs,
            "/administracao/processamentos",
            "Processamentos",
        ),
        (Section::Security, "/administracao/seguranca", "Segurança"),
        (Section::Health, "/administracao/saude", "Saúde do sistema"),
        (
            Section::Settings,
            "/administracao/configuracoes",
            "Configurações",
        ),
        (
            Section::Diagnostics,
            "/administracao/diagnostico",
            "Diagnóstico",
        ),
        (
            Section::Help,
            "/administracao/ajuda",
            "Ajuda administrativa",
        ),
        (Section::Sessions, "/administracao/sessoes", "Sessões"),
        (Section::Audit, "/administracao/auditoria", "Auditoria"),
    ] {
        let visible = if matches!(item, Section::Audit | Section::Security) {
            audit
        } else {
            console
        };
        if !visible {
            continue;
        }
        let current = if item == section {
            r#" aria-current="page""#
        } else {
            ""
        };
        write!(content, r#"<a href="{href}"{current}>{label}</a>"#).expect("String");
    }
    content.push_str("</nav>");
    pages::admin_page(title, &content, body)
}

const LIVE_SESSIONS: &str = "FROM auth.sessions s JOIN auth.users u ON u.id=s.user_id
    WHERE s.revoked_at IS NULL AND u.disabled_at IS NULL
      AND s.credential_version=u.credential_version
      AND s.idle_until>clock_timestamp() AND s.absolute_until>clock_timestamp()";

pub(super) async fn overview(
    State(service): State<Service>,
    Extension(who): Extension<Principal>,
    Query(filters): Query<Filters>,
    runtime: Option<Extension<AdminRuntime>>,
) -> Result<Html<String>> {
    who.require_admin_console(&service.pool).await?;
    let range = admin_jobs::days(filters.days.or(Some(7)))?;
    let (accounts, sessions, companies, jobs, audit_allowed, health) = tokio::join!(
        bounded_read(account_metrics(&service)),
        bounded_read(session_metrics(&service)),
        bounded_read(who.scope(&service.pool, "companies.access")),
        bounded_read(admin_jobs::activity(&service, &who, range)),
        bounded_read(who.has_global(&service.pool, "audit.read")),
        admin_system::health_card(&service, runtime.as_ref().map(|r| &r.0)),
    );
    let audit_allowed = audit_allowed.unwrap_or_default();
    let mut body = String::from(r#"<dl class="admin-metrics">"#);
    if let Some((users, disabled, activation, rotation)) = accounts {
        for (label, value, href) in [
            ("Contas cadastradas", users, "/administracao/usuarios"),
            (
                "Contas habilitadas",
                users - disabled,
                "/administracao/usuarios?status=enabled",
            ),
            (
                "Contas desabilitadas",
                disabled,
                "/administracao/usuarios?status=disabled",
            ),
            (
                "Aguardando ativação",
                activation,
                "/administracao/usuarios?status=pending",
            ),
            (
                "Troca de senha pendente",
                rotation,
                "/administracao/usuarios?status=rotation",
            ),
        ] {
            metric(&mut body, label, value, href);
        }
    } else {
        unavailable(&mut body, "Contas cadastradas");
    }
    if let Some(scope) = &companies {
        metric(
            &mut body,
            "Empresas autorizadas",
            scope.len() as i64,
            "/administracao/empresas",
        );
    } else {
        unavailable(&mut body, "Empresas autorizadas");
    }
    if let Some((active, recent, online_users)) = sessions {
        for (label, count) in [
            ("Sessões vigentes", active),
            ("Sessões ociosas", active - recent),
            ("Pessoas com sessão vigente", online_users),
        ] {
            metric(&mut body, label, count, "/administracao/sessoes");
        }
    } else {
        unavailable(&mut body, "Sessões vigentes");
    }
    if let Some((counts, _)) = &jobs {
        for state in ["queued", "held", "running", "completed", "failed"] {
            let value = counts
                .iter()
                .filter(|(code, _)| code == state || (state == "completed" && code == "done"))
                .map(|(_, count)| count)
                .sum();
            let href = format!("/administracao/processamentos?state={state}&amp;days=90");
            metric(&mut body, admin_jobs::job_status(state), value, &href);
        }
    } else {
        unavailable(&mut body, "Processamentos");
    }
    body.push_str("</dl><h2>Estado operacional</h2>");
    body.push_str(&health);
    body.push_str(r#"<p><a href="/administracao/saude">Ver saúde do sistema</a></p><h2>Atividade</h2><form method="get" class="admin-filters">"#);
    body.push_str(&admin_jobs::range_select(range));
    body.push_str("<button>Atualizar período</button></form>");
    if let Some((_, days)) = jobs {
        if days.iter().any(|(_, submitted, _, _)| *submitted != 0) {
            chart(
                &mut body,
                "Processamentos por data de envio",
                ["Enviados", "Concluídos", "Falharam"],
                &days,
            );
        } else {
            body.push_str("<p>Nenhum processamento visível neste período.</p>");
        }
    } else {
        body.push_str("<p>O histórico de processamentos está temporariamente indisponível.</p>");
    }
    if audit_allowed {
        let (entries, recent) = tokio::join!(
            bounded_read(auth_activity(&service, range)),
            bounded_read(recent_events(
                &service,
                companies.as_deref().unwrap_or_default()
            )),
        );
        if let Some(entries) = entries {
            chart(
                &mut body,
                &format!("Entradas nos últimos {range} dias"),
                ["Entradas", "Recusas", "Bloqueios por limite"],
                &entries,
            );
        } else {
            body.push_str("<p>A atividade de autenticação está temporariamente indisponível.</p>");
        }
        body.push_str("<h2>Eventos recentes</h2>");
        match recent {
            Some(recent) if recent.is_empty() => {
                body.push_str("<p>Nenhum evento de auditoria visível.</p>")
            }
            Some(recent) => {
                body.push_str("<ul>");
                for (when, action, outcome) in recent {
                    write!(
                        body,
                        "<li>{when} · {}</li>",
                        pages::escape(event_label(&action, &outcome))
                    )
                    .unwrap();
                }
                body.push_str("</ul>");
            }
            None => {
                body.push_str("<p>Os eventos recentes estão temporariamente indisponíveis.</p>")
            }
        }
        body.push_str(r#"<p><a href="/administracao/auditoria">Abrir auditoria</a> · <a href="/administracao/seguranca">Ver indicadores de segurança</a></p>"#);
    }
    Ok(render_navigation(
        Section::Overview,
        "Painel administrativo",
        &body,
        true,
        audit_allowed,
    ))
}

fn unavailable(body: &mut String, label: &str) {
    write!(body, "<div><dt>{label}</dt><dd>Indisponível</dd></div>").unwrap();
}

async fn bounded_read<T>(load: impl std::future::Future<Output = Result<T>>) -> Option<T> {
    tokio::time::timeout(std::time::Duration::from_secs(3), load)
        .await
        .ok()?
        .ok()
}

async fn session_metrics(service: &Service) -> Result<(i64, i64, i64)> {
    Ok(sqlx::query_as(&format!(
        "SELECT count(*), count(*) FILTER (WHERE s.seen_at>clock_timestamp()-make_interval(mins=>$1)),
                count(DISTINCT s.user_id) {LIVE_SESSIONS}"
    ))
    .bind(IDLE_MINUTES as i32)
    .fetch_one(&service.pool)
    .await?)
}

async fn recent_events(service: &Service, scope: &[i64]) -> Result<Vec<(String, String, String)>> {
    Ok(sqlx::query_as(
        "SELECT to_char(occurred_at,'DD/MM HH24:MI'),action,outcome FROM audit.events
         WHERE scope_kind='platform' OR (scope_kind='companies' AND company_scope <@ $1::bigint[])
         ORDER BY occurred_at DESC,id DESC LIMIT 5",
    )
    .bind(scope)
    .fetch_all(&service.pool)
    .await?)
}

async fn account_metrics(service: &Service) -> Result<(i64, i64, i64, i64)> {
    Ok(sqlx::query_as(
        "SELECT count(*),count(*) FILTER (WHERE disabled_at IS NOT NULL),
          count(*) FILTER (WHERE disabled_at IS NULL AND password_phc IS NULL),
          count(*) FILTER (WHERE disabled_at IS NULL AND password_phc IS NOT NULL AND must_change_password)
         FROM auth.users",
    ).fetch_one(&service.pool).await?)
}

async fn auth_activity(service: &Service, range: i32) -> Result<Vec<(String, i64, i64, i64)>> {
    Ok(sqlx::query_as(
        "SELECT to_char(day.start_at,'DD/MM'),
                count(e.id) FILTER (WHERE e.action='login' AND e.outcome='success'),
                count(e.id) FILTER (WHERE e.action='login' AND e.outcome='failure'),
                count(e.id) FILTER (WHERE e.action='login_rate_limited')
         FROM generate_series(date_trunc('day',now())-make_interval(days=>$1-1),
                              date_trunc('day',now()),interval '1 day') AS day(start_at)
         LEFT JOIN audit.events e ON e.scope_kind='platform'
             AND e.occurred_at>=day.start_at AND e.occurred_at<day.start_at+interval '1 day'
             AND e.action IN ('login','login_rate_limited')
         GROUP BY day.start_at ORDER BY day.start_at DESC",
    )
    .bind(range)
    .fetch_all(&service.pool)
    .await?)
}

fn metric(body: &mut String, label: &str, value: i64, href: &str) {
    write!(
        body,
        r#"<div><dt><a href="{href}">{label}</a></dt><dd>{value}</dd></div>"#
    )
    .unwrap();
}

fn chart(body: &mut String, title: &str, labels: [&str; 3], rows: &[(String, i64, i64, i64)]) {
    let max = rows
        .iter()
        .flat_map(|(_, a, b, c)| [*a, *b, *c])
        .max()
        .unwrap_or(0)
        .max(1);
    write!(body,r#"<h3>{title}</h3><div class="auth-table-wrap admin-chart" tabindex="0" role="region" aria-label="{title}"><table><thead><tr><th>Dia</th>"#).unwrap();
    for label in labels {
        write!(body, "<th>{label}</th>").unwrap();
    }
    body.push_str("</tr></thead><tbody>");
    for (day, a, b, c) in rows {
        write!(body, r#"<tr><th scope="row">{day}</th>"#).unwrap();
        for count in [a, b, c] {
            write!(body,r#"<td><meter min="0" max="{max}" value="{count}" aria-hidden="true"></meter> {count}</td>"#).unwrap();
        }
        body.push_str("</tr>");
    }
    body.push_str("</tbody></table></div>");
}

pub(super) async fn security(
    State(service): State<Service>,
    Extension(who): Extension<Principal>,
    Query(filters): Query<Filters>,
) -> Result<Html<String>> {
    who.global(&service.pool, "audit.read").await?;
    let range = admin_jobs::days(filters.days.or(Some(7)))?;
    let (_, disabled, pending, rotation) = account_metrics(&service).await?;
    let (expired,revoked):(i64,i64)=sqlx::query_as(
        "SELECT count(*) FILTER (WHERE revoked_at IS NULL AND least(idle_until,absolute_until)<=now()),
                count(*) FILTER (WHERE revoked_at IS NOT NULL) FROM auth.sessions",
    ).fetch_one(&service.pool).await?;
    let mut body = String::new();
    if !service.secure_cookies() {
        body.push_str(r#"<p class="admin-notice" role="status">HTTP direto ativo. As credenciais e o tráfego de sessão não são criptografados neste transporte.</p>"#);
    }
    body.push_str(r#"<dl class="admin-metrics">"#);
    for (label, value) in [
        ("Contas desabilitadas", disabled),
        ("Aguardando ativação", pending),
        ("Troca de senha pendente", rotation),
        ("Sessões expiradas", expired),
        ("Sessões revogadas", revoked),
    ] {
        write!(body, "<div><dt>{label}</dt><dd>{value}</dd></div>").unwrap();
    }
    body.push_str(r#"</dl><form method="get" class="admin-filters">"#);
    body.push_str(&admin_jobs::range_select(range));
    body.push_str("<button>Atualizar período</button></form>");
    chart(
        &mut body,
        "Atividade de autenticação",
        ["Entradas", "Recusas", "Bloqueios por limite"],
        &auth_activity(&service, range).await?,
    );
    body.push_str(r#"<p>Bloqueios de login são contabilizados por endereço e minuto.</p><p><a href="/administracao/auditoria?security=true">Ver eventos de segurança</a> · <a href="/administracao/auditoria?action=grant_company">Ver concessões por empresa</a> · <a href="/administracao/auditoria?action=remove_company">Ver remoções por empresa</a></p>"#);
    Ok(render(&service, &who, Section::Security, "Segurança", &body).await)
}

#[derive(Default, Deserialize)]
pub(super) struct Filters {
    page: Option<u32>,
    security: Option<bool>,
    days: Option<u32>,
    actor: Option<String>,
    action: Option<String>,
    resource: Option<String>,
    outcome: Option<String>,
    company: Option<String>,
    request: Option<String>,
    job: Option<String>,
    event: Option<i64>,
    from: Option<String>,
    to: Option<String>,
}

impl Filters {
    fn page(&self) -> u32 {
        self.page.unwrap_or(1).clamp(1, 10_000)
    }

    fn offset(&self) -> i64 {
        (i64::from(self.page()) - 1) * PAGE_SIZE
    }
}

pub(super) fn pagination(path: &str, query: &str, page: u32, more: bool) -> String {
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
    created: String,
    activity: String,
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
                to_char(s.created_at,'DD/MM/YYYY HH24:MI TZ') AS created,
                to_char(s.seen_at,'DD/MM/YYYY HH24:MI TZ') AS activity,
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
        body.push_str(r#"<div class="auth-table-wrap" tabindex="0" role="region" aria-label="Sessões vigentes"><table><thead><tr><th>Usuário</th><th>Endereço IP</th><th>Início e duração</th><th>Última atividade</th><th>Situação</th><th>Expira em</th><th>Ação</th></tr></thead><tbody>"#);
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
            write!(body, r#"<tr><th scope="row">{}{current}</th><td>{}</td><td>{}<br>há {}</td><td>{}<br>há {}</td><td>{state}</td><td>{}</td><td><details class="admin-confirm"><summary>Encerrar sessão</summary><p>O usuário será desconectado.</p><form method="post" action="/administracao/sessoes"><input type="hidden" name="user" value="{}"><input type="hidden" name="session" value="{}"><button name="action" value="revoke">Confirmar encerramento</button></form></details></td></tr>"#,
                pages::escape(&row.login), pages::escape(row.ip.as_deref().unwrap_or("Não registrado")),
                pages::escape(&row.created), duration(row.age_seconds), pages::escape(&row.activity), duration(row.idle_seconds), pages::escape(&row.expires), row.user_id, row.id).expect("String");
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
    Ok(render(
        &service,
        &who,
        Section::Sessions,
        "Sessões da plataforma",
        &body,
    )
    .await)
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
    id: i64,
    time: String,
    action: String,
    resource: String,
    outcome: String,
    actor: Option<String>,
    actor_kind: String,
    account: Option<String>,
    ip: Option<String>,
    request: Uuid,
    job_id: Option<i64>,
    attempt: Option<i32>,
    scope_kind: String,
    company_scope: Vec<i64>,
}

fn date(raw: &str) -> Result<Option<chrono::NaiveDate>> {
    if raw.is_empty() {
        return Ok(None);
    }
    chrono::NaiveDate::parse_from_str(raw, "%Y-%m-%d")
        .ok()
        .filter(|day| day.format("%Y-%m-%d").to_string() == raw)
        .map(Some)
        .ok_or(Error::Input)
}

pub(super) async fn audit(
    State(service): State<Service>,
    Extension(who): Extension<Principal>,
    Query(filters): Query<Filters>,
) -> Result<Html<String>> {
    who.global(&service.pool, "audit.read").await?;
    let scope = who.scope(&service.pool, "companies.access").await?;
    let days = admin_jobs::days(filters.days)?;
    let security = filters.security.unwrap_or_default();
    let values = [
        filters.actor.as_deref().unwrap_or("").trim(),
        filters.action.as_deref().unwrap_or("").trim(),
        filters.resource.as_deref().unwrap_or("").trim(),
        filters.outcome.as_deref().unwrap_or("").trim(),
        filters.company.as_deref().unwrap_or("").trim(),
        filters.request.as_deref().unwrap_or("").trim(),
        filters.job.as_deref().unwrap_or("").trim(),
        filters.from.as_deref().unwrap_or("").trim(),
        filters.to.as_deref().unwrap_or("").trim(),
    ];
    if values.iter().any(|value| value.len() > 128)
        || !matches!(values[3], "" | "success" | "failure" | "denied")
    {
        return Err(Error::Input);
    }
    let company = optional::<i64>(values[4])?;
    if company.is_some_and(|id| !scope.contains(&id)) {
        return Err(Error::Denied);
    }
    let from = date(values[7])?;
    let to = date(values[8])?;
    if from
        .zip(to)
        .is_some_and(|(from, to)| from > to || (to - from).num_days() > 366)
    {
        return Err(Error::Input);
    }
    let rows=sqlx::query_as::<_,AuditRow>(
        "SELECT e.id,to_char(e.occurred_at,'DD/MM/YYYY HH24:MI:SS TZ') AS time,e.action,e.resource,e.outcome,
                actor.login AS actor,e.actor_kind,subject.login AS account,host(e.source_ip) AS ip,
                e.request_id AS request,e.job_id,e.attempt,e.scope_kind,e.company_scope
         FROM audit.events e
         LEFT JOIN auth.users subject ON subject.id=e.subject_id
         LEFT JOIN auth.users actor ON actor.id=e.actor_id
         WHERE (e.scope_kind='platform' OR (e.scope_kind='companies' AND e.company_scope <@ $1::bigint[]))
           AND (e.id=$14 OR (e.occurred_at>=coalesce($12::date::timestamptz, coalesce(($13::date+1)::timestamptz,now())-make_interval(days=>$2))
                AND ($13::date IS NULL OR e.occurred_at<($13::date+1)::timestamptz)))
           AND (NOT $3 OR e.resource='access' OR e.action IN ('login','logout','change_password',
               'reset_password','revoke','disable','enable','enroll','recover_admin',
               'grant_company','remove_company','grant_global','remove_global'))
           AND ($4='' OR actor.login=$4) AND ($5='' OR e.action=$5) AND ($6='' OR e.resource=$6)
           AND ($7='' OR e.outcome=$7) AND ($8::bigint IS NULL OR $8=ANY(e.company_scope))
           AND ($9::uuid IS NULL OR e.request_id=$9) AND ($10::bigint IS NULL OR e.job_id=$10)
           AND ($14::bigint IS NULL OR e.id=$14)
         ORDER BY e.occurred_at DESC,e.id DESC LIMIT $11 OFFSET $15",
    ).bind(&scope).bind(days).bind(security).bind(values[0]).bind(values[1]).bind(values[2]).bind(values[3])
     .bind(company).bind(optional::<Uuid>(values[5])?).bind(optional::<i64>(values[6])?)
     .bind(PAGE_SIZE+1).bind(from).bind(to).bind(filters.event).bind(filters.offset())
     .fetch_all(&service.pool).await?;
    if filters.event.is_some() {
        let row = rows.first().ok_or(Error::Denied)?;
        return Ok(render(
            &service,
            &who,
            Section::Audit,
            "Evento de auditoria",
            &audit_detail(row),
        )
        .await);
    }
    let mut body = format!(
        r#"<form method="get" class="admin-filters">{}<label>Categoria <select name="security">"#,
        admin_jobs::range_select(days)
    );
    for (value, label) in [(false, "Todos"), (true, "Segurança e acesso")] {
        admin_jobs::option(&mut body, &value.to_string(), label, value == security);
    }
    body.push_str(r#"</select></label><label>Resultado <select name="outcome">"#);
    for (value, label) in [
        ("", "Todos"),
        ("success", "Sucesso"),
        ("failure", "Falha"),
        ("denied", "Negado"),
    ] {
        admin_jobs::option(&mut body, value, label, value == values[3]);
    }
    body.push_str("</select></label>");
    for (index, field, label) in [
        (0, "actor", "Conta autora"),
        (1, "action", "Código da ação"),
        (2, "resource", "Recurso"),
        (5, "request", "Referência da solicitação"),
        (6, "job", "Processamento"),
        (7, "from", "De"),
        (8, "to", "Até"),
    ] {
        let kind = if index >= 7 { "date" } else { "text" };
        write!(body,r#"<label>{label}<input type="{kind}" name="{field}" maxlength="128" value="{}"></label>"#,pages::escape(values[index])).unwrap();
    }
    body.push_str(r#"<label>Empresa <select name="company">"#);
    admin_jobs::option(&mut body, "", "Todas", company.is_none());
    let companies: Vec<(i64, String)> = sqlx::query_as(
        "SELECT id,legal_name FROM core.companies WHERE id=ANY($1) ORDER BY legal_name LIMIT 200",
    )
    .bind(scope)
    .fetch_all(&service.pool)
    .await?;
    for (id, name) in companies {
        admin_jobs::option(&mut body, &id.to_string(), &name, company == Some(id));
    }
    body.push_str(r#"</select></label><button>Filtrar</button></form>"#);
    if rows.is_empty() {
        body.push_str("<p>Nenhum evento encontrado nesta página.</p>");
    } else {
        body.push_str(r#"<div class="auth-table-wrap" tabindex="0" role="region" aria-label="Eventos de auditoria"><table><thead><tr><th>Horário</th><th>Evento</th><th>Resultado</th><th>Conta</th><th>Endereço IP</th><th>Solicitação</th><th>Detalhes</th></tr></thead><tbody>"#);
        for row in rows.iter().take(PAGE_SIZE as usize) {
            write!(body,r#"<tr><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td><a href="?event={}">Abrir evento</a></td></tr>"#,
                pages::escape(&row.time),pages::escape(event_label(&row.action,&row.outcome)),outcome_label(&row.outcome),
                pages::escape(row.account.as_deref().or(row.actor.as_deref()).unwrap_or("—")),
                pages::escape(row.ip.as_deref().unwrap_or("—")),row.request,row.id).unwrap();
        }
        body.push_str("</tbody></table></div>");
    }
    let mut params = format!("&amp;security={security}&amp;days={days}");
    for (name, value) in [
        "actor", "action", "resource", "outcome", "company", "request", "job", "from", "to",
    ]
    .into_iter()
    .zip(values)
    {
        if !value.is_empty() {
            write!(params, "&amp;{name}={}", url_value(value)).unwrap();
        }
    }
    body.push_str(&pagination(
        "/administracao/auditoria",
        &params,
        filters.page(),
        rows.len() > PAGE_SIZE as usize,
    ));
    Ok(render(
        &service,
        &who,
        Section::Audit,
        "Auditoria da plataforma",
        &body,
    )
    .await)
}

fn optional<T: std::str::FromStr>(raw: &str) -> Result<Option<T>> {
    if raw.is_empty() {
        Ok(None)
    } else {
        raw.parse().map(Some).map_err(|_| Error::Input)
    }
}

fn outcome_label(outcome: &str) -> &str {
    match outcome {
        "success" => "Sucesso",
        "failure" => "Falha",
        _ => "Negado",
    }
}

fn audit_detail(row: &AuditRow) -> String {
    let scope = if row.scope_kind == "platform" {
        "Plataforma".into()
    } else {
        row.company_scope
            .iter()
            .map(i64::to_string)
            .collect::<Vec<_>>()
            .join(", ")
    };
    let actor_kind = match row.actor_kind.as_str() {
        "user" => "Usuário",
        "console" => "Console do servidor",
        "worker" => "Processador",
        _ => "Anônimo",
    };
    let mut body = String::from(
        r#"<p><a href="/administracao/auditoria">Voltar à auditoria</a></p><dl class="admin-key-values">"#,
    );
    for (label, value) in [
        ("Data e hora", row.time.clone()),
        ("Ação", row.action.clone()),
        ("Recurso", row.resource.clone()),
        ("Resultado", outcome_label(&row.outcome).into()),
        ("Autor", row.actor.clone().unwrap_or(actor_kind.into())),
        ("Escopo", scope),
        ("Solicitação", row.request.to_string()),
        (
            "Processamento",
            row.job_id.map_or("—".into(), |id| id.to_string()),
        ),
        (
            "Tentativa",
            row.attempt
                .map_or("—".into(), |attempt| attempt.to_string()),
        ),
    ] {
        write!(body, "<dt>{label}</dt><dd>{}</dd>", pages::escape(&value)).unwrap();
    }
    body.push_str("</dl>");
    body
}
