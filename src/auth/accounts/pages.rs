use super::{session, Error, Principal, Result, Service};
use axum::{
    extract::{Extension, State},
    http::{HeaderMap, StatusCode},
    response::{Html, IntoResponse, Response},
};
use std::fmt::Write;
use subtle::ConstantTimeEq;
use uuid::Uuid;

fn escape(text: &str) -> String {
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

const AUTH_STYLES: &str = include_str!("../../../style/auth.css");

fn page(title: &str, body: &str) -> Html<String> {
    Html(format!(
        r#"<!DOCTYPE html><html lang="pt-BR"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1"><title>{title} | Plataforma Integrada</title><style>{AUTH_STYLES}</style></head><body><main class="auth-page"><nav aria-label="Conta"><a href="/">Visão geral</a> · <a href="/conta/senha">Alterar senha</a> · <a href="/conta/sessoes">Sessões ativas</a> · <a href="/ajuda">Ajuda</a></nav><h1>{title}</h1>{body}</main></body></html>"#
    ))
}

pub fn denied_page() -> Response {
    (StatusCode::FORBIDDEN, page("Acesso negado", "<p>Seu usuário não tem permissão para acessar esta página. Solicite acesso à pessoa responsável pela administração.</p>")).into_response()
}

fn login_body(csrf: &str, error: &str) -> String {
    format!(
        r#"{error}<form method="post" action="/entrar"><input type="hidden" name="csrf" value="{csrf}"><label>Nome de usuário <input name="login" autocomplete="username" maxlength="128" required autofocus></label><label>Senha <input type="password" name="password" autocomplete="current-password" maxlength="1024" required></label><button type="submit">Entrar</button></form><p><a href="/ativar-conta">Ativar conta ou redefinir senha</a></p>"#
    )
}

pub fn login_failed(csrf: &str) -> Response {
    (StatusCode::UNAUTHORIZED, page("Entrar", &login_body(&escape(csrf), "<p role=\"alert\">Não foi possível entrar. Confira os dados ou solicite acesso novamente.</p>"))).into_response()
}

pub async fn login(State(service): State<Service>, headers: HeaderMap) -> Result<Response> {
    entry(&service, headers, "Entrar", |token| login_body(token, ""))
}

pub async fn activation(State(service): State<Service>, headers: HeaderMap) -> Result<Response> {
    entry(
        &service,
        headers,
        "Ativar conta ou redefinir senha",
        |token| {
            format!(
                r#"<form method="post" action="/ativar-conta"><input type="hidden" name="csrf" value="{token}"><label>Código recebido <input name="token" maxlength="64" autocomplete="one-time-code" required></label><label>Nova senha <input type="password" name="password" autocomplete="new-password" minlength="15" maxlength="1024" required></label><button type="submit">Salvar senha</button></form><p><a href="/entrar">Voltar para Entrar</a></p>"#
            )
        },
    )
}

fn entry(
    service: &Service,
    headers: HeaderMap,
    title: &str,
    body: impl FnOnce(&str) -> String,
) -> Result<Response> {
    let token = session::cookie(service, &headers, session::Cookie::Entry)
        .map_or_else(super::crypto::token, Ok)?;
    let mut response = page(title, &body(&token)).into_response();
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

fn protect_forms(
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
) -> Result<Html<String>> {
    Ok(page(
        "Alterar senha",
        &protect_forms(
            &service,
            format!(
                r#"{}<form method="post"><label>Senha atual <input type="password" name="current" autocomplete="current-password" maxlength="1024" required></label><label>Nova senha <input type="password" name="password" autocomplete="new-password" minlength="15" maxlength="1024" required></label><button type="submit">Salvar senha</button></form>{}"#,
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
    ))
}

pub fn challenge(secret: &str) -> Response {
    page("Código de acesso", &format!(r#"<p>Entregue este código por um canal privado. Ele expira em 30 minutos e permite um único uso em <a href="/ativar-conta">Ativar conta ou redefinir senha</a>.</p><p><output>{}</output></p><a href="/administracao/usuarios">Voltar à administração</a>"#, escape(secret))).into_response()
}

pub async fn sessions(
    State(service): State<Service>,
    headers: HeaderMap,
    Extension(who): Extension<Principal>,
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
    body.push_str(r#"</tbody></table></div><form method="post"><button name="session" value="all">Encerrar todas as minhas sessões</button></form><form method="post" action="/sair"><button>Sair</button></form>"#);
    body.push_str(&help_link("sessao"));
    Ok(page(
        "Sessões ativas",
        &protect_forms(&service, body, &headers, &who)?,
    ))
}

type UserRow = (Uuid, String, bool, bool, Vec<String>);
pub async fn users(
    State(service): State<Service>,
    headers: HeaderMap,
    Extension(who): Extension<Principal>,
) -> Result<Html<String>> {
    users_page(&service, &headers, &who, None).await
}

pub(super) async fn users_page(
    service: &Service,
    headers: &HeaderMap,
    who: &Principal,
    retry: Option<(&super::administration::AdminEdit, &str)>,
) -> Result<Html<String>> {
    who.global(&service.pool, "users.manage").await?;
    let users: Vec<UserRow> = sqlx::query_as(
        "SELECT u.id,u.login,u.disabled_at IS NOT NULL,u.password_phc IS NOT NULL,
        ARRAY(SELECT role FROM auth.global_roles g WHERE g.user_id=u.id ORDER BY role)
        FROM auth.users u ORDER BY login LIMIT 200",
    )
    .fetch_all(&service.pool)
    .await?;
    let companies: Vec<(i64, String)> =
        sqlx::query_as("SELECT id,legal_name FROM core.companies ORDER BY legal_name,id LIMIT 500")
            .fetch_all(&service.pool)
            .await?;
    let grants: Vec<(Uuid, i64, String, String)> = sqlx::query_as(
        "SELECT r.user_id,r.company_id,c.legal_name,r.role FROM auth.company_roles r
        JOIN core.companies c ON c.id=r.company_id ORDER BY c.legal_name,r.role LIMIT 3000",
    )
    .fetch_all(&service.pool)
    .await?;
    let sessions: Vec<(Uuid, Uuid, String)> = sqlx::query_as(
        "SELECT user_id,id,to_char(seen_at,'YYYY-MM-DD HH24:MI TZ')
       FROM auth.sessions WHERE revoked_at IS NULL AND idle_until>clock_timestamp()
       AND absolute_until>clock_timestamp() ORDER BY seen_at DESC LIMIT 1000",
    )
    .fetch_all(&service.pool)
    .await?;
    Ok(page(
        "Administração de usuários",
        &protect_forms(
            service,
            user_body(users, companies, grants, sessions, retry),
            headers,
            who,
        )?,
    ))
}

fn user_body(
    users: Vec<UserRow>,
    companies: Vec<(i64, String)>,
    grants: Vec<(Uuid, i64, String, String)>,
    sessions: Vec<(Uuid, Uuid, String)>,
    retry: Option<(&super::administration::AdminEdit, &str)>,
) -> String {
    let (draft, alert) = retry.map_or((None, String::new()), |(input, message)| {
        (
            Some(input),
            format!("<p role=\"alert\">{}</p>", escape(message)),
        )
    });
    let login_value = escape(draft.and_then(|entry| entry.login.as_deref()).unwrap_or(""));
    let mut body = format!(
        r#"{alert}<h2>Criar conta</h2><form method="post"><label>Nome de usuário <input name="login" value="{login_value}" required minlength="3" maxlength="128" pattern="[A-Za-z0-9][A-Za-z0-9._+\-]{{2,127}}"></label><button name="action" value="create">Criar e gerar código</button></form><h2>Usuários cadastrados</h2><p>Administradores têm acesso a todas as empresas. Use as permissões por empresa para operadores e leitores.</p>"#,
    );
    for (id, login, disabled, enrolled, roles) in users {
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
        write!(body,r#"<details{open}><summary>{} · {status} · {}</summary><form method="post"><input type="hidden" name="user" value="{id}"><button name="action" value="{edit}">{label}</button><button name="action" value="reset">Gerar código de recuperação</button><button name="action" value="revoke">Encerrar todas as sessões</button></form><h3>Permissões da plataforma</h3><form method="post"><input type="hidden" name="user" value="{id}"><label>Perfil <select name="role"><option value="administrator"{administrator}>Administrador</option><option value="maintenance"{maintenance}>Manutenção restrita</option></select></label><button name="action" value="grant_global">Conceder</button><button name="action" value="remove_global">Remover</button></form><h3>Empresas autorizadas</h3><ul>"#,
            escape(&login), names.join(", ")).expect("String");
        for (_, _, name, role) in grants.iter().filter(|row| row.0 == id) {
            let role = if role == "operator" {
                "Operador"
            } else {
                "Leitor"
            };
            write!(body, "<li>{} · {role}</li>", escape(name)).expect("String");
        }
        write!(body,r#"</ul><form method="post"><input type="hidden" name="user" value="{id}"><label>Empresa <select name="company" required>{options}</select></label><label>Perfil <select name="role"><option value="operator"{operator}>Operador</option><option value="viewer"{viewer}>Leitor</option></select></label><button name="action" value="grant_company">Conceder</button><button name="action" value="remove_company">Remover</button></form><h3>Sessões ativas</h3>"#).expect("String");
        for (_, session, seen) in sessions.iter().filter(|row| row.0 == id) {
            write!(body, r#"<form method="post"><input type="hidden" name="user" value="{id}"><input type="hidden" name="session" value="{session}"><span>Última atividade {}</span><button name="action" value="revoke">Encerrar sessão</button></form>"#,escape(seen)).expect("String");
        }
        body.push_str("</details>");
    }
    body.push_str(&help_link("usuarios"));
    body
}

pub async fn audit(
    State(service): State<Service>,
    Extension(who): Extension<Principal>,
) -> Result<Html<String>> {
    who.global(&service.pool, "audit.read").await?;
    let scope = who.scope(&service.pool, "companies.access").await?;
    let rows: Vec<(String, String, String, String)> = sqlx::query_as(
        "SELECT to_char(occurred_at,'YYYY-MM-DD HH24:MI:SS TZ'),
       action,outcome,request_id::text FROM audit.events
       WHERE scope_kind='platform' OR (scope_kind='companies' AND company_scope <@ $1::bigint[])
       ORDER BY id DESC LIMIT 100",
    )
    .bind(scope)
    .fetch_all(&service.pool)
    .await?;
    let mut body = String::from(
        r#"<div class="auth-table-wrap" tabindex="0" role="region" aria-label="Eventos de auditoria"><table><thead><tr><th>Horário</th><th>Ação</th><th>Resultado</th><th>Solicitação</th></tr></thead><tbody>"#,
    );
    for (time, action, outcome, request) in rows {
        write!(
            body,
            "<tr><td>{}</td><td>{}</td><td>{}</td><td>{}</td></tr>",
            escape(&time),
            escape(&action),
            escape(&outcome),
            escape(&request)
        )
        .expect("String");
    }
    body.push_str("</tbody></table></div>");
    Ok(page("Auditoria", &body))
}

pub async fn help() -> Html<String> {
    page(
        "Central de ajuda",
        include_str!("../../../docs/pt-BR/acesso.html"),
    )
}
