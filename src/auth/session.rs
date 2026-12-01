use super::{crypto, Error, Principal, Result, Service};
use axum::http::{header, HeaderMap, HeaderValue};
use sqlx::{Postgres, Transaction};
use subtle::ConstantTimeEq;
use uuid::Uuid;

pub const COOKIE: &str = "__Host-platform";
pub const CSRF: &str = "__Host-platform-csrf";
pub const PRE_LOGIN: &str = "__Host-platform-entry";

pub fn cookie(headers: &HeaderMap, name: &str) -> Option<String> {
    let mut matches = headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(';'))
        .filter_map(|part| part.trim().split_once('='))
        .filter(|(key, _)| *key == name);
    let (_, token) = matches.next()?;
    (matches.next().is_none() && crypto::canonical_token(token)).then(|| token.to_owned())
}

pub fn set_cookie(
    headers: &mut HeaderMap,
    name: &str,
    value: &str,
    age: i32,
    strict: bool,
) -> Result<()> {
    let same_site = if strict { "Strict" } else { "Lax" };
    let http_only = if name == CSRF { "" } else { "; HttpOnly" };
    let value = HeaderValue::from_str(&format!(
        "{name}={value}; Path=/; Secure{http_only}; SameSite={same_site}; Max-Age={age}"
    ))
    .map_err(|_| Error::Unavailable)?;
    headers.append(header::SET_COOKIE, value);
    Ok(())
}

pub fn csrf(headers: &HeaderMap, who: &Principal) -> bool {
    let mut values = headers.get_all("x-platform-csrf").iter();
    let value = values.next().and_then(|v| v.to_str().ok());
    values.next().is_none() && value.is_some_and(|value| csrf_matches(value, who))
}

pub fn csrf_matches(value: &str, who: &Principal) -> bool {
    crypto::canonical_token(value) && crypto::digest(value).ct_eq(&who.csrf_digest).into()
}

pub fn require_form_csrf(value: &str, who: &Principal) -> Result<()> {
    csrf_matches(value, who).then_some(()).ok_or(Error::Origin)
}

pub async fn authenticate(
    service: &Service,
    headers: &HeaderMap,
    request: Uuid,
) -> Result<Option<Principal>> {
    let Some(token) = cookie(headers, COOKIE) else {
        return Ok(None);
    };
    let found = sqlx::query_as::<_, Principal>(
        "SELECT s.user_id,s.id session_id,u.login,s.csrf_digest,$2::uuid request_id
         FROM auth.sessions s JOIN auth.users u ON u.id=s.user_id
         WHERE s.digest=$1 AND s.revoked_at IS NULL AND u.disabled_at IS NULL
           AND s.credential_version=u.credential_version AND s.idle_until>clock_timestamp()
           AND s.absolute_until>clock_timestamp()",
    )
    .bind(crypto::digest(&token))
    .bind(request)
    .fetch_optional(&service.pool)
    .await?;
    if let Some(principal) = &found {
        sqlx::query("UPDATE auth.sessions SET seen_at=clock_timestamp(),
             idle_until=greatest(idle_until,least(absolute_until,clock_timestamp()+make_interval(secs=>$2)))
             WHERE id=(SELECT id FROM auth.sessions WHERE id=$1 AND revoked_at IS NULL
               AND idle_until>clock_timestamp() AND absolute_until>clock_timestamp()
               AND seen_at<clock_timestamp()-interval '30 seconds' FOR UPDATE SKIP LOCKED)")
            .bind(principal.session_id).bind(service.idle).execute(&service.pool).await?;
    }
    Ok(found)
}

pub async fn issue(
    service: &Service,
    tx: &mut Transaction<'_, Postgres>,
    user: Uuid,
    version: i64,
    headers: &mut HeaderMap,
) -> Result<Uuid> {
    let session = Uuid::new_v4();
    let token = crypto::token()?;
    let csrf = crypto::token()?;
    sqlx::query("INSERT INTO auth.sessions(id,user_id,digest,csrf_digest,credential_version,idle_until,absolute_until)
         VALUES($1,$2,$3,$4,$5,clock_timestamp()+make_interval(secs=>$6),clock_timestamp()+make_interval(secs=>$7))")
        .bind(session).bind(user).bind(crypto::digest(&token)).bind(crypto::digest(&csrf))
        .bind(version).bind(service.idle).bind(service.absolute).execute(&mut **tx).await?;
    set_cookie(headers, COOKIE, &token, service.absolute, false)?;
    set_cookie(headers, CSRF, &csrf, service.absolute, true)?;
    Ok(session)
}
