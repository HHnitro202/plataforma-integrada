use super::{challenge, invalidate_challenges, new_username, normalized, pages, revoke};
use crate::app_shell::ShellSession;
use crate::auth::{audit_change, Error, Principal, Result, Service};
use axum::{
    extract::{Extension, State},
    http::HeaderMap,
    response::{IntoResponse, Redirect, Response},
    Form,
};
use serde::Deserialize;
use sqlx::{PgPool, Postgres, Transaction};
use uuid::Uuid;

#[derive(Deserialize)]
pub(super) struct AdminEdit {
    csrf: String,
    action: String,
    pub(super) login: Option<String>,
    pub(super) user: Option<Uuid>,
    pub(super) company: Option<i64>,
    pub(super) role: Option<String>,
    session: Option<String>,
    pub(super) initial_role: Option<String>,
    pub(super) initial_company: Option<String>,
}

pub(super) async fn admin(
    State(service): State<Service>,
    Extension(who): Extension<Principal>,
    Extension(shell): Extension<ShellSession>,
    headers: HeaderMap,
    Form(input): Form<AdminEdit>,
) -> Result<Response> {
    crate::auth::session::require_form_csrf(&input.csrf, &who)?;
    match apply(&service, &who, &input).await {
        Err(Error::Database(error)) => {
            if let Some((status, message)) = crate::auth::mutation_error(&error) {
                if let Ok(page) = super::pages::users_page(
                    &service,
                    &headers,
                    &who,
                    &shell,
                    Some((&input, message)),
                )
                .await
                {
                    return Ok((status, page).into_response());
                }
            }
            Err(Error::Database(error))
        }
        Ok(Some(secret)) => Ok(pages::challenge(&shell, &secret)),
        Ok(None) => Ok(Redirect::to("/administracao/usuarios").into_response()),
        Err(error) => Err(error),
    }
}

pub(super) async fn terminate_session(
    State(service): State<Service>,
    Extension(who): Extension<Principal>,
    Form(input): Form<AdminEdit>,
) -> Result<Response> {
    crate::auth::session::require_form_csrf(&input.csrf, &who)?;
    if input.action != "revoke" {
        return Err(Error::Input);
    }
    let session = session_target(&input)?.ok_or(Error::Input)?;
    apply(&service, &who, &input).await?;
    let location = if session == who.session_id {
        "/entrar"
    } else {
        "/administracao/sessoes"
    };
    Ok(Redirect::to(location).into_response())
}

fn session_target(input: &AdminEdit) -> Result<Option<Uuid>> {
    input
        .session
        .as_deref()
        .filter(|id| !id.is_empty())
        .map(Uuid::parse_str)
        .transpose()
        .map_err(|_| Error::Input)
}

async fn assign_initial_role(
    tx: &mut Transaction<'_, Postgres>,
    who: &Principal,
    user: Uuid,
    input: &AdminEdit,
) -> Result<()> {
    let company = input
        .initial_company
        .as_deref()
        .filter(|value| !value.is_empty());
    let role = input.initial_role.as_deref().unwrap_or("");
    let (action, company) = match role {
        "" if company.is_none() => return Ok(()),
        "administrator" if company.is_none() => {
            sqlx::query("INSERT INTO auth.global_roles(user_id,role) VALUES($1,'administrator')")
                .bind(user)
                .execute(&mut **tx)
                .await?;
            ("grant_global", None)
        }
        "operator" | "viewer" => {
            let company = company
                .and_then(|value| value.parse::<i64>().ok())
                .ok_or(Error::Input)?;
            who.company_tx(tx, "companies.access", company).await?;
            sqlx::query("INSERT INTO auth.company_roles(user_id,company_id,role) VALUES($1,$2,$3)")
                .bind(user)
                .bind(company)
                .bind(role)
                .execute(&mut **tx)
                .await?;
            ("grant_company", Some(company))
        }
        _ => return Err(Error::Input),
    };
    audit_change(
        tx,
        who,
        action,
        "user",
        Some(user.to_string()),
        company,
        None,
    )
    .await?;
    Ok(())
}

