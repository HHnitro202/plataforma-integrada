use super::{challenge, invalidate_challenges, normalized, pages, revoke};
use crate::auth::{audit_change, Error, Principal, Result, Service};
use axum::{
    extract::{Extension, State},
    response::{IntoResponse, Redirect, Response},
    Form,
};
use serde::Deserialize;
use sqlx::{PgPool, Postgres, Transaction};
use uuid::Uuid;

#[derive(Deserialize)]
pub(super) struct AdminEdit {
    action: String,
    login: Option<String>,
    user: Option<Uuid>,
    company: Option<i64>,
    role: Option<String>,
    session: Option<String>,
}

pub(super) async fn admin(
    State(service): State<Service>,
    Extension(who): Extension<Principal>,
    Form(input): Form<AdminEdit>,
) -> Result<Response> {
    who.global(&service.pool, "users.manage").await?;
    let mut tx = service.pool.begin().await?;
    admin_guard(&mut tx).await?;
    let allowed: bool = sqlx::query_scalar("SELECT EXISTS (SELECT FROM auth.global_roles gr
      JOIN auth.role_permissions rp ON rp.role=gr.role JOIN auth.users u ON u.id=gr.user_id
      JOIN auth.sessions s ON s.user_id=u.id WHERE gr.user_id=$1 AND rp.permission='users.manage'
      AND s.id=$2 AND s.created_at>clock_timestamp()-interval '15 minutes' AND s.revoked_at IS NULL AND u.disabled_at IS NULL
      AND s.credential_version=u.credential_version AND s.idle_until>clock_timestamp() AND s.absolute_until>clock_timestamp())")
        .bind(who.user_id).bind(who.session_id).fetch_one(&mut *tx).await?;
    if !allowed {
        return Err(Error::Denied);
    }
    let (user, secret) = if input.action == "create" {
        let login = input
            .login
            .as_deref()
            .and_then(normalized)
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
        (user, update_user(&mut tx, user, &input).await?)
    };
    ensure_admin(&mut tx).await?;
    audit_change(
        &mut tx,
        &who,
        &input.action,
        "user",
        Some(user.to_string()),
        input.company,
        None,
    )
    .await?;
    tx.commit().await?;
    Ok(match secret {
        Some(secret) => pages::challenge(&secret),
        None => Redirect::to("/administracao/usuarios").into_response(),
    })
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
            let session = input
                .session
                .as_deref()
                .filter(|value| !value.is_empty())
                .map(Uuid::parse_str)
                .transpose()
                .map_err(|_| Error::Input)?;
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

pub async fn provision(pool: PgPool, mode: &str, login: &str) -> Result<String> {
    let login = normalized(login).ok_or(Error::Input)?;
    let mut tx = pool.begin().await?;
    admin_guard(&mut tx).await?;
    let user = if mode == "--provision-admin" {
        let existing: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT FROM auth.global_roles g JOIN auth.role_permissions p
           ON p.role=g.role WHERE p.permission='users.manage')",
        )
        .fetch_one(&mut *tx)
        .await?;
        if existing {
            return Err(Error::Conflict);
        }
        let id = Uuid::new_v4();
        sqlx::query("INSERT INTO auth.users(id,login) VALUES($1,$2)")
            .bind(id)
            .bind(&login)
            .execute(&mut *tx)
            .await?;
        sqlx::query("INSERT INTO auth.global_roles(user_id,role) VALUES($1,'administrator')")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        id
    } else {
        let id: Uuid = sqlx::query_scalar(
            "SELECT u.id FROM auth.users u WHERE login=$1 AND EXISTS (
          SELECT FROM auth.global_roles g JOIN auth.role_permissions p ON p.role=g.role
          WHERE g.user_id=u.id AND p.permission='users.manage') FOR UPDATE",
        )
        .bind(&login)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(Error::Input)?;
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
        "INSERT INTO audit.events(actor_kind,action,resource,target,outcome,request_id)
      VALUES('console',$1,'user',$2,'success',$3)",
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
