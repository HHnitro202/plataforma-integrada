use super::{
    admin_access::url_value,
    admin_panel::{pagination, render, PAGE_SIZE},
    pages::escape,
    Error, Principal, Result, Service,
};
use crate::app_shell::{Screen, ShellSession};
use axum::{
    extract::{Extension, Query, State},
    response::Html,
};
use serde::Deserialize;
use std::fmt::Write;

// Keep this visibility rule in sync with ingest_jobs::repository::history.
const VISIBLE: &str = "
WITH visible AS (
 SELECT q.id, q.kind, b.owner_user, u.login,
   CASE WHEN i.state='queued' AND NOT EXISTS (
     SELECT FROM jobs.legacy_publication_approvals a WHERE a.job_id=q.id AND a.source_hash=i.source_hash
   ) THEN 'held' ELSE coalesce(i.state,q.status) END AS state,
   q.created_at, i.started_at, coalesce(i.finished_at,q.completed_at) AS finished_at,
   i.worker_ms, i.xml_documents, i.attempts, i.max_attempts, i.error_code,
   ARRAY(SELECT DISTINCT v.company_id FROM auth.published_import_companies v
     WHERE v.import_id=i.id AND v.company_id IS NOT NULL ORDER BY v.company_id) AS companies
 FROM jobs.queue q
 LEFT JOIN esocial.archive_imports i ON i.job_id=q.id
 LEFT JOIN esocial.import_batches b ON b.id=i.batch_id
 LEFT JOIN auth.users u ON u.id=b.owner_user
 WHERE ($3::int IS NULL OR q.created_at>=now()-make_interval(days=>$3))
   AND (($4::bool AND i.id IS NULL AND q.kind='system.probe')
   OR (i.id IS NOT NULL AND cardinality($2::bigint[])>0 AND (
     (i.state <> 'completed' AND b.owner_user=$1)
     OR (i.state='completed' AND EXISTS (
         SELECT FROM auth.published_import_companies v WHERE v.import_id=i.id)
       AND NOT EXISTS (SELECT FROM auth.published_import_companies v WHERE v.import_id=i.id
         AND (v.company_id IS NULL OR NOT(v.company_id=ANY($2))))))))
)";

#[derive(Default, Deserialize)]
pub(super) struct JobFilters {
    page: Option<u32>,
    days: Option<u32>,
    state: Option<String>,
    module: Option<String>,
    owner: Option<String>,
    company: Option<String>,
}

pub(super) fn days(value: Option<u32>) -> Result<i32> {
    match value.unwrap_or(30) {
        days @ (1 | 7 | 30 | 90) => Ok(days as i32),
        _ => Err(Error::Input),
    }
}