async fn apply(service: &Service, who: &Principal, input: &AdminEdit) -> Result<Option<String>> {
    let mut tx = crate::auth::transaction::begin(&service.pool).await?;
    admin_guard(&mut tx).await?;
    who.guard(&mut tx, input.user).await?;
    require_recent_admin(&mut tx, who).await?;
    let company = match input.action.as_str() {
        "grant_company" | "remove_company" => {
            let requested = input.company.ok_or(Error::Input)?;
            who.company_tx(&mut tx, "companies.access", requested)
                .await?;
            Some(requested)
        }
        _ => None,
    };
    let (user, secret) = if input.action == "create" {
        let login = input
            .login
            .as_deref()
            .and_then(new_username)
            .ok_or(Error::Input)?;
        let user = Uuid::new_v4();
        let inserted = sqlx::query(
            "INSERT INTO auth.users(id,login) VALUES($1,$2) ON CONFLICT(login) DO NOTHING",
        )
        .bind(user)
        .bind(login)
        .execute(&mut *tx)
        .await?;
        if inserted.rows_affected() == 0 {
            return Err(Error::Conflict);
        }
        assign_initial_role(&mut tx, who, user, input).await?;
        (user, Some(challenge(&mut tx, user, "enroll").await?))
    } else {
        let user = input.user.ok_or(Error::Input)?;
        let live: bool =
            sqlx::query_scalar("SELECT disabled_at IS NULL FROM auth.users WHERE id=$1 FOR UPDATE")
                .bind(user)
                .fetch_optional(&mut *tx)
                .await?
                .ok_or(Error::Input)?;
        if !live && input.action != "enable" {
            return Err(Error::Conflict);
        }
        (user, update_user(&mut tx, user, input).await?)
    };
    ensure_admin(&mut tx).await?;
    let session = if input.action == "revoke" {
        session_target(input)?
    } else {
        None
    };
    audit_change(
        &mut tx,
        who,
        &input.action,
        if session.is_some() { "session" } else { "user" },
        Some(session.unwrap_or(user).to_string()),
        company,
        None,
    )
    .await?;
    tx.commit().await?;
    Ok(secret)
}

async fn update_user(
    tx: &mut Transaction<'_, Postgres>,
    user: Uuid,
    input: &AdminEdit,
) -> Result<Option<String>> {
    match input.action.as_str() {
        "disable" | "enable" => {
            sqlx::query("UPDATE auth.users SET disabled_at=CASE WHEN $2 THEN clock_timestamp() ELSE NULL END,
                       credential_version=credential_version+1 WHERE id=$1")
                .bind(user).bind(input.action=="disable").execute(&mut **tx).await?;
            revoke(tx, user, None).await?;
            invalidate_challenges(tx, user).await?;
        }
        "reset" => {
            let has_password: bool =
                sqlx::query_scalar("SELECT password_phc IS NOT NULL FROM auth.users WHERE id=$1")
                    .bind(user)
                    .fetch_one(&mut **tx)
                    .await?;
            return Ok(Some(
                challenge(tx, user, if has_password { "reset" } else { "enroll" }).await?,
            ));
        }
        "revoke" => {
            let session = session_target(input)?;
            if let Some(id) = session {
                let owned = sqlx::query_scalar::<_, bool>(
                    "SELECT EXISTS(SELECT FROM auth.sessions WHERE id=$1 AND user_id=$2)",
                )
                .bind(id)
                .bind(user)
                .fetch_one(&mut **tx)
                .await?;
                if !owned {
                    return Err(Error::Denied);
                }
            }
            revoke(tx, user, session).await?;
        }
        "grant_global" | "remove_global" => {
            let role = input
                .role
                .as_deref()
                .filter(|role| matches!(*role, "administrator" | "maintenance"))
                .ok_or(Error::Input)?;
            let sql = if input.action == "grant_global" {
                "INSERT INTO auth.global_roles(user_id,role) VALUES($1,$2) ON CONFLICT DO NOTHING"
            } else {
                "DELETE FROM auth.global_roles WHERE user_id=$1 AND role=$2"
            };
            sqlx::query(sql)
                .bind(user)
                .bind(role)
                .execute(&mut **tx)
                .await?;
        }
        "grant_company" | "remove_company" => {
            let company = input.company.ok_or(Error::Input)?;
            let role = input
                .role
                .as_deref()
                .filter(|role| matches!(*role, "operator" | "viewer"))
                .ok_or(Error::Input)?;
            let sql = if input.action == "grant_company" {
                "INSERT INTO auth.company_roles(user_id,company_id,role) VALUES($1,$2,$3) ON CONFLICT DO NOTHING"
            } else {
                "DELETE FROM auth.company_roles WHERE user_id=$1 AND company_id=$2 AND role=$3"
            };
            sqlx::query(sql)
                .bind(user)
                .bind(company)
                .bind(role)
                .execute(&mut **tx)
                .await?;
        }
        _ => return Err(Error::Input),
    }
    Ok(None)
}

async fn require_recent_admin(tx: &mut Transaction<'_, Postgres>, who: &Principal) -> Result<()> {
    who.global_tx(tx, "users.manage").await?;
    let allowed: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM auth.sessions
         WHERE id=$1 AND user_id=$2 AND created_at>clock_timestamp()-interval '15 minutes'
           AND idle_until>clock_timestamp() AND absolute_until>clock_timestamp())",
    )
    .bind(who.session_id)
    .bind(who.user_id)
    .fetch_one(&mut **tx)
    .await?;
    if !allowed {
        return Err(Error::Denied);
    }
    Ok(())
}

