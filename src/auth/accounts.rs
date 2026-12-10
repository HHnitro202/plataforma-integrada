use super::{audit_change, audit_denial, crypto, session, Error, Principal, Result, Service};
use axum::{
    extract::{DefaultBodyLimit, Extension, State},
    http::HeaderMap,
    response::{IntoResponse, Redirect, Response},
    routing::{get, post},
    Form, Router,
};
use serde::Deserialize;
use sqlx::{PgPool, Postgres, Transaction};
use uuid::Uuid;

mod admin_access;
mod admin_jobs;
mod admin_panel;
mod admin_system;
mod administration;
mod pages;
pub use admin_system::AdminRuntime;
pub use administration::{bootstrap_admin, provision};
pub(super) use pages::denied_page;

pub fn routes<S: Clone + Send + Sync + 'static>(service: Service) -> Router<S> {
    Router::new()
        .route("/entrar", get(pages::login).post(login))
        .route("/sair", post(logout))
        .route("/ativar-conta", get(pages::activation).post(activate))
        .route("/conta/senha", get(pages::password).post(change_password))
        .route("/conta/sessoes", get(pages::sessions).post(revoke_session))
        .route(
            "/administracao/usuarios",
            get(pages::users).post(administration::admin),
        )
        .route("/administracao", get(admin_panel::overview))
        .route(
            "/administracao/",
            get(|| async { Redirect::to("/administracao") }),
        )
        .route(
            "/administracao/sessoes",
            get(admin_panel::sessions).post(administration::terminate_session),
        )
        .route("/administracao/funcoes", get(admin_access::roles))
        .route(
            "/administracao/empresas",
            get(admin_access::companies).post(administration::bulk_companies),
        )
        .route("/administracao/processamentos", get(admin_jobs::jobs))
        .route("/administracao/seguranca", get(admin_panel::security))
        .route("/administracao/saude", get(admin_system::health))
        .route("/administracao/configuracoes", get(admin_system::settings))
        .route("/administracao/diagnostico", get(admin_system::diagnostics))
        .route("/administracao/ajuda", get(admin_system::help))
        .route("/administracao/auditoria", get(admin_panel::audit))
        .route("/ajuda", get(pages::help))
        .layer(DefaultBodyLimit::max(16 * 1024))
        .with_state(service)
}

#[derive(Clone, Copy)]
pub struct Entry {
    pub request: Uuid,
    pub source: std::net::IpAddr,
}

fn normalized(login: &str) -> Option<String> {
    let login = login.trim().to_ascii_lowercase();
    let mut bytes = login.bytes();
    ((3..=128).contains(&login.len())
        && bytes.next().is_some_and(|b| b.is_ascii_alphanumeric())
        && bytes.all(|b| b.is_ascii_alphanumeric() || b"._@+-".contains(&b)))
    .then_some(login)
}

fn new_username(login: &str) -> Option<String> {
    normalized(login).filter(|login| !login.contains('@'))
}

async fn limit(pool: &PgPool, action: &str, account: &str, source: std::net::IpAddr) -> Result<()> {
    let mut tx = crate::auth::transaction::begin(pool).await?;
    let now: i64 =
        sqlx::query_scalar("SELECT floor(extract(epoch FROM clock_timestamp())/60)::bigint")
            .fetch_one(&mut *tx)
            .await?;
    limit_in_window(tx, action, account, source, now).await
}

async fn check_limit(
    pool: &PgPool,
    action: &'static str,
    account: &str,
    who: Option<&Principal>,
    entry: Entry,
) -> Result<()> {
    let result = limit(pool, action, account, entry.source).await;
    if matches!(result, Err(Error::Busy)) {
        let action_code = format!("{action}_rate_limited");
        let marker = crypto::digest(&format!("audit:{action_code}:{}", entry.source));
        // Save a rate-limit event at most once per source and action each minute.
        let _ = sqlx::query(
            "WITH first_limit AS (
                INSERT INTO auth.rate_limits(bucket,window_start,attempts)
                VALUES($1,floor(extract(epoch FROM clock_timestamp())/60)::bigint,1)
                ON CONFLICT DO NOTHING RETURNING 1
             )
             INSERT INTO audit.events(actor_id,actor_kind,action,resource,outcome,request_id,scope_kind,source_ip,subject_id)
             SELECT $2,$3,$4,'access','denied',$5,'platform',$6::inet,
                    CASE WHEN $4='login_rate_limited' THEN (SELECT id FROM auth.users WHERE login=$7) ELSE NULL END
             FROM first_limit",
        )
        .bind(marker).bind(who.map(|actor| actor.user_id))
        .bind(if who.is_some() { "user" } else { "anonymous" })
        .bind(action_code).bind(entry.request).bind(entry.source.to_string()).bind(account)
        .execute(pool).await;
    }
    result
}

