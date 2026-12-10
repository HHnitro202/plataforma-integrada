use super::super::crypto::MIN_PASSWORD_CHARS;
use super::{session, Error, Principal, Result, Service};
use crate::app_shell::{native_page, Screen, ShellSession};
use axum::{
    extract::{Extension, Query, State},
    http::{HeaderMap, StatusCode},
    response::{Html, IntoResponse, Response},
};
use std::fmt::Write;
use subtle::ConstantTimeEq;
use uuid::Uuid;

pub(super) fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

pub fn help_link(topic: &str) -> String {
    format!(
        r#"<a class="auth-help" href="/ajuda#{}">Ajuda sobre esta tela</a>"#,
        escape(topic)
    )
}

pub fn denied_page(shell: ShellSession) -> Response {
    let page = native_page(
        "Acesso negado",
        r#"<p class="notice">Seu usuário não tem permissão para abrir esta página. Solicite acesso à pessoa responsável pela administração.</p><p><a href="/">Voltar à visão geral</a></p>"#,
        Some((None, shell)),
    );
    (StatusCode::FORBIDDEN, page).into_response()
}

fn login_body(csrf: &str, error: &str) -> String {
    format!(
        r#"{error}<form method="post" action="/entrar"><input type="hidden" name="csrf" value="{csrf}"><label>Nome de usuário <input name="login" autocomplete="username" maxlength="128" required autofocus></label><label>Senha <input type="password" name="password" autocomplete="current-password" maxlength="1024" required></label><button type="submit">Entrar</button></form><p><a href="/ativar-conta">Ativar conta ou redefinir senha</a></p><p><a href="/ajuda#primeiro-acesso">Ajuda com o primeiro acesso</a></p>"#
    )
}

pub fn login_failed(csrf: &str) -> Response {
    (StatusCode::UNAUTHORIZED, native_page("Entrar", &login_body(&escape(csrf), "<p role=\"alert\">Não foi possível entrar. Confira os dados ou solicite acesso novamente.</p>"), None)).into_response()
}

pub async fn login(State(service): State<Service>, headers: HeaderMap) -> Result<Response> {
    entry(&service, headers, "Entrar", |token| login_body(token, ""))
}

const ACTIVATION_TITLE: &str = "Ativar conta ou redefinir senha";

fn activation_body(token: &str, feedback: &str) -> String {
    format!(
        r#"{feedback}<form method="post" action="/ativar-conta"><input type="hidden" name="csrf" value="{token}"><label>Código recebido <input name="token" maxlength="64" autocomplete="one-time-code" required></label><label>Nova senha <input type="password" name="password" autocomplete="new-password" minlength="{MIN_PASSWORD_CHARS}" maxlength="1024" required></label><button type="submit">Salvar senha</button></form><p><a href="/entrar">Voltar para entrar</a></p><p><a href="/ajuda#ativacao">Ajuda com a ativação</a></p>"#
    )
}

pub async fn activation(State(service): State<Service>, headers: HeaderMap) -> Result<Response> {
    entry(&service, headers, ACTIVATION_TITLE, |token| {
        activation_body(token, "")
    })
}