async fn admin_guard(tx: &mut Transaction<'_, Postgres>) -> Result<()> {
    sqlx::query("SELECT pg_advisory_xact_lock(18745,1)")
        .execute(&mut **tx)
        .await?;
    Ok(())
}

async fn ensure_admin(tx: &mut Transaction<'_, Postgres>) -> Result<()> {
    let recoverable: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM auth.users u
       JOIN auth.global_roles g ON g.user_id=u.id JOIN auth.role_permissions p ON p.role=g.role
       WHERE u.disabled_at IS NULL AND u.password_phc IS NOT NULL AND p.permission='users.manage')",
    )
    .fetch_one(&mut **tx)
    .await?;
    recoverable.then_some(()).ok_or(Error::Conflict)
}

async fn insert_initial_admin(
    tx: &mut Transaction<'_, Postgres>,
    login: &str,
    password_hash: Option<&str>,
) -> Result<Uuid> {
    let existing: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM auth.global_roles g JOIN auth.role_permissions p
            ON p.role=g.role WHERE p.permission='users.manage')",
    )
    .fetch_one(&mut **tx)
    .await?;
    if existing {
        return Err(Error::Conflict);
    }
    let id = Uuid::new_v4();
    let result = sqlx::query(
        "INSERT INTO auth.users(id,login,password_phc,must_change_password)
         VALUES($1,$2,$3,$3::text IS NOT NULL) ON CONFLICT(login) DO NOTHING",
    )
    .bind(id)
    .bind(login)
    .bind(password_hash)
    .execute(&mut **tx)
    .await?;
    if result.rows_affected() != 1 {
        return Err(Error::Conflict);
    }
    sqlx::query("INSERT INTO auth.global_roles(user_id,role) VALUES($1,'administrator')")
        .bind(id)
        .execute(&mut **tx)
        .await?;
    Ok(id)
}

