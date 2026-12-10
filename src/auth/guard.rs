use super::{accounts, audit_denial, session, Error, Service, Transport};
use crate::app_shell::{Screen, ShellSession};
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
    let proxy = matches!(service.transport, Transport::Proxy { .. });
    let peer_is_local = request
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .is_some_and(|peer| peer.0.ip().is_loopback());
    let probe = matches!(method, Method::GET | Method::HEAD)
        && matches!(path.as_str(), "/health/live" | "/health/ready");
    let forwarded = [
        "x-platform-proxy-proof",
        "x-forwarded-for",
        "x-forwarded-proto",
        "forwarded",
    ]
    .iter()
    .any(|key| request.headers().contains_key(*key));

    // Installed service probes talk to the loopback backend directly.
    if proxy && probe && peer_is_local && !forwarded {
        return next.run(request).await;
    }
    let Some(source) = validated_transport(&service, &request) else {
        return secure(Error::Origin.into_response(), id);
    };
    if path == "/health/ready" && (proxy || !peer_is_local || forwarded) {
        return secure(Error::Denied.into_response(), id);
    }
    if probe
        || matches!(method, Method::GET | Method::HEAD)
            && path.starts_with("/pkg/")
            && !path.contains("..")
            && !path.contains('%')
    {
        return next.run(request).await;
    }
    let entry = accounts::Entry {
        request: id,
        source,
    };
    let who = match session::authenticate(&service, request.headers(), entry).await {
        Ok(who) => who,
        Err(error) => return error.into_response(),
    };
    if who.as_ref().is_some_and(|who| who.must_change_password)
        && !matches!(path.as_str(), "/conta/senha" | "/conta/sessoes" | "/sair")
    {
        let response = if matches!(method, Method::GET | Method::HEAD) && !path.starts_with("/api/")
        {
            Redirect::to("/conta/senha").into_response()
        } else {
            Error::Denied.into_response()
        };
        return secure(response, id);
    }
    // Authenticate the browser before contacting the loopback watcher.
    if path == "/live_reload" {
        let response = if !service.development_reload {
            StatusCode::NOT_FOUND.into_response()
        } else if method != Method::GET
            || single(request.headers(), header::ORIGIN.as_str()) != Some(service.origin.as_str())
        {
            Error::Origin.into_response()
        } else if who.is_none() {
            Error::Session.into_response()
        } else {
            next.run(request).await
        };
        return secure(response, id);
    }
    let entry_page = matches!(path.as_str(), "/entrar" | "/ativar-conta");
    if who.is_none() && !entry_page && !(method == Method::GET && path == "/ajuda") {
        if matches!(method, Method::GET | Method::HEAD) && !path.starts_with("/api/") {
            return secure(Redirect::to("/entrar").into_response(), id);
        }
        return secure(Error::Session.into_response(), id);
    }
    let account_form = method == Method::POST
        && matches!(
            path.as_str(),
            "/sair"
                | "/conta/senha"
                | "/conta/sessoes"
                | "/administracao/usuarios"
                | "/administracao/sessoes"
                | "/administracao/empresas"
        );
    let dashboard_read = method == Method::POST
        && matches!(
            path.as_str(),
            "/api/platform-status" | "/api/admin-console-access"
        );
    if !matches!(method, Method::GET | Method::HEAD) {
        let origin = single(request.headers(), header::ORIGIN.as_str());
        let fetch_site = single(request.headers(), "sec-fetch-site");
        if origin != Some(service.origin.as_str())
            || fetch_site.is_some_and(|value| value != "same-origin")
            || (!entry_page
                && !account_form
                && !dashboard_read
                && !who
                    .as_ref()
                    .is_some_and(|who| session::csrf(request.headers(), who)))
        {
            audit_denial(&service.pool, who.as_ref(), entry, "csrf", "denied", None).await;
            return secure(Error::Origin.into_response(), id);
        }
    }
    if let Some(who) = &who {
        if let Err(error) = super::policy::authorize(&service.pool, who, &method, &path).await {
            if matches!(error, Error::Denied) {
                audit_denial(
                    &service.pool,
                    Some(who),
                    entry,
                    "permission",
                    "denied",
                    None,
                )
                .await;
            }
            if matches!(error, Error::Denied) && method == Method::GET && !path.starts_with("/api/")
            {
                let shell = ShellSession::for_request(&service, who, request.headers()).await;
                return secure(accounts::denied_page(shell), id);
            }
            return secure(error.into_response(), id);
        }
        let presents_shell = matches!(method, Method::GET | Method::HEAD)
            || (method == Method::POST && path == Screen::Users.path());
        if presents_shell && Screen::from_path(&path).is_some() {
            let shell = ShellSession::for_request(&service, who, request.headers()).await;
            request.extensions_mut().insert(shell);
        }
        request.extensions_mut().insert(who.clone());
    }
    request.extensions_mut().insert(entry);
    request.extensions_mut().insert(VerifiedOrigin);
    let response = next.run(request).await;
    if response.status() == StatusCode::FORBIDDEN && who.is_some() {
        audit_denial(
            &service.pool,
            who.as_ref(),
            entry,
            "resource",
            "denied",
            None,
        )
        .await;
    }
    secure(response, id)
}

