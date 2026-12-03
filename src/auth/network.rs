use anyhow::{ensure, Context, Result};
use axum::http::Uri;
use ipnet::IpNet;
use std::net::{IpAddr, SocketAddr};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TransportMode {
    Http,
    Https,
    Proxy,
}

impl TransportMode {
    fn parse(value: &str) -> Result<Self> {
        match value {
            "http" => Ok(Self::Http),
            "https" => Ok(Self::Https),
            "proxy" => Ok(Self::Proxy),
            _ => anyhow::bail!("PLATFORM_TRANSPORT must be http, https, or proxy"),
        }
    }

    pub(super) fn scheme(self) -> &'static str {
        if self == Self::Http {
            "http"
        } else {
            "https"
        }
    }
}

pub struct Network {
    pub mode: TransportMode,
    pub addr: SocketAddr,
    pub origin: String,
    pub external_port: u16,
    pub reload_addr: Option<SocketAddr>,
    pub(super) clients: Option<Vec<IpNet>>,
}

impl Network {
    pub fn from_env(
        site_addr: SocketAddr,
        reload_port: u32,
        watching: bool,
        development: bool,
    ) -> Result<Self> {
        use crate::config::setting;
        let mode = TransportMode::parse(
            &setting("PLATFORM_TRANSPORT")?.unwrap_or_else(|| "proxy".into()),
        )?;
        let addr = setting("PLATFORM_LISTEN_ADDR")?
            .map(|value| value.parse::<SocketAddr>())
            .transpose()
            .context("Invalid PLATFORM_LISTEN_ADDR")?
            .unwrap_or(site_addr);
        ensure!(addr.port() != 0, "Set a nonzero listener port");
        if mode == TransportMode::Proxy {
            ensure!(
                addr.ip().is_loopback(),
                "Proxy mode requires a loopback listener"
            );
        }
        if mode == TransportMode::Http && !development {
            ensure!(
                setting("PLATFORM_ALLOW_INSECURE_HTTP")?.as_deref() == Some("1"),
                "Plain HTTP outside development requires PLATFORM_ALLOW_INSECURE_HTTP=1 for isolated internal testing"
            );
        }

        let clients = setting("PLATFORM_CLIENTS")?.or(setting("PLATFORM_DEV_CLIENTS")?);
        let clients = resolve_clients(clients.as_deref(), mode, development, addr.ip())?;
        let origin = match setting("PLATFORM_AUTH_ORIGIN")? {
            Some(origin) => origin,
            None if mode == TransportMode::Proxy => "https://localhost:8443".into(),
            None => {
                let host = setting("PLATFORM_DEV_HOST")?
                    .or_else(|| {
                        addr.ip().is_loopback().then(|| match addr.ip() {
                            IpAddr::V4(ip) => ip.to_string(),
                            IpAddr::V6(ip) => format!("[{ip}]"),
                        })
                    })
                    .context(
                        "Set PLATFORM_AUTH_ORIGIN to the browser URL or set PLATFORM_DEV_HOST",
                    )?;
                let default_port = if mode == TransportMode::Http { 80 } else { 443 };
                let authority = if addr.port() == default_port {
                    host
                } else {
                    format!("{host}:{}", addr.port())
                };
                format!("{}://{authority}", mode.scheme())
            }
        };
        let uri = parse_origin(&origin, mode)?;
        let external_port =
            uri.port_u16()
                .unwrap_or(if mode == TransportMode::Http { 80 } else { 443 });
        if mode != TransportMode::Proxy {
            ensure!(
                external_port == addr.port(),
                "PLATFORM_AUTH_ORIGIN must use the direct listener port"
            );
        }

        let reload_addr = if watching {
            ensure!(
                site_addr.ip().is_loopback(),
                "cargo leptos watch requires a loopback LEPTOS_SITE_ADDR. Use PLATFORM_LISTEN_ADDR for the external listener"
            );
            ensure!(
                addr.port() == site_addr.port() &&
                    (addr.ip() == site_addr.ip() || addr.ip().is_unspecified() && addr.is_ipv4() == site_addr.is_ipv4()),
                "The listener must include the loopback address and port configured for cargo leptos watch"
            );
            let port = u16::try_from(reload_port).context("Invalid reload port")?;
            ensure!(
                port != 0 && port != addr.port(),
                "Set distinct, nonzero application and reload ports"
            );
            development.then(|| SocketAddr::new(site_addr.ip(), port))
        } else {
            None
        };

        Ok(Self {
            mode,
            addr,
            origin,
            external_port,
            reload_addr,
            clients,
        })
    }