async fn check_entry(
    service: &Service,
    headers: &HeaderMap,
    csrf: &str,
    entry: Entry,
) -> Result<()> {
    let result = pages::check_entry(service, headers, csrf);
    if result.is_err() {
        audit_denial(&service.pool, None, entry, "csrf", "denied", None).await;
    }
    result
}

async fn limit_in_window(
    mut tx: Transaction<'_, Postgres>,
    action: &str,
    account: &str,
    source: std::net::IpAddr,
    now: i64,
) -> Result<()> {
    let buckets = [
        (format!("{action}:source:{source}"), 25),
        (
            format!("{action}:account:{account}"),
            if action == "activation" { 25 } else { 8 },
        ),
        (format!("{action}:global"), 60),
    ];
    let mut allowed = true;
    for (key, cap) in buckets {
        let count: Option<i32> = sqlx::query_scalar(
            "INSERT INTO auth.rate_limits(bucket,window_start,attempts) VALUES($1,$2,1)
           ON CONFLICT(bucket,window_start) DO UPDATE SET attempts=auth.rate_limits.attempts+1
           WHERE auth.rate_limits.attempts<$3 RETURNING attempts",
        )
        .bind(crypto::digest(&key))
        .bind(now)
        .bind(cap)
        .fetch_optional(&mut *tx)
        .await?;
        if count.is_none() {
            allowed = false;
            break;
        }
    }
    if !allowed {
        tx.rollback().await?;
        return Err(Error::Busy);
    }
    sqlx::query("DELETE FROM auth.rate_limits WHERE window_start<$1")
        .bind(now - 20)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}

#[derive(Deserialize)]
struct Login {
    login: String,
    password: String,
    csrf: String,
}

