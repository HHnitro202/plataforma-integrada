use super::{crypto, Error, Principal, Result, Service};
use axum::http::{header, HeaderMap, HeaderValue};
use sqlx::{Postgres, Transaction};
use subtle::ConstantTimeEq;
use uuid::Uuid;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Cookie {
    Session,
    Csrf,
    Entry,
}

impl Cookie {
    fn name(self, secure: bool) -> &'static str {
        match (self, secure) {
            (Self::Session, true) => "__Host-platform",
            (Self::Csrf, true) => crate::SECURE_CSRF_COOKIE,
            (Self::Entry, true) => "__Host-platform-entry",
            (Self::Session, false) => "platform-dev-session",
            (Self::Csrf, false) => crate::HTTP_CSRF_COOKIE,
            (Self::Entry, false) => "platform-dev-entry",
        }
    }
}

fn session_digest(service: &Service, token: &str) -> Vec<u8> {
    if service.secure_cookies() {
        crypto::digest(token)
    } else {
        // Keep plaintext session tokens unusable on HTTPS even if renamed.
        crypto::digest(&format!("platform-http-session:{token}"))
    }
}

pub fn cookie(service: &Service, headers: &HeaderMap, kind: Cookie) -> Option<String> {
    let name = kind.name(service.secure_cookies());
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
    service: &Service,
    headers: &mut HeaderMap,
    kind: Cookie,
    value: &str,
    age: i32,
) -> Result<()> {
    let secure = service.secure_cookies();
    let name = kind.name(secure);
    let secure_flag = if secure { "; Secure" } else { "" };
    let same_site = if kind == Cookie::Session {
        "Lax"
    } else {
        "Strict"
    };
    let http_only = if kind == Cookie::Csrf {
        ""
    } else {
        "; HttpOnly"
    };
    let value = HeaderValue::from_str(&format!(
        "{name}={value}; Path=/{secure_flag}{http_only}; SameSite={same_site}; Max-Age={age}"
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
    entry: super::accounts::Entry,
) -> Result<Option<Principal>> {
    let Some(token) = cookie(service, headers, Cookie::Session) else {
        return Ok(None);
    };
    let found = sqlx::query_as::<_, Principal>(
        "SELECT s.user_id,s.id session_id,u.login,u.must_change_password,s.csrf_digest,$2::uuid request_id
         FROM auth.sessions s JOIN auth.users u ON u.id=s.user_id
         WHERE s.digest=$1 AND s.revoked_at IS NULL AND u.disabled_at IS NULL
           AND s.credential_version=u.credential_version AND s.idle_until>clock_timestamp()
           AND s.absolute_until>clock_timestamp()",
    )
    .bind(session_digest(service, &token))
    .bind(entry.request)
    .fetch_optional(&service.pool)
    .await?;
    if let Some(principal) = &found {
        sqlx::query("UPDATE auth.sessions SET seen_at=clock_timestamp(),last_ip=$3::inet,
             idle_until=greatest(idle_until,least(absolute_until,clock_timestamp()+make_interval(secs=>$2)))
             WHERE id=(SELECT id FROM auth.sessions WHERE id=$1 AND revoked_at IS NULL
               AND idle_until>clock_timestamp() AND absolute_until>clock_timestamp()
               AND (seen_at<clock_timestamp()-interval '30 seconds' OR last_ip IS DISTINCT FROM $3::inet) FOR UPDATE SKIP LOCKED)")
            .bind(principal.session_id).bind(service.idle).bind(entry.source.to_string()).execute(&service.pool).await?;
    }
    Ok(found)
}

pub async fn issue(
    service: &Service,
    tx: &mut Transaction<'_, Postgres>,
    user: Uuid,
    version: i64,
    source: std::net::IpAddr,
    headers: &mut HeaderMap,
) -> Result<Uuid> {
    let session = Uuid::new_v4();
    let token = crypto::token()?;
    let csrf = crypto::token()?;
    sqlx::query("INSERT INTO auth.sessions(id,user_id,digest,csrf_digest,credential_version,idle_until,absolute_until,last_ip)
         VALUES($1,$2,$3,$4,$5,clock_timestamp()+make_interval(secs=>$6),clock_timestamp()+make_interval(secs=>$7),$8::inet)")
        .bind(session).bind(user).bind(session_digest(service, &token)).bind(crypto::digest(&csrf))
        .bind(version).bind(service.idle).bind(service.absolute).bind(source.to_string()).execute(&mut **tx).await?;
    set_cookie(service, headers, Cookie::Session, &token, service.absolute)?;
    set_cookie(service, headers, Cookie::Csrf, &csrf, service.absolute)?;
    Ok(session)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::{Transport, TransportMode};

    #[tokio::test]
    async fn direct_http_uses_separate_cookies_and_session_digests() {
        let pool = sqlx::PgPool::connect_lazy("postgresql://unused@localhost/unused").unwrap();
        let http = Service::with_transport(
            pool.clone(),
            "http://localhost:8080".into(),
            Transport::Direct(TransportMode::Http),
            None,
            false,
            3600,
            43200,
        )
        .unwrap();
        let https = Service::with_transport(
            pool,
            "https://localhost:8443".into(),
            Transport::Direct(TransportMode::Https),
            None,
            false,
            3600,
            43200,
        )
        .unwrap();
        let token = "a".repeat(64);
        let mut set = HeaderMap::new();
        for (service, expected) in [(&http, "platform-dev-session"), (&https, "__Host-platform")] {
            set_cookie(service, &mut set, Cookie::Session, &token, 300).unwrap();
            let value = set.get(header::SET_COOKIE).unwrap().to_str().unwrap();
            assert!(value.starts_with(&format!("{expected}=")));
            assert_eq!(value.contains("; Secure"), service.secure_cookies());
            assert!(value.contains("; Path=/") && value.contains("; HttpOnly"));
            assert!(value.contains("; SameSite=Lax") && value.contains("; Max-Age=300"));
            set.clear();
        }

        let mut incoming = HeaderMap::new();
        incoming.insert(
            header::COOKIE,
            format!("platform-dev-session={token}").parse().unwrap(),
        );
        assert_eq!(
            cookie(&http, &incoming, Cookie::Session),
            Some(token.clone())
        );
        assert_eq!(cookie(&https, &incoming, Cookie::Session), None);
        assert_ne!(
            session_digest(&http, &token),
            session_digest(&https, &token)
        );
        assert_eq!(session_digest(&https, &token), crypto::digest(&token));
    }
}