pub(super) fn activation_failed(csrf: &str, status: StatusCode, message: &str) -> Response {
    let feedback = format!(r#"<p role="alert">{}</p>"#, escape(message));
    let page = native_page(
        ACTIVATION_TITLE,
        &activation_body(&escape(csrf), &feedback),
        None,
    );
    (status, page).into_response()
}

fn entry(
    service: &Service,
    headers: HeaderMap,
    title: &str,
    body: impl FnOnce(&str) -> String,
) -> Result<Response> {
    let token = session::cookie(service, &headers, session::Cookie::Entry)
        .map_or_else(super::crypto::token, Ok)?;
    let mut response = native_page(title, &body(&token), None).into_response();
    session::set_cookie(
        service,
        response.headers_mut(),
        session::Cookie::Entry,
        &token,
        900,
    )?;
    Ok(response)
}

pub fn check_entry(service: &Service, headers: &HeaderMap, token: &str) -> Result<()> {
    if session::cookie(service, headers, session::Cookie::Entry)
        .is_some_and(|cookie| bool::from(cookie.as_bytes().ct_eq(token.as_bytes())))
    {
        Ok(())
    } else {
        Err(Error::Origin)
    }
}

pub(super) fn protect_forms(
    service: &Service,
    body: String,
    headers: &HeaderMap,
    who: &Principal,
) -> Result<String> {
    let token = session::cookie(service, headers, session::Cookie::Csrf).ok_or(Error::Session)?;
    session::require_form_csrf(&token, who)?;
    Ok(body.replace(
        "</form>",
        &format!(r#"<input type="hidden" name="csrf" value="{token}"></form>"#),
    ))
}

pub async fn password(
    State(service): State<Service>,
    headers: HeaderMap,
    Extension(who): Extension<Principal>,
    Extension(shell): Extension<ShellSession>,
) -> Result<Html<String>> {
    Ok(native_page(
        "Alterar senha",
        &protect_forms(
            &service,
            format!(
                r#"{}<form method="post"><label>Senha atual <input type="password" name="current" autocomplete="current-password" maxlength="1024" required></label><label>Nova senha <input type="password" name="password" autocomplete="new-password" minlength="{MIN_PASSWORD_CHARS}" maxlength="1024" required></label><button type="submit">Salvar senha</button></form>{}"#,
                if who.must_change_password {
                    "<p>Troque a senha temporária para acessar a plataforma.</p>"
                } else {
                    ""
                },
                help_link("senha")
            ),
            &headers,
            &who,
        )?,
        Some((Some(Screen::Password), shell)),
    ))
}

pub(super) fn challenge(shell: &ShellSession, secret: &str) -> Response {
    super::admin_panel::render(
        shell,
        Screen::Users,
        "Código de acesso",
        &format!(
            r#"<p>Entregue este código por um canal privado. Ele expira em 30 minutos e permite um único uso em <a href="/ativar-conta">Ativar conta ou redefinir senha</a>.</p><p><output>{}</output></p><a href="/administracao/usuarios">Voltar à administração</a>"#,
            escape(secret),
        ),
    )
    .into_response()
}

pub async fn sessions(
    State(service): State<Service>,
    headers: HeaderMap,
    Extension(who): Extension<Principal>,
    Extension(shell): Extension<ShellSession>,
) -> Result<Html<String>> {
    let list: Vec<(Uuid,String,String)> = sqlx::query_as("SELECT id,to_char(created_at,'YYYY-MM-DD HH24:MI TZ'),
        to_char(seen_at,'YYYY-MM-DD HH24:MI TZ') FROM auth.sessions WHERE user_id=$1 AND revoked_at IS NULL
        AND idle_until>clock_timestamp() AND absolute_until>clock_timestamp() ORDER BY seen_at DESC LIMIT 100")
        .bind(who.user_id).fetch_all(&service.pool).await?;
    let mut body = String::from(
        r#"<div class="auth-table-wrap" tabindex="0" role="region" aria-label="Sessões ativas"><table><thead><tr><th>Entrada</th><th>Última atividade</th><th>Ação</th></tr></thead><tbody>"#,
    );
    for (session, created, seen) in list {
        let current = if session == who.session_id {
            " (sessão atual)"
        } else {
            ""
        };
        write!(body,r#"<tr><td>{created}{current}</td><td>{seen}</td><td><form method="post"><button name="session" value="{session}">Encerrar sessão</button></form></td></tr>"#).expect("String");
    }
    body.push_str(r#"</tbody></table></div><form method="post"><button name="session" value="all">Encerrar todas as minhas sessões</button></form><form id="sair" method="post" action="/sair"><button>Sair</button></form>"#);
    body.push_str(&help_link("sessao"));
    Ok(native_page(
        "Sessões ativas",
        &protect_forms(&service, body, &headers, &who)?,
        Some((Some(Screen::Sessions), shell)),
    ))
}

#[derive(sqlx::FromRow)]
struct UserRow {
    id: Uuid,
    login: String,
    disabled: bool,
    enrolled: bool,
    roles: Vec<String>,
    created: String,
    signed_in: Option<String>,
    active: i64,
    rotation: bool,
}

#[derive(Default, serde::Deserialize)]
pub struct UserFilters {
    q: Option<String>,
    status: Option<String>,
    page: Option<u32>,
}

pub async fn users(
    State(service): State<Service>,
    headers: HeaderMap,
    Extension(who): Extension<Principal>,
    Extension(shell): Extension<ShellSession>,
    Query(filters): Query<UserFilters>,
) -> Result<Html<String>> {
    render_users(&service, &headers, &who, &shell, None, filters).await
}

pub(super) async fn users_page(
    service: &Service,
    headers: &HeaderMap,
    who: &Principal,
    shell: &ShellSession,
    retry: Option<(&super::administration::AdminEdit, &str)>,
) -> Result<Html<String>> {
    let filters = UserFilters::default();
    render_users(service, headers, who, shell, retry, filters).await
}

async fn render_users(
    service: &Service,
    headers: &HeaderMap,
    who: &Principal,
    shell: &ShellSession,
    retry: Option<(&super::administration::AdminEdit, &str)>,
    filters: UserFilters,
) -> Result<Html<String>> {
    use super::{
        admin_access::url_value,
        admin_jobs::option,
        admin_panel::{pagination, render, PAGE_SIZE},
    };
    who.global(&service.pool, "users.manage").await?;
    let scope = who.scope(&service.pool, "companies.access").await?;
    let q = filters.q.as_deref().unwrap_or("").trim();
    let status = filters.status.as_deref().unwrap_or("");
    let page = filters.page.unwrap_or(1).clamp(1, 10_000);
    if q.len() > 128 || !matches!(status, "" | "enabled" | "disabled" | "pending" | "rotation") {
        return Err(Error::Input);
    }
    let mut users:Vec<UserRow>=sqlx::query_as(
        "WITH directory AS (
            SELECT id,login,disabled_at,password_phc IS NOT NULL AS enrolled,
                 created_at,must_change_password AS rotation,credential_version
            FROM auth.users WHERE ($1='' OR strpos(login,lower($1))>0)
              AND ($2='' OR ($2='enabled' AND disabled_at IS NULL)
                 OR ($2='disabled' AND disabled_at IS NOT NULL)
                 OR ($2='pending' AND disabled_at IS NULL AND password_phc IS NULL)
                 OR ($2='rotation' AND disabled_at IS NULL AND password_phc IS NOT NULL AND must_change_password))
              AND ($5::uuid IS NULL OR id=$5)
            ORDER BY login LIMIT $3 OFFSET $4
        ), logins AS (
            SELECT e.actor_id,max(e.occurred_at) AS last_at FROM audit.events e
            JOIN directory d ON d.id=e.actor_id
            WHERE e.scope_kind='platform' AND e.action='login' AND e.outcome='success' GROUP BY e.actor_id
        ), live AS (
            SELECT s.user_id,count(*) AS total FROM auth.sessions s JOIN directory d ON d.id=s.user_id
            WHERE s.revoked_at IS NULL AND d.disabled_at IS NULL
              AND s.idle_until>now() AND s.absolute_until>now()
              AND s.credential_version=d.credential_version GROUP BY s.user_id
        )
        SELECT d.id,d.login,d.disabled_at IS NOT NULL AS disabled,d.enrolled,d.rotation,
          ARRAY(SELECT role FROM auth.global_roles g WHERE g.user_id=d.id ORDER BY role) AS roles,
          to_char(d.created_at,'DD/MM/YYYY') AS created,to_char(l.last_at,'DD/MM/YYYY HH24:MI TZ') AS signed_in,
          coalesce(live.total,0) AS active
        FROM directory d LEFT JOIN logins l ON l.actor_id=d.id LEFT JOIN live ON live.user_id=d.id
        ORDER BY d.login",
    ).bind(q).bind(status).bind(PAGE_SIZE+1).bind((i64::from(page)-1)*PAGE_SIZE)
     .bind(retry.and_then(|(input,_)|input.user)).fetch_all(&service.pool).await?;
    let more = users.len() > PAGE_SIZE as usize;
    users.truncate(PAGE_SIZE as usize);
    let ids: Vec<_> = users.iter().map(|row| row.id).collect();
    let companies:Vec<(i64,String)>=sqlx::query_as(
        "SELECT id,legal_name FROM core.companies WHERE id=ANY($1) ORDER BY legal_name,id LIMIT 500",
    ).bind(&scope).fetch_all(&service.pool).await?;
    let grants: Vec<(Uuid, i64, String, String)> = sqlx::query_as(
        "SELECT r.user_id,r.company_id,c.legal_name,r.role FROM auth.company_roles r
         JOIN core.companies c ON c.id=r.company_id WHERE r.user_id=ANY($1) AND c.id=ANY($2)
         ORDER BY c.legal_name,r.role LIMIT 3000",
    )
    .bind(ids)
    .bind(scope)
    .fetch_all(&service.pool)
    .await?;

    let mut search = format!(
        r#"<form method="get" class="admin-filters"><label>Nome de usuário <input name="q" maxlength="128" value="{}"></label><label>Situação <select name="status">"#,
        escape(q)
    );
    for (value, label) in [
        ("", "Todas"),
        ("enabled", "Habilitado"),
        ("disabled", "Desabilitado"),
        ("pending", "Aguardando ativação"),
        ("rotation", "Troca de senha pendente"),
    ] {
        option(&mut search, value, label, value == status);
    }
    search.push_str("</select></label><button>Buscar</button></form>");
    let mut body = user_body(users, companies, grants, retry, &search);
    body.push_str(&pagination(
        "/administracao/usuarios",
        &format!("&amp;q={}&amp;status={status}", url_value(q)),
        page,
        more,
    ));
    Ok(render(
        shell,
        Screen::Users,
        "Administração de usuários",
        &protect_forms(service, body, headers, who)?,
    ))
}

fn user_body(
    users: Vec<UserRow>,
    companies: Vec<(i64, String)>,
    grants: Vec<(Uuid, i64, String, String)>,
    retry: Option<(&super::administration::AdminEdit, &str)>,
    search: &str,
) -> String {
    let (draft, alert) = retry.map_or((None, String::new()), |(input, message)| {
        (
            Some(input),
            format!("<p role=\"alert\">{}</p>", escape(message)),
        )
    });
    let login_value = escape(draft.and_then(|entry| entry.login.as_deref()).unwrap_or(""));
    let selected_role = draft
        .and_then(|entry| entry.initial_role.as_deref())
        .unwrap_or("");
    let selected_company = draft
        .and_then(|entry| entry.initial_company.as_deref())
        .and_then(|id| id.parse::<i64>().ok());
    let mut body = format!(
        r#"{alert}<h2>Criar conta</h2><form method="post"><label>Nome de usuário <input name="login" value="{login_value}" required minlength="3" maxlength="128" pattern="[A-Za-z0-9][A-Za-z0-9._+\-]{{2,127}}"></label><label>Perfil inicial <select name="initial_role">"#,
    );
    for (role, label) in [
        ("", "Sem permissão inicial"),
        ("operator", "Operador"),
        ("viewer", "Leitor"),
        ("administrator", "Administrador"),
    ] {
        let selected = if role == selected_role {
            " selected"
        } else {
            ""
        };
        write!(body, r#"<option value="{role}"{selected}>{label}</option>"#).expect("String");
    }
    body.push_str(r#"</select></label><label>Empresa para Operador ou Leitor <select name="initial_company"><option value="">Selecione</option>"#);
    for (id, name) in &companies {
        let selected = if Some(*id) == selected_company {
            " selected"
        } else {
            ""
        };
        write!(
            body,
            r#"<option value="{id}"{selected}>{}</option>"#,
            escape(name)
        )
        .expect("String");
    }
    body.push_str(r#"</select></label><button name="action" value="create">Criar e gerar código</button></form><h2>Usuários cadastrados</h2><p>O acesso depende das permissões registradas no perfil e dos vínculos por empresa.</p>"#);
    body.push_str(search);
    if users.is_empty() {
        body.push_str("<p>Nenhuma conta encontrada nesta página.</p>");
    }
    for UserRow {
        id,
        login,
        disabled,
        enrolled,
        roles,
        created,
        signed_in,
        active,
        rotation,
    } in users
    {
        let current = draft.filter(|entry| entry.user == Some(id));
        let open = if current.is_some() { " open" } else { "" };
        let selected = |role| {
            if current.and_then(|entry| entry.role.as_deref()) == Some(role) {
                " selected"
            } else {
                ""
            }
        };
        let administrator = selected("administrator");
        let maintenance = selected("maintenance");
        let operator = selected("operator");
        let viewer = selected("viewer");
        let mut options = String::new();
        for (company, name) in &companies {
            let choice = if current.and_then(|entry| entry.company) == Some(*company) {
                " selected"
            } else {
                ""
            };
            write!(
                options,
                r#"<option value="{company}"{choice}>{}</option>"#,
                escape(name)
            )
            .expect("String");
        }
        let status = if disabled {
            "Desabilitado"
        } else if enrolled {
            "Habilitado"
        } else {
            "Aguardando ativação"
        };
        let edit = if disabled { "enable" } else { "disable" };
        let label = if disabled { "Habilitar" } else { "Desabilitar" };
        let names: Vec<_> = roles
            .iter()
            .filter_map(|role| match role.as_str() {
                "administrator" => Some("Administrador"),
                "maintenance" => Some("Manutenção restrita"),
                _ => None,
            })
            .collect();
        write!(body,r#"<details{open}><summary>{} · {status} · {} · {active} sessões</summary><form method="post"><input type="hidden" name="user" value="{id}"><button name="action" value="{edit}">{label}</button><button name="action" value="reset">Gerar código de recuperação</button></form><details class="admin-confirm"><summary>Encerrar todas as sessões</summary><p>Confirme para desconectar a conta em todos os dispositivos.</p><form method="post"><input type="hidden" name="user" value="{id}"><button name="action" value="revoke">Confirmar encerramento</button></form></details><h3>Permissões da plataforma</h3><form method="post"><input type="hidden" name="user" value="{id}"><label>Perfil <select name="role"><option value="administrator"{administrator}>Administrador</option><option value="maintenance"{maintenance}>Manutenção restrita</option></select></label><button name="action" value="grant_global">Conceder</button><button name="action" value="remove_global">Remover</button></form><h3>Empresas autorizadas</h3><ul>"#,
            escape(&login), if names.is_empty() { "Sem perfil global".to_owned() } else { names.join(", ") }).expect("String");
        let mut assignments = 0;
        for (_, _, name, role) in grants.iter().filter(|row| row.0 == id) {
            assignments += 1;
            let role = if role == "operator" {
                "Operador"
            } else {
                "Leitor"
            };
            write!(body, "<li>{} · {role}</li>", escape(name)).expect("String");
        }
        if assignments == 0 {
            body.push_str("<li>Nenhum vínculo direto visível.</li>");
        }
        write!(body,r#"</ul><p>Criada em {created} · Último acesso: {} · {}</p><p><a href="/administracao/funcoes?user={id}">Permissões efetivas</a> · <a href="/administracao/empresas?user={id}">Consultar vínculos</a></p>"#,
            escape(signed_in.as_deref().unwrap_or("Sem registro")),if rotation && enrolled { "Troca de senha pendente" } else { "Sem troca obrigatória pendente" }).unwrap();
        write!(body,r#"<form method="post"><input type="hidden" name="user" value="{id}"><label>Empresa <select name="company" required>{options}</select></label><label>Perfil <select name="role"><option value="operator"{operator}>Operador</option><option value="viewer"{viewer}>Leitor</option></select></label><button name="action" value="grant_company">Conceder</button><button name="action" value="remove_company">Remover</button></form>"#).expect("String");
        body.push_str("</details>");
    }
    body.push_str(&help_link("usuarios"));
    body
}

pub async fn help(shell: Option<Extension<ShellSession>>) -> Html<String> {
    native_page(
        "Central de ajuda",
        include_str!("../../../docs/pt-BR/acesso.html"),
        shell.map(|Extension(shell)| (Some(Screen::Help), shell)),
    )
}