async fn login(
    State(service): State<Service>,
    Extension(entry): Extension<Entry>,
    old: Option<Extension<Principal>>,
    headers: HeaderMap,
    Form(form): Form<Login>,
) -> Result<Response> {
    check_entry(&service, &headers, &form.csrf, entry).await?;
    let login = normalized(&form.login).unwrap_or_default();
    check_limit(&service.pool, "login", &login, None, entry).await?;
    let account: Option<(Uuid, i64, Option<String>)> = sqlx::query_as(
        "SELECT id,credential_version,password_phc FROM auth.users WHERE login=$1 AND disabled_at IS NULL"
    ).bind(&login).fetch_optional(&service.pool).await?;
    // Valid PHC encoding with a dummy output. The real and absent-account paths both verify.
    const DUMMY: &str = "$argon2id$v=19$m=19456,t=2,p=1$cGxhdGZvcm0tZHVtbXk$AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
    let phc = account
        .as_ref()
        .and_then(|(_, _, hash)| hash.clone())
        .unwrap_or_else(|| DUMMY.into());
    let verified =
        crypto::verify(service.slots.clone(), form.password.clone(), phc.clone()).await?;
    let subject = account.as_ref().map(|account| account.0);
    let Some((user, version, Some(_))) = account.filter(|_| verified) else {
        audit_denial(&service.pool, None, entry, "login", "failure", subject).await;
        return Ok(pages::login_failed(&form.csrf));
    };
    let upgrade = if crypto::needs_rehash(&phc) {
        Some(crypto::new_hash(service.slots.clone(), form.password).await?)
    } else {
        None
    };
    let mut tx = super::transaction::begin(&service.pool).await?;
    super::transaction::lock_subjects(
        &mut tx,
        &[
            Some(user),
            old.as_ref().map(|Extension(principal)| principal.user_id),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>(),
    )
    .await?;
    let active: Option<bool> = sqlx::query_scalar("SELECT must_change_password FROM auth.users WHERE id=$1 AND credential_version=$2 AND disabled_at IS NULL FOR UPDATE")
        .bind(user).bind(version).fetch_optional(&mut *tx).await?;
    let must_change_password = active.ok_or(Error::Authentication)?;
    if let Some(hash) = upgrade {
        sqlx::query("UPDATE auth.users SET password_phc=$2 WHERE id=$1 AND password_phc=$3")
            .bind(user)
            .bind(hash)
            .bind(phc)
            .execute(&mut *tx)
            .await?;
    }
    let mut response = Redirect::to(if must_change_password {
        "/conta/senha"
    } else {
        "/"
    })
    .into_response();
    if let Some(Extension(who)) = old {
        sqlx::query("UPDATE auth.sessions SET revoked_at=clock_timestamp() WHERE id=$1 AND revoked_at IS NULL")
            .bind(who.session_id).execute(&mut *tx).await?;
    }
    session::issue(
        &service,
        &mut tx,
        user,
        version,
        entry.source,
        response.headers_mut(),
    )
    .await?;
    sqlx::query(
        "INSERT INTO audit.events(actor_id,actor_kind,action,resource,outcome,request_id,scope_kind,source_ip)
         VALUES($1,'user','login','session','success',$2,'platform',$3::inet)",
    ).bind(user).bind(entry.request).bind(entry.source.to_string()).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(response)
}

#[derive(Deserialize)]
struct Logout {
    csrf: String,
}

async fn logout(
    State(service): State<Service>,
    Extension(who): Extension<Principal>,
    Form(form): Form<Logout>,
) -> Result<Response> {
    session::require_form_csrf(&form.csrf, &who)?;
    let mut tx = super::transaction::begin(&service.pool).await?;
    who.guard(&mut tx, None).await?;
    revoke(&mut tx, who.user_id, Some(who.session_id)).await?;
    audit_change(&mut tx, &who, "logout", "session", None, None, None).await?;
    tx.commit().await?;
    let mut response = Redirect::to("/entrar").into_response();
    session::set_cookie(
        &service,
        response.headers_mut(),
        session::Cookie::Session,
        "",
        0,
    )?;
    session::set_cookie(
        &service,
        response.headers_mut(),
        session::Cookie::Csrf,
        "",
        0,
    )?;
    Ok(response)
}

async fn revoke(tx: &mut Transaction<'_, Postgres>, user: Uuid, id: Option<Uuid>) -> Result<()> {
    sqlx::query(
        "UPDATE auth.sessions SET revoked_at=clock_timestamp() WHERE user_id=$1
         AND ($2::uuid IS NULL OR id=$2) AND revoked_at IS NULL",
    )
    .bind(user)
    .bind(id)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

#[derive(Deserialize)]
struct PasswordChange {
    csrf: String,
    current: String,
    password: String,
}

async fn change_password(
    State(service): State<Service>,
    Extension(who): Extension<Principal>,
    Extension(entry): Extension<Entry>,
    Form(form): Form<PasswordChange>,
) -> Result<Response> {
    session::require_form_csrf(&form.csrf, &who)?;
    check_limit(
        &service.pool,
        "password",
        &who.user_id.to_string(),
        Some(&who),
        entry,
    )
    .await?;
    let (version, phc): (i64, String) = sqlx::query_as("SELECT credential_version,password_phc FROM auth.users WHERE id=$1 AND disabled_at IS NULL")
        .bind(who.user_id).fetch_optional(&service.pool).await?.ok_or(Error::Authentication)?;
    if !crypto::verify(service.slots.clone(), form.current, phc).await? {
        audit_denial(
            &service.pool,
            Some(&who),
            entry,
            "change_password",
            "failure",
            None,
        )
        .await;
        return Err(Error::Authentication);
    }
    let hash = crypto::new_hash(service.slots.clone(), form.password).await?;
    let mut tx = super::transaction::begin(&service.pool).await?;
    who.guard(&mut tx, None).await?;
    let updated: Option<i64> = sqlx::query_scalar(
        "UPDATE auth.users SET password_phc=$3,must_change_password=false,credential_version=credential_version+1
      WHERE id=$1 AND credential_version=$2 AND disabled_at IS NULL RETURNING credential_version",
    )
    .bind(who.user_id)
    .bind(version)
    .bind(hash)
    .fetch_optional(&mut *tx)
    .await?;
    let version = updated.ok_or(Error::Authentication)?;
    revoke(&mut tx, who.user_id, None).await?;
    invalidate_challenges(&mut tx, who.user_id).await?;
    let mut response = Redirect::to("/conta/sessoes").into_response();
    session::issue(
        &service,
        &mut tx,
        who.user_id,
        version,
        entry.source,
        response.headers_mut(),
    )
    .await?;
    audit_change(
        &mut tx,
        &who,
        "change_password",
        "user",
        Some(who.user_id.to_string()),
        None,
        None,
    )
    .await?;
    tx.commit().await?;
    Ok(response)
}

#[derive(Deserialize)]
struct Activation {
    token: String,
    password: String,
    csrf: String,
}

async fn activate(
    State(service): State<Service>,
    Extension(entry): Extension<Entry>,
    headers: HeaderMap,
    Form(form): Form<Activation>,
) -> Result<Response> {
    check_entry(&service, &headers, &form.csrf, entry).await?;
    check_limit(&service.pool, "activation", "", None, entry).await?;
    let csrf = form.csrf.clone();
    match activate_account(&service, entry, form).await {
        Err(Error::Authentication) => {
            audit_denial(&service.pool, None, entry, "activation", "failure", None).await;
            Ok(pages::activation_failed(
                &csrf,
                axum::http::StatusCode::UNAUTHORIZED,
                "Não foi possível usar este código. Confira os dados ou solicite um novo código.",
            ))
        }
        Err(Error::Input) => Ok(pages::activation_failed(
            &csrf,
            axum::http::StatusCode::BAD_REQUEST,
            "Confira os requisitos da nova senha e tente novamente.",
        )),
        result => result,
    }
}

async fn activate_account(service: &Service, entry: Entry, form: Activation) -> Result<Response> {
    if !crypto::canonical_token(&form.token) {
        return Err(Error::Authentication);
    }
    let digest = crypto::digest(&form.token);
    let user: Uuid = sqlx::query_scalar(
        "SELECT user_id FROM auth.challenges WHERE digest=$1
        AND consumed_at IS NULL AND expires_at>clock_timestamp()",
    )
    .bind(&digest)
    .fetch_optional(&service.pool)
    .await?
    .ok_or(Error::Authentication)?;
    let hash = crypto::new_hash(service.slots.clone(), form.password).await?;
    let mut tx = super::transaction::begin(&service.pool).await?;
    super::transaction::lock_subjects(&mut tx, &[user]).await?;
    let locked: Option<Uuid> = sqlx::query_scalar(
        "SELECT id FROM auth.users WHERE id=$1 AND disabled_at IS NULL FOR UPDATE",
    )
    .bind(user)
    .fetch_optional(&mut *tx)
    .await?;
    if locked.is_none() {
        return Err(Error::Authentication);
    }
    let purpose: String = sqlx::query_scalar(
        "UPDATE auth.challenges SET consumed_at=clock_timestamp()
      WHERE digest=$1 AND consumed_at IS NULL AND expires_at>clock_timestamp() RETURNING purpose",
    )
    .bind(digest)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(Error::Authentication)?;
    sqlx::query(
        "UPDATE auth.users SET password_phc=$2,must_change_password=false,credential_version=credential_version+1 WHERE id=$1",
    )
    .bind(user)
    .bind(hash)
    .execute(&mut *tx)
    .await?;
    invalidate_challenges(&mut tx, user).await?;
    revoke(&mut tx, user, None).await?;
    let actor = Principal {
        user_id: user,
        session_id: Uuid::nil(),
        login: String::new(),
        must_change_password: false,
        csrf_digest: Vec::new(),
        request_id: entry.request,
    };
    audit_change(
        &mut tx,
        &actor,
        if purpose == "enroll" {
            "enroll"
        } else {
            "reset_password"
        },
        "user",
        Some(user.to_string()),
        None,
        None,
    )
    .await?;
    tx.commit().await?;
    Ok(Redirect::to("/entrar").into_response())
}

async fn invalidate_challenges(tx: &mut Transaction<'_, Postgres>, user: Uuid) -> Result<()> {
    sqlx::query("UPDATE auth.challenges SET consumed_at=clock_timestamp() WHERE user_id=$1 AND consumed_at IS NULL")
        .bind(user).execute(&mut **tx).await?;
    Ok(())
}

async fn challenge(
    tx: &mut Transaction<'_, Postgres>,
    user: Uuid,
    purpose: &str,
) -> Result<String> {
    invalidate_challenges(tx, user).await?;
    let secret = crypto::token()?;
    sqlx::query(
        "INSERT INTO auth.challenges(digest,user_id,purpose,expires_at)
        VALUES($1,$2,$3,clock_timestamp()+interval '30 minutes')",
    )
    .bind(crypto::digest(&secret))
    .bind(user)
    .bind(purpose)
    .execute(&mut **tx)
    .await?;
    Ok(secret)
}

#[derive(Deserialize)]
struct Revocation {
    csrf: String,
    session: String,
}
async fn revoke_session(
    State(service): State<Service>,
    Extension(who): Extension<Principal>,
    Form(input): Form<Revocation>,
) -> Result<Response> {
    session::require_form_csrf(&input.csrf, &who)?;
    let session = (input.session != "all")
        .then(|| Uuid::parse_str(&input.session))
        .transpose()
        .map_err(|_| Error::Input)?;
    let mut tx = super::transaction::begin(&service.pool).await?;
    who.guard(&mut tx, None).await?;
    revoke(&mut tx, who.user_id, session).await?;
    audit_change(
        &mut tx,
        &who,
        "revoke_session",
        "session",
        session.map(|id| id.to_string()),
        None,
        None,
    )
    .await?;
    tx.commit().await?;
    Ok(Redirect::to("/conta/sessoes").into_response())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{net::IpAddr, sync::Arc};

    async fn admit(
        pool: &PgPool,
        action: &str,
        account: &str,
        address: IpAddr,
        window: i64,
    ) -> Result<()> {
        limit_in_window(
            crate::auth::transaction::begin(pool).await?,
            action,
            account,
            address,
            window,
        )
        .await
    }

    #[tokio::test]
    #[ignore = "requires a disposable migrated PostgreSQL database"]
    async fn concurrent_account_limit_preserves_other_users_source_budget() {
        let pool = PgPool::connect(&std::env::var("AUTH_TEST_URL").unwrap())
            .await
            .unwrap();
        let window: i64 =
            sqlx::query_scalar("SELECT floor(extract(epoch FROM clock_timestamp())/60)::bigint")
                .fetch_one(&pool)
                .await
                .unwrap();
        let action = format!("rate-test-{}", Uuid::new_v4());
        let source: IpAddr = "192.0.2.1".parse().unwrap();
        let barrier = Arc::new(tokio::sync::Barrier::new(17));
        let mut tasks = Vec::new();
        for _ in 0..16 {
            let pool = pool.clone();
            let action = action.clone();
            let barrier = barrier.clone();
            tasks.push(tokio::spawn(async move {
                barrier.wait().await;
                admit(&pool, &action, "first", source, window).await
            }));
        }
        barrier.wait().await;
        let mut allowed = 0;
        for task in tasks {
            match task.await.unwrap() {
                Ok(()) => allowed += 1,
                Err(Error::Busy) => {}
                Err(error) => panic!("unexpected limiter result: {error:?}"),
            }
        }
        assert_eq!(allowed, 8);
        for _ in 0..8 {
            admit(&pool, &action, "second", source, window)
                .await
                .unwrap();
        }
        for _ in 0..8 {
            admit(&pool, &action, "third", source, window)
                .await
                .unwrap();
        }
        admit(&pool, &action, "fourth", source, window)
            .await
            .unwrap();
        assert!(matches!(
            admit(&pool, &action, "fourth", source, window).await,
            Err(Error::Busy)
        ));
        admit(
            &pool,
            &action,
            "fourth",
            "192.0.2.2".parse().unwrap(),
            window,
        )
        .await
        .unwrap();
        let counts: Vec<i32> = sqlx::query_scalar(
            "SELECT attempts FROM auth.rate_limits WHERE window_start=$1 AND bucket=ANY($2)
             ORDER BY attempts",
        )
        .bind(window)
        .bind(vec![
            crypto::digest(&format!("{action}:source:{source}")),
            crypto::digest(&format!("{action}:account:fourth")),
            crypto::digest(&format!("{action}:global")),
        ])
        .fetch_all(&pool)
        .await
        .unwrap();
        assert_eq!(counts, vec![2, 25, 26]);
    }
}
