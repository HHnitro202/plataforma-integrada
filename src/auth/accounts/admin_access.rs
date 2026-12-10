use super::{
    admin_panel::{pagination, render, PAGE_SIZE},
    pages::{escape, protect_forms},
    Error, Principal, Result, Service,
};
use crate::app_shell::{Screen, ShellSession};
use axum::{
    extract::{Extension, Query, State},
    http::HeaderMap,
    response::Html,
};
use serde::Deserialize;
use std::fmt::Write;
use uuid::Uuid;

#[derive(Default, Deserialize)]
pub(super) struct AccessQuery {
    user: Option<Uuid>,
    company: Option<i64>,
    q: Option<String>,
    page: Option<u32>,
}

fn category(code: &str, global: bool) -> &'static str {
    if code.starts_with("payroll.")
        || code.starts_with("imports.")
        || code.starts_with("rubrics.")
        || code.starts_with("relationships.")
    {
        "Módulos de negócio"
    } else if code == "people.identity"
        || code.starts_with("registry.")
        || code.starts_with("companies.")
    {
        "Cadastros compartilhados"
    } else if global {
        "Administração global"
    } else {
        "Acesso por empresa"
    }
}

pub(super) async fn roles(
    State(service): State<Service>,
    Extension(who): Extension<Principal>,
    Extension(shell): Extension<ShellSession>,
    Query(filter): Query<AccessQuery>,
) -> Result<Html<String>> {
    who.global(&service.pool, "users.manage").await?;
    let roles: Vec<String> = sqlx::query_scalar("SELECT code FROM auth.roles ORDER BY code")
        .fetch_all(&service.pool)
        .await?;
    let permissions: Vec<(String,bool,Vec<String>)> = sqlx::query_as(
        "SELECT p.code,p.global_only,ARRAY(SELECT rp.role FROM auth.role_permissions rp WHERE rp.permission=p.code ORDER BY rp.role)
         FROM auth.permissions p ORDER BY p.code"
    ).fetch_all(&service.pool).await?;
    let mut body = String::from(
        r#"<p>Os perfis são definidos pela plataforma. Atribua perfis em <a href="/administracao/usuarios">Usuários</a> ou <a href="/administracao/empresas">Acesso às empresas</a>.</p><div class="auth-table-wrap" tabindex="0" role="region" aria-label="Matriz de permissões"><table><thead><tr><th>Capacidade</th><th>Permissão</th><th>Escopo</th>"#,
    );
    for role in &roles {
        write!(body, "<th>{}</th>", role_label(role)).unwrap();
    }
    body.push_str("</tr></thead><tbody>");
    for (code, global, grants) in permissions {
        write!(
            body,
            "<tr><td>{}</td><th scope=\"row\" title=\"{}\">{}</th><td>{}</td>",
            category(&code, global),
            escape(&code),
            permission_label(&code),
            if global { "Global" } else { "Por empresa" }
        )
        .unwrap();
        for role in &roles {
            write!(
                body,
                "<td>{}</td>",
                if grants.contains(role) { "Sim" } else { "—" }
            )
            .unwrap();
        }
        body.push_str("</tr>");
    }
    body.push_str("</tbody></table></div>");
    if let Some(user) = filter.user {
        body.push_str(&effective(&service, &who, user).await?);
    } else {
        body.push_str(r#"<p>Abra <a href="/administracao/usuarios">Usuários</a> e selecione «Permissões efetivas» para inspecionar uma conta.</p>"#);
    }
    Ok(render(&shell, Screen::Roles, "Funções e permissões", &body))
}

pub(super) fn role_label(role: &str) -> String {
    match role {
        "administrator" => "Administrador".into(),
        "operator" => "Operador".into(),
        "viewer" => "Leitor".into(),
        "maintenance" => "Manutenção restrita".into(),
        _ => escape(role),
    }
}

fn permission_label(code: &str) -> String {
    match code {
        "users.manage" => "Administrar usuários",
        "companies.access" => "Acessar empresas",
        "registry.read" => "Ler cadastros",
        "registry.write" => "Alterar cadastros",
        "companies.create" => "Criar empresas",
        "payroll.read" => "Consultar folha",
        "payroll.export" => "Exportar folha",
        "imports.submit" => "Enviar importações",
        "imports.history" => "Consultar histórico de importações",
        "imports.replay" => "Reprocessar importações",
        "relationships.resolve" => "Resolver pendências de vínculo",
        "people.identity" => "Gerenciar identidades",
        "rubrics.manage" => "Gerenciar rubricas",
        "audit.read" => "Consultar auditoria",
        "editing.revoke" => "Revogar bloqueios de edição",
        "legacy.maintenance" => "Operar manutenção restrita",
        _ => return escape(code),
    }
    .into()
}

async fn effective(service: &Service, who: &Principal, user: Uuid) -> Result<String> {
    let (name, blocked): (String,bool) = sqlx::query_as(
        "SELECT login,disabled_at IS NOT NULL OR password_phc IS NULL OR must_change_password FROM auth.users WHERE id=$1"
    ).bind(user).fetch_optional(&service.pool).await?.ok_or(Error::Input)?;
    let scope = who.scope(&service.pool, "companies.access").await?;
    let rows: Vec<(String,String,String)> = sqlx::query_as(
        "SELECT p.code,g.role,CASE WHEN p.global_only THEN 'Plataforma' ELSE 'Todas as empresas' END
         FROM auth.global_roles g JOIN auth.role_permissions rp ON rp.role=g.role JOIN auth.permissions p ON p.code=rp.permission
         WHERE g.user_id=$1 AND (p.global_only OR EXISTS(SELECT FROM auth.role_permissions a WHERE a.role=g.role AND a.permission='companies.access'))
         UNION ALL
         SELECT p.code,r.role,c.legal_name FROM auth.company_roles r JOIN auth.role_permissions rp ON rp.role=r.role
         JOIN auth.permissions p ON p.code=rp.permission AND NOT p.global_only JOIN core.companies c ON c.id=r.company_id
         WHERE r.user_id=$1 AND r.company_id=ANY($2) AND EXISTS (
           SELECT FROM auth.company_roles ar JOIN auth.role_permissions ap ON ap.role=ar.role
           WHERE ar.user_id=r.user_id AND ar.company_id=r.company_id AND ap.permission='companies.access')
         ORDER BY 3,1,2 LIMIT 201"
    ).bind(user).bind(scope).fetch_all(&service.pool).await?;
    let mut body = format!("<h2>Permissões efetivas de {}</h2>", escape(&name));
    if blocked {
        body.push_str("<p class=\"admin-notice\">A conta precisa ser habilitada, ativada ou concluir a troca de senha. As atribuições abaixo estão cadastradas.</p>");
    }
    if rows.is_empty() {
        body.push_str("<p>Nenhuma permissão encontrada.</p>");
    }
    if rows.len() > 200 {
        body.push_str("<p>Exibindo as primeiras 200 atribuições. Use Acesso às empresas para consultar por empresa.</p>");
    }
    body.push_str(r#"<div class="auth-table-wrap" tabindex="0" role="region" aria-label="Origem das permissões"><table><thead><tr><th>Permissão</th><th>Perfil que concede</th><th>Escopo</th></tr></thead><tbody>"#);
    for (code, role, scope) in rows.into_iter().take(200) {
        write!(
            body,
            "<tr><td>{}</td><td>{}</td><td>{}</td></tr>",
            permission_label(&code),
            role_label(&role),
            escape(&scope)
        )
        .unwrap();
    }
    body.push_str("</tbody></table></div>");
    Ok(body)
}

pub(super) async fn companies(
    State(service): State<Service>,
    Extension(who): Extension<Principal>,
    Extension(shell): Extension<ShellSession>,
    Query(filter): Query<AccessQuery>,
    headers: HeaderMap,
) -> Result<Html<String>> {
    who.global(&service.pool, "users.manage").await?;
    let scope = who.scope(&service.pool, "companies.access").await?;
    if filter.company.is_some_and(|id| !scope.contains(&id)) {
        return Err(Error::Denied);
    }
    let q = filter.q.as_deref().unwrap_or("").trim();
    if q.len() > 160 {
        return Err(Error::Input);
    }
    let page = filter.page.unwrap_or(1).clamp(1, 10_000);
    let mut body = format!(
        r#"<form method="get"><label>Localizar usuário ou empresa<input name="q" value="{}" maxlength="160"></label>"#,
        escape(q)
    );
    if let Some(user) = filter.user {
        write!(body, r#"<input type="hidden" name="user" value="{user}">"#).unwrap();
    }
    if let Some(company) = filter.company {
        write!(
            body,
            r#"<input type="hidden" name="company" value="{company}">"#
        )
        .unwrap();
    }
    body.push_str("<button>Buscar</button></form>");
    if filter.user.is_none() && filter.company.is_none() {
        let users: Vec<(Uuid,String)> = sqlx::query_as("SELECT id,login FROM auth.users WHERE strpos(lower(login),lower($1))>0 OR $1='' ORDER BY login LIMIT $2 OFFSET $3")
            .bind(q).bind(PAGE_SIZE+1).bind(i64::from(page-1)*PAGE_SIZE).fetch_all(&service.pool).await?;
        let companies: Vec<(i64,String)> = sqlx::query_as("SELECT id,legal_name FROM core.companies WHERE id=ANY($1) AND (strpos(lower(legal_name),lower($2))>0 OR $2='') ORDER BY legal_name,id LIMIT $3 OFFSET $4")
            .bind(&scope).bind(q).bind(PAGE_SIZE+1).bind(i64::from(page-1)*PAGE_SIZE).fetch_all(&service.pool).await?;
        body.push_str("<h2>Por usuário</h2><ul>");
        for (id, name) in users.iter().take(PAGE_SIZE as usize) {
            write!(
                body,
                r#"<li><a href="?user={id}">{}</a></li>"#,
                escape(name)
            )
            .unwrap();
        }
        body.push_str("</ul><h2>Por empresa</h2><ul>");
        for (id, name) in companies.iter().take(PAGE_SIZE as usize) {
            write!(
                body,
                r#"<li><a href="?company={id}">{}</a></li>"#,
                escape(name)
            )
            .unwrap();
        }
        body.push_str("</ul>");
        if users.is_empty() && companies.is_empty() {
            body.push_str("<p>Nenhum usuário ou empresa encontrado.</p>");
        }
        body.push_str(&pagination(
            "/administracao/empresas",
            &format!("&amp;q={}", escape(&url_value(q))),
            page,
            users.len() > PAGE_SIZE as usize || companies.len() > PAGE_SIZE as usize,
        ));
    } else {
        let rows: Vec<(String,String,String,bool)> = sqlx::query_as(
            "WITH access AS (
                SELECT r.company_id,r.user_id,r.role FROM auth.company_roles r
                  JOIN auth.role_permissions p ON p.role=r.role AND p.permission='companies.access'
                UNION ALL
                SELECT c.id,g.user_id,g.role FROM auth.global_roles g CROSS JOIN unnest($1::bigint[]) c(id)
                  JOIN auth.role_permissions p ON p.role=g.role AND p.permission='companies.access'
             )
             SELECT u.login,c.legal_name,a.role,u.disabled_at IS NOT NULL OR u.password_phc IS NULL OR u.must_change_password
             FROM access a JOIN core.companies c ON c.id=a.company_id JOIN auth.users u ON u.id=a.user_id
             WHERE a.company_id=ANY($1) AND ($2::uuid IS NULL OR u.id=$2) AND ($3::bigint IS NULL OR c.id=$3)
             AND ($4='' OR strpos(lower(u.login||' '||c.legal_name),lower($4))>0)
             ORDER BY c.legal_name,c.id,u.login,a.role LIMIT $5 OFFSET $6",
        ).bind(scope).bind(filter.user).bind(filter.company).bind(q).bind(PAGE_SIZE+1)
         .bind(i64::from(page-1)*PAGE_SIZE).fetch_all(&service.pool).await?;
        body.push_str(r#"<p><a href="/administracao/empresas">Alterar seleção</a></p><div class="auth-table-wrap" tabindex="0" role="region" aria-label="Atribuições por empresa"><table><thead><tr><th>Usuário</th><th>Empresa</th><th>Perfil</th><th>Situação da conta</th></tr></thead><tbody>"#);
        for (user, company, role, blocked) in rows.iter().take(PAGE_SIZE as usize) {
            write!(
                body,
                "<tr><td>{}</td><td>{}</td><td>{}</td><td>{}</td></tr>",
                escape(user),
                escape(company),
                role_label(role),
                if *blocked {
                    "Acesso pendente ou desabilitado"
                } else {
                    "Disponível"
                }
            )
            .unwrap();
        }
        body.push_str("</tbody></table></div>");
        if rows.is_empty() {
            body.push_str("<p>Nenhuma atribuição encontrada.</p>");
        }
        let selected = format!(
            "{}{}&amp;q={}",
            filter
                .user
                .map_or(String::new(), |id| format!("&amp;user={id}")),
            filter
                .company
                .map_or(String::new(), |id| format!("&amp;company={id}")),
            url_value(q)
        );
        body.push_str(&pagination(
            "/administracao/empresas",
            &selected,
            page,
            rows.len() > PAGE_SIZE as usize,
        ));
    }
    if let Some(company) = filter.company {
        write!(body,r#"<details class="admin-confirm"><summary>Alterar atribuições em lote</summary><p>Informe até 20 nomes de usuário, um por linha. A operação é aplicada à empresa selecionada e registrada na auditoria.</p><form method="post"><input type="hidden" name="company" value="{company}"><label>Usuários<textarea name="users" required maxlength="2580" rows="4"></textarea></label><label>Perfil<select name="role"><option value="viewer">Leitor</option><option value="operator">Operador</option></select></label><button name="operation" value="grant">Confirmar concessão</button><button name="operation" value="remove">Confirmar remoção</button></form></details>"#).unwrap();
        body = protect_forms(&service, body, &headers, &who)?;
    }
    Ok(render(
        &shell,
        Screen::CompanyAccess,
        "Acesso às empresas",
        &body,
    ))
}

pub(super) fn url_value(value: &str) -> String {
    use std::fmt::Write;
    let mut encoded = String::new();
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte) {
            encoded.push(char::from(byte));
        } else {
            write!(encoded, "%{byte:02X}").unwrap();
        }
    }
    encoded
}
