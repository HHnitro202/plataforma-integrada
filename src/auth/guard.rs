use super::{accounts, audit_denial, session, Error, Service};
use axum::{
    extract::{ConnectInfo, Request, State},
    http::{header, HeaderMap, Method, StatusCode},
    middleware::Next,
    response::{IntoResponse, Redirect, Response},
};
use std::net::{IpAddr, SocketAddr};
use subtle::ConstantTimeEq;
use uuid::Uuid;

#[derive(Clone)]
pub struct VerifiedOrigin;

pub fn routes<S: Clone + Send + Sync + 'static>(service: Service) -> axum::Router<S> {
    accounts::routes(service)
}

pub async fn protect(State(service): State<Service>, mut request: Request, next: Next) -> Response {
    let id = Uuid::new_v4();
    let path = request.uri().path().to_owned();
    let method = request.method().clone();
    if path == "/health/ready"
        && [
            "x-platform-proxy-proof",
            "x-forwarded-for",
            "x-forwarded-proto",
            "forwarded",
        ]
        .iter()
        .any(|key| request.headers().contains_key(*key))
    {
        return Error::Denied.into_response();
    }
    if matches!(method, Method::GET | Method::HEAD)
        && (matches!(path.as_str(), "/health/live" | "/health/ready")
            || path.starts_with("/pkg/") && !path.contains("..") && !path.contains('%'))
    {
        return next.run(request).await;
    }
    let Some(source) = validated_transport(&service, &request) else {
        return Error::Origin.into_response();
    };
    let who = match session::authenticate(&service, request.headers(), id).await {
        Ok(who) => who,
        Err(error) => return error.into_response(),
    };
    let entry = matches!(path.as_str(), "/entrar" | "/ativar-conta");
    if who.is_none() && !entry && !(method == Method::GET && path == "/ajuda") {
        if matches!(method, Method::GET | Method::HEAD) && !path.starts_with("/api/") {
            return secure(Redirect::to("/entrar").into_response(), id);
        }
        return secure(Error::Session.into_response(), id);
    }
    let account_form = method == Method::POST
        && matches!(
            path.as_str(),
            "/sair" | "/conta/senha" | "/conta/sessoes" | "/administracao/usuarios"
        );
    let dashboard_read = method == Method::POST && path == "/api/platform-status";
    if !matches!(method, Method::GET | Method::HEAD) {
        let origin = single(request.headers(), header::ORIGIN.as_str());
        let fetch_site = single(request.headers(), "sec-fetch-site");
        if origin != Some(service.origin.as_str())
            || fetch_site.is_some_and(|value| value != "same-origin")
            || (!entry
                && !account_form
                && !dashboard_read
                && !who
                    .as_ref()
                    .is_some_and(|who| session::csrf(request.headers(), who)))
        {
            audit_denial(&service.pool, who.as_ref(), id, "csrf", "denied").await;
            return secure(Error::Origin.into_response(), id);
        }
    }
    if let Some(who) = &who {
        if let Err(error) = super::policy::authorize(&service.pool, who, &method, &path).await {
            if matches!(error, Error::Denied) {
                audit_denial(&service.pool, Some(who), id, "permission", "denied").await;
            }
            if matches!(error, Error::Denied) && method == Method::GET && !path.starts_with("/api/")
            {
                return secure(accounts::denied_page(), id);
            }
            return secure(error.into_response(), id);
        }
        request.extensions_mut().insert(who.clone());
    }
    request.extensions_mut().insert(accounts::Entry {
        request: id,
        source,
    });
    request.extensions_mut().insert(VerifiedOrigin);
    let response = next.run(request).await;
    if response.status() == StatusCode::FORBIDDEN && who.is_some() {
        audit_denial(&service.pool, who.as_ref(), id, "resource", "denied").await;
    }
    secure(response, id)
}

fn secure(mut response: Response, id: Uuid) -> Response {
    use axum::http::HeaderValue;
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response.headers_mut().insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    response.headers_mut().insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    response
        .headers_mut()
        .insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    response.headers_mut().insert(
        "x-request-id",
        HeaderValue::from_str(&id.to_string()).expect("UUID header"),
    );
    response
}

fn single<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    let mut entries = headers.get_all(name).iter();
    let value = entries.next()?.to_str().ok()?;
    entries.next().is_none().then_some(value)
}

fn validated_transport(service: &Service, request: &Request) -> Option<IpAddr> {
    let peer = request
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()?
        .0
        .ip();
    let headers = request.headers();
    if !peer.is_loopback() || single(headers, "host")? != service.authority {
        return None;
    }
    let expected_peer = service.proxy?;
    let expected_secret = service.proxy_secret.as_deref()?;
    let secret = single(headers, "x-platform-proxy-proof")?;
    if expected_peer != peer
        || !bool::from(secret.as_bytes().ct_eq(expected_secret.as_bytes()))
        || single(headers, "x-forwarded-proto")? != "https"
        || headers.contains_key("forwarded")
        || headers.contains_key("x-forwarded-host")
    {
        return None;
    }
    single(headers, "x-forwarded-for")?.parse().ok()
}