fn secure(mut response: Response, id: Uuid) -> Response {
    use axum::http::HeaderValue;
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    // A no-referrer document sends Origin: null on native form POSTs.
    // Preserve the origin for forms while withholding referrers across origins.
    let contains_html = response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.starts_with("text/html"));
    let referrer_policy = if contains_html {
        "same-origin"
    } else {
        "no-referrer"
    };
    response.headers_mut().insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static(referrer_policy),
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
    let target = request.uri().authority().map(|value| value.as_str());
    let host = single(headers, "host");
    if target.or(host) != Some(service.authority.as_str())
        || headers.contains_key("host") && host != Some(service.authority.as_str())
    {
        return None;
    }
    let source = match &service.transport {
        Transport::Direct(_) => peer.to_canonical(),
        Transport::Proxy {
            peer: expected_peer,
            secret: expected_secret,
        } => {
            let secret = single(headers, "x-platform-proxy-proof")?;
            if *expected_peer != peer
                || !bool::from(secret.as_bytes().ct_eq(expected_secret.as_bytes()))
                || single(headers, "x-forwarded-proto")? != "https"
                || headers.contains_key("forwarded")
                || headers.contains_key("x-forwarded-host")
            {
                return None;
            }
            single(headers, "x-forwarded-for")?
                .parse::<IpAddr>()
                .ok()?
                .to_canonical()
        }
    };
    service.client_allowed(source).then_some(source)
}

/// The watcher sends reload notifications only. Its loopback connection
/// receives a fresh WebSocket handshake with no browser credentials.
pub fn reload_route<S: Clone + Send + Sync + 'static>(
    watcher_addr: SocketAddr,
    stop: tokio::sync::watch::Receiver<bool>,
) -> axum::Router<S> {
    axum::Router::new().route(
        "/live_reload",
        axum::routing::get(move |upgrade: axum::extract::ws::WebSocketUpgrade| {
            let mut stop = stop.clone();
            async move {
                use axum::extract::ws::Message;
                use futures_util::StreamExt;
                use tokio_tungstenite::tungstenite::Message as WatchMessage;
                let url = format!("ws://{watcher_addr}/live_reload");
                let connected = tokio::select! {
                    biased;
                    _ = stop.wait_for(|requested| *requested) => return StatusCode::SERVICE_UNAVAILABLE.into_response(),
                    connected = tokio::time::timeout(
                        std::time::Duration::from_secs(2), tokio_tungstenite::connect_async(url),
                    ) => connected,
                };
                let Ok(Ok((mut watcher, _))) = connected else {
                    return StatusCode::SERVICE_UNAVAILABLE.into_response();
                };
                upgrade.max_message_size(16 * 1024).max_frame_size(16 * 1024).on_upgrade(move |mut browser| async move {
                    let bridge = async {
                        loop {
                            tokio::select! {
                                incoming = browser.recv() => match incoming {
                                    None | Some(Err(_) | Ok(Message::Close(_))) => break,
                                    _ => {}
                                },
                                update = watcher.next() => match update {
                                    Some(Ok(WatchMessage::Text(text))) => {
                                        if browser.send(Message::Text(text.as_str().into())).await.is_err() {
                                            break;
                                        }
                                    }
                                    Some(Ok(WatchMessage::Ping(_) | WatchMessage::Pong(_))) => {}
                                    _ => break,
                                },
                            }
                        }
                    };
                    tokio::select! {
                        biased;
                        _ = stop.wait_for(|requested| *requested) => {},
                        _ = bridge => {}
                    }
                })
            }
        }),
    )
}

#[cfg(test)]
mod transport_tests {
    use super::*;
    use axum::{body::Body, http::Request as HttpRequest};

    const AUTHORITY: &str = "192.0.2.10:8443";

    fn request(peer: &str) -> Request {
        let mut request = HttpRequest::builder()
            .header(header::HOST, AUTHORITY)
            .body(Body::empty())
            .unwrap();
        request
            .extensions_mut()
            .insert(ConnectInfo(peer.parse::<SocketAddr>().unwrap()));
        request
    }

    #[tokio::test]
    async fn native_transport_uses_only_the_socket_and_checks_authority() {
        let service = Service::with_transport(
            sqlx::PgPool::connect_lazy("postgresql://unused@localhost/unused").unwrap(),
            format!("https://{AUTHORITY}"),
            Transport::Direct(super::super::TransportMode::Https),
            Some(super::super::network::parse_clients("127.0.0.1 192.0.2.64/26").unwrap()),
            false,
            3600,
            43200,
        )
        .unwrap();
        let mut denied = request("192.0.2.63:1234");
        denied.headers_mut().insert(
            "x-forwarded-for",
            axum::http::HeaderValue::from_static("192.0.2.65"),
        );
        assert_eq!(validated_transport(&service, &denied), None);
        assert_eq!(
            validated_transport(&service, &request("192.0.2.65:1234")),
            Some("192.0.2.65".parse().unwrap())
        );
        assert_eq!(
            validated_transport(&service, &request("127.0.0.1:1234")),
            Some(IpAddr::V4(std::net::Ipv4Addr::LOCALHOST))
        );

        let mut http2 = request("192.0.2.65:1234");
        http2.headers_mut().remove(header::HOST);
        *http2.uri_mut() = format!("https://{AUTHORITY}/entrar").parse().unwrap();
        assert!(validated_transport(&service, &http2).is_some());
        http2.headers_mut().insert(
            header::HOST,
            axum::http::HeaderValue::from_static("other.example"),
        );
        assert_eq!(validated_transport(&service, &http2), None);
    }
}