pub(super) fn range_select(value: i32) -> String {
    let mut options = String::from(r#"<label>Período <select name="days">"#);
    for day in [1, 7, 30, 90] {
        let selected = if day == value { " selected" } else { "" };
        write!(
            options,
            r#"<option value="{day}"{selected}>Últimos {day} dias</option>"#
        )
        .unwrap();
    }
    options.push_str("</select></label>");
    options
}

fn status(code: &str) -> &str {
    match code {
        "queued" => "Na fila",
        "held" => "Aguardando aprovação de manutenção",
        "running" => "Em execução",
        "completed" | "done" => "Concluído",
        "failed" => "Falhou",
        "receiving" => "Recebendo",
        _ => "Estado desconhecido",
    }
}

#[derive(sqlx::FromRow)]
struct Job {
    id: i64,
    kind: String,
    state: String,
    login: Option<String>,
    companies: String,
    created: String,
    started: Option<String>,
    finished: Option<String>,
    worker_ms: Option<i64>,
    xml_documents: Option<i64>,
    attempts: Option<i32>,
    max_attempts: Option<i32>,
    error_code: Option<String>,
}

pub(super) async fn jobs(
    State(service): State<Service>,
    Extension(who): Extension<Principal>,
    Extension(shell): Extension<ShellSession>,
    Query(filter): Query<JobFilters>,
) -> Result<Html<String>> {
    who.global(&service.pool, "users.manage").await?;
    let scope = who.scope(&service.pool, "imports.history").await?;
    let range = days(filter.days)?;
    let page = filter.page.unwrap_or(1).clamp(1, 10_000);
    let state = filter.state.as_deref().unwrap_or("");
    let module = filter.module.as_deref().unwrap_or("");
    let owner = filter.owner.as_deref().unwrap_or("").trim();
    let company = match filter.company.as_deref().unwrap_or("").trim() {
        "" => None,
        value => Some(
            value
                .parse::<i64>()
                .ok()
                .filter(|id| scope.contains(id))
                .ok_or(Error::Input)?,
        ),
    };
    if !matches!(
        state,
        "" | "queued" | "held" | "running" | "completed" | "failed"
    ) || !matches!(module, "" | "esocial" | "platform")
        || owner.chars().count() > 128
    {
        return Err(Error::Input);
    }
    let query = format!(
        "{VISIBLE}
      SELECT id,kind,state,login,created_at::text AS created,started_at::text AS started,
             finished_at::text AS finished,worker_ms,xml_documents,attempts,max_attempts,
             error_code,
             coalesce((SELECT string_agg(c.legal_name, ', ' ORDER BY c.legal_name)
               FROM core.companies c WHERE c.id=ANY(companies)), '—') AS companies
      FROM visible WHERE ($5='' OR state=$5 OR ($5='completed' AND state='done'))
        AND ($6='' OR ($6='platform')=(kind='system.probe'))
        AND ($7='' OR login=$7)
        AND ($8::bigint IS NULL OR $8=ANY(companies))
      ORDER BY created_at DESC,id DESC LIMIT $9 OFFSET $10"
    );
    let rows = sqlx::query_as::<_, Job>(&query)
        .bind(who.user_id)
        .bind(&scope)
        .bind(range)
        .bind(true)
        .bind(state)
        .bind(module)
        .bind(owner)
        .bind(company)
        .bind(PAGE_SIZE + 1)
        .bind((i64::from(page) - 1) * PAGE_SIZE)
        .fetch_all(&service.pool)
        .await?;
    let companies = sqlx::query_as::<_, (i64, String)>(
        "SELECT id,legal_name FROM core.companies WHERE id=ANY($1) ORDER BY legal_name LIMIT 200",
    )
    .bind(&scope)
    .fetch_all(&service.pool)
    .await?;
    let mut body = format!(
        r#"<p>Acompanhe a fila da plataforma e as importações que sua conta pode consultar. Uma aprovação pendente deve ser tratada pela manutenção.</p><form method="get" class="admin-filters">{}<label>Módulo <select name="module">"#,
        range_select(range)
    );
    for (value, label) in [
        ("", "Todos"),
        ("esocial", "eSocial"),
        ("platform", "Plataforma"),
    ] {
        option(&mut body, value, label, module == value);
    }
    body.push_str(r#"</select></label><label>Situação <select name="state">"#);
    option(&mut body, "", "Todas", state.is_empty());
    for value in ["queued", "held", "running", "completed", "failed"] {
        option(&mut body, value, status(value), value == state);
    }
    body.push_str(r#"</select></label><label>Empresa verificada <select name="company">"#);
    option(&mut body, "", "Todas", company.is_none());
    for (id, name) in companies {
        option(&mut body, &id.to_string(), &name, company == Some(id));
    }
    write!(body,r#"</select></label><label>Responsável <input name="owner" maxlength="128" value="{}"></label><button>Filtrar</button></form>"#,escape(owner)).unwrap();
    if !scope.is_empty() {
        body.push_str(r#"<p><a href="/esocial/importacoes">Abrir histórico de importações e ações disponíveis</a></p>"#);
    }
    if rows.is_empty() {
        body.push_str("<p>Nenhum processamento encontrado no período.</p>");
    } else {
        body.push_str(r#"<div class="auth-table-wrap" tabindex="0" role="region" aria-label="Processamentos"><table><thead><tr><th>Processamento</th><th>Situação</th><th>Empresa</th><th>Responsável</th><th>Envio / início / fim</th><th>Duração</th><th>Progresso</th><th>Tentativas</th></tr></thead><tbody>"#);
        for row in rows.iter().take(PAGE_SIZE as usize) {
            let kind = if row.kind == "system.probe" {
                "Verificação da fila"
            } else {
                "Importação eSocial"
            };
            let issue = row
                .error_code
                .as_deref()
                .filter(|_| row.state != "held")
                .map_or(String::new(), |code| {
                    format!(" · {}", escape(crate::ingest_page::error_label(code)))
                });
            let runtime = row
                .worker_ms
                .filter(|ms| *ms > 0)
                .map_or("—".to_owned(), |ms| format!("{ms} ms"));
            let progress = row
                .xml_documents
                .map_or("—".to_owned(), |count| format!("{count} XML registrados"));
            let attempts = row
                .attempts
                .zip(row.max_attempts)
                .map_or("—".to_owned(), |(used, max)| format!("{used} / {max}"));
            write!(body,"<tr><th>#{id} · {kind}</th><td>{state}{issue}</td><td>{companies}</td><td>{owner}</td><td>{created}<br>{started}<br>{finished}</td><td>{runtime}</td><td>{progress}</td><td>{attempts}</td></tr>",
                id=row.id,state=status(&row.state),companies=escape(&row.companies),owner=escape(row.login.as_deref().unwrap_or("Não atribuído")),
                created=escape(&row.created),started=escape(row.started.as_deref().unwrap_or("—")),finished=escape(row.finished.as_deref().unwrap_or("—"))).unwrap();
        }
        body.push_str("</tbody></table></div>");
    }
    let params = format!(
        "&amp;days={range}&amp;module={module}&amp;state={state}&amp;owner={}&amp;company={}",
        url_value(owner),
        company.map_or(String::new(), |id| id.to_string())
    );
    body.push_str(&pagination(
        "/administracao/processamentos",
        &params,
        page,
        rows.len() > PAGE_SIZE as usize,
    ));
    Ok(render(&shell, Screen::Jobs, "Processamentos", &body))
}

pub(super) fn option(body: &mut String, value: &str, label: &str, selected: bool) {
    let marker = if selected { " selected" } else { "" };
    write!(
        body,
        r#"<option value="{}"{marker}>{}</option>"#,
        escape(value),
        escape(label)
    )
    .unwrap();
}

pub(super) async fn activity(
    service: &Service,
    who: &Principal,
    range: i32,
) -> Result<(Vec<(String, i64)>, Vec<(String, i64, i64, i64)>)> {
    let scope = who.scope(&service.pool, "imports.history").await?;
    let counts = sqlx::query_as(&format!(
        "{VISIBLE} SELECT state,count(*) FROM visible GROUP BY state ORDER BY state"
    ))
    .bind(who.user_id)
    .bind(&scope)
    .bind(None::<i32>)
    .bind(true)
    .fetch_all(&service.pool)
    .await?;
    let chart=sqlx::query_as(&format!("{VISIBLE}
      SELECT to_char(d.day,'DD/MM'),
       count(v.id),count(v.id) FILTER (WHERE v.state IN ('completed','done')),
       count(v.id) FILTER (WHERE v.state='failed')
      FROM generate_series(date_trunc('day',now())-make_interval(days=>$3-1), date_trunc('day',now()),interval '1 day') d(day)
      LEFT JOIN visible v ON v.created_at>=d.day AND v.created_at<d.day+interval '1 day'
      GROUP BY d.day ORDER BY d.day"))
      .bind(who.user_id).bind(&scope).bind(range).bind(true).fetch_all(&service.pool).await?;
    Ok((counts, chart))
}

pub(super) fn job_status(code: &str) -> &str {
    status(code)
}