pub async fn bootstrap_admin(pool: &PgPool, password_hash: String) -> Result<()> {
    let mut tx = crate::auth::transaction::begin(pool).await?;
    admin_guard(&mut tx).await?;
    let id = insert_initial_admin(&mut tx, "admin", Some(&password_hash)).await?;
    sqlx::query(
        "INSERT INTO audit.events(actor_kind,action,resource,target,outcome,request_id,scope_kind)
         VALUES('console','bootstrap_admin','user',$1,'success',$2,'platform')",
    )
    .bind(id.to_string())
    .bind(Uuid::new_v4())
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

pub async fn provision(pool: PgPool, mode: &str, login: &str) -> Result<String> {
    let mut tx = crate::auth::transaction::begin(&pool).await?;
    admin_guard(&mut tx).await?;
    let user = if mode == "--provision-admin" {
        let login = new_username(login).ok_or(Error::Input)?;
        insert_initial_admin(&mut tx, &login, None).await?
    } else {
        let login = normalized(login).ok_or(Error::Input)?;
        let id: Uuid = sqlx::query_scalar(
            "SELECT u.id FROM auth.users u WHERE login=$1 AND EXISTS (
          SELECT FROM auth.global_roles g JOIN auth.role_permissions p ON p.role=g.role
          WHERE g.user_id=u.id AND p.permission='users.manage')",
        )
        .bind(&login)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(Error::Input)?;
        crate::auth::transaction::lock_subjects(&mut tx, &[id]).await?;
        sqlx::query("UPDATE auth.users SET disabled_at=NULL,credential_version=credential_version+1 WHERE id=$1")
            .bind(id).execute(&mut *tx).await?;
        revoke(&mut tx, id, None).await?;
        id
    };
    let token = challenge(
        &mut tx,
        user,
        if mode == "--provision-admin" {
            "enroll"
        } else {
            "reset"
        },
    )
    .await?;
    sqlx::query(
        "INSERT INTO audit.events(actor_kind,action,resource,target,outcome,request_id,scope_kind)
      VALUES('console',$1,'user',$2,'success',$3,'platform')",
    )
    .bind(if mode == "--provision-admin" {
        "provision_admin"
    } else {
        "recover_admin"
    })
    .bind(user.to_string())
    .bind(Uuid::new_v4())
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(token)
}

#[derive(Deserialize)]
pub(super) struct BulkCompanies {
    csrf: String,
    company: i64,
    users: String,
    role: String,
    operation: String,
}

pub(super) async fn bulk_companies(
    State(service): State<Service>,
    Extension(who): Extension<Principal>,
    Form(input): Form<BulkCompanies>,
) -> Result<Response> {
    crate::auth::session::require_form_csrf(&input.csrf, &who)?;
    if input.users.len() > 2580 || !matches!(input.role.as_str(), "operator" | "viewer") {
        return Err(Error::Input);
    }
    let names: std::collections::BTreeSet<_> = input
        .users
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|name| normalized(name).ok_or(Error::Input))
        .collect::<Result<_>>()?;
    if names.is_empty() || names.len() > 20 {
        return Err(Error::Input);
    }
    let (insert, action) = match input.operation.as_str() {
        "grant" => (true, "grant_company"),
        "remove" => (false, "remove_company"),
        _ => return Err(Error::Input),
    };
    let mut tx = crate::auth::transaction::begin(&service.pool).await?;
    admin_guard(&mut tx).await?;
    let users: Vec<Uuid> = sqlx::query_scalar("SELECT id FROM auth.users WHERE login=ANY($1)")
        .bind(names.iter().cloned().collect::<Vec<_>>())
        .fetch_all(&mut *tx)
        .await?;
    if users.len() != names.len() {
        return Err(Error::Input);
    }
    let mut subjects = users.clone();
    subjects.push(who.user_id);
    crate::auth::transaction::lock_subjects(&mut tx, &subjects).await?;
    require_recent_admin(&mut tx, &who).await?;
    who.company_tx(&mut tx, "companies.access", input.company)
        .await?;
    if insert
        && sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT FROM auth.users WHERE id=ANY($1) AND disabled_at IS NOT NULL)",
        )
        .bind(&users)
        .fetch_one(&mut *tx)
        .await?
    {
        return Err(Error::Conflict);
    }
    let sql = if insert {
        "INSERT INTO auth.company_roles(user_id,company_id,role) SELECT unnest($1::uuid[]),$2,$3 ON CONFLICT DO NOTHING RETURNING user_id"
    } else {
        "DELETE FROM auth.company_roles WHERE user_id=ANY($1) AND company_id=$2 AND role=$3 RETURNING user_id"
    };
    let changed: Vec<Uuid> = sqlx::query_scalar(sql)
        .bind(users)
        .bind(input.company)
        .bind(input.role)
        .fetch_all(&mut *tx)
        .await?;
    for user in changed {
        audit_change(
            &mut tx,
            &who,
            action,
            "user",
            Some(user.to_string()),
            Some(input.company),
            None,
        )
        .await?;
    }
    tx.commit().await?;
    Ok(Redirect::to(&format!(
        "/administracao/empresas?company={}",
        input.company
    ))
    .into_response())
}