    pub async fn tls_config(&self) -> Result<Option<axum_server::tls_rustls::RustlsConfig>> {
        use crate::config::setting;
        if self.mode != TransportMode::Https {
            return Ok(None);
        }
        let cert = setting("PLATFORM_TLS_CERT")?
            .context("Set PLATFORM_TLS_CERT to a certificate chain in PEM format")?;
        let key = setting("PLATFORM_TLS_KEY")?
            .context("Set PLATFORM_TLS_KEY to the private key in PEM format")?;
        let _ = rustls::crypto::ring::default_provider().install_default();
        let tls = axum_server::tls_rustls::RustlsConfig::from_pem_file(cert, key)
            .await
            .context("Cannot load the HTTPS certificate and key")?;
        Ok(Some(tls))
    }
}

pub(super) fn parse_origin(origin: &str, mode: TransportMode) -> Result<Uri> {
    let scheme = mode.scheme();
    let uri: Uri = origin.parse().context("Invalid PLATFORM_AUTH_ORIGIN")?;
    let authority = uri
        .authority()
        .context("Set PLATFORM_AUTH_ORIGIN to the browser URL")?;
    let default_port = if mode == TransportMode::Http { 80 } else { 443 };
    ensure!(
        uri.scheme_str() == Some(scheme) && origin == format!("{scheme}://{authority}")
            && !authority.as_str().contains('@') && uri.port_u16() != Some(default_port),
        "Set PLATFORM_AUTH_ORIGIN to a canonical {scheme} origin without a path or an explicit default port"
    );
    Ok(uri)
}

fn resolve_clients(
    clients: Option<&str>,
    mode: TransportMode,
    development: bool,
    bind: IpAddr,
) -> Result<Option<Vec<IpNet>>> {
    match clients {
        Some("any") => {
            ensure!(
                development && mode != TransportMode::Proxy,
                "PLATFORM_CLIENTS=any is available only for direct development listeners"
            );
            Ok(None)
        }
        Some(list) => parse_clients(list).map(Some),
        None if mode == TransportMode::Proxy => Ok(None),
        None if bind.is_loopback() => parse_clients("127.0.0.0/8 ::1").map(Some),
        None => anyhow::bail!(
            "Set PLATFORM_CLIENTS to the allowed IP addresses or CIDRs for a network listener"
        ),
    }
}

pub(super) fn parse_clients(value: &str) -> Result<Vec<IpNet>> {
    let clients: Vec<_> = value
        .split_ascii_whitespace()
        .map(|entry| {
            entry
                .parse::<IpAddr>()
                .map(|ip| IpNet::from(ip.to_canonical()))
                .or_else(|_| entry.parse::<IpNet>())
        })
        .collect::<std::result::Result<_, _>>()
        .context("Invalid IP address or CIDR in PLATFORM_CLIENTS")?;
    ensure!(
        !clients.is_empty() && clients.iter().all(|network| network.prefix_len() != 0),
        "Set PLATFORM_CLIENTS to authorized IP addresses or CIDRs without /0"
    );
    Ok(clients)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn any_client_is_available_only_in_direct_development() {
        let bind = "0.0.0.0".parse().unwrap();
        assert!(
            resolve_clients(Some("any"), TransportMode::Http, true, bind)
                .unwrap()
                .is_none()
        );
        assert!(
            resolve_clients(Some("any"), TransportMode::Https, true, bind)
                .unwrap()
                .is_none()
        );
        assert!(resolve_clients(Some("any"), TransportMode::Http, false, bind).is_err());
        assert!(resolve_clients(Some("any"), TransportMode::Proxy, true, bind).is_err());
        assert!(resolve_clients(None, TransportMode::Http, true, bind).is_err());
    }

    #[test]
    fn validates_scheme_and_origin_without_falling_back_to_plaintext() {
        assert!(parse_origin("http://dev.example:8080", TransportMode::Http).is_ok());
        assert!(parse_origin("https://dev.example", TransportMode::Https).is_ok());
        assert!(parse_origin("https://proxy.example:8443", TransportMode::Proxy).is_ok());
        for value in [
            "http://dev.example",
            "https://dev.example/path",
            "https://dev.example:443",
        ] {
            assert!(parse_origin(value, TransportMode::Https).is_err());
        }
        assert!(parse_clients("192.168.0.0/24 127.0.0.1").is_ok());
        assert!(parse_clients("").is_err());
        assert!(parse_clients("0.0.0.0/0").is_err());
    }
}
