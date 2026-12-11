#![recursion_limit = "256"]

#[cfg(feature = "ssr")]
pub mod absence_http;
pub mod app;
mod app_shell;
#[cfg(feature = "ssr")]
pub mod auth;
#[cfg(feature = "ssr")]
mod config;
#[cfg(feature = "ssr")]
mod consultation_export;
#[cfg(feature = "ssr")]
pub mod consultation_http;
mod consultation_page;
mod consultation_period;
mod consultation_view;
#[cfg(feature = "ssr")]
pub mod db;
mod esocial;
#[cfg(feature = "ssr")]
pub mod esocial_http;
#[cfg(feature = "ssr")]
pub mod payroll_averages_http;
#[cfg(feature = "ssr")]
pub mod payroll_workspace;
mod payroll_workspace_page;
#[cfg(feature = "ssr")]
pub mod pending_http;
mod pending_page;
mod registry;
#[cfg(feature = "ssr")]
pub mod registry_http;
#[cfg(feature = "ssr")]
pub mod rubric_http;
mod rubric_page;
mod working_company;

#[cfg(feature = "hydrate")]
#[wasm_bindgen::prelude::wasm_bindgen]
pub fn hydrate() {
    console_error_panic_hook::set_once();
    leptos::mount::hydrate_body(app::App);
}

#[cfg(feature = "ssr")]
pub mod ingest_jobs;
mod ingest_page;

#[cfg(any(feature = "hydrate", feature = "ssr"))]
const SECURE_CSRF_COOKIE: &str = "__Host-platform-csrf";
#[cfg(any(feature = "hydrate", feature = "ssr"))]
const HTTP_CSRF_COOKIE: &str = "platform-dev-csrf";

#[cfg(feature = "hydrate")]
pub(crate) fn csrf_header(
    request: gloo_net::http::RequestBuilder,
) -> gloo_net::http::RequestBuilder {
    use wasm_bindgen::JsCast;
    let cookie_name = match leptos::prelude::window()
        .location()
        .protocol()
        .ok()
        .as_deref()
    {
        Some("http:") => HTTP_CSRF_COOKIE,
        Some("https:") => SECURE_CSRF_COOKIE,
        _ => return request,
    };
    let token = leptos::prelude::document()
        .dyn_into::<web_sys::HtmlDocument>()
        .ok()
        .and_then(|document| document.cookie().ok())
        .and_then(|cookies| {
            cookies
                .split(';')
                .filter_map(|cookie| cookie.trim().split_once('='))
                .find_map(|(name, value)| (name == cookie_name).then(|| value.to_owned()))
        });
    if let Some(token) = token {
        request.header("x-platform-csrf", &token)
    } else {
        request
    }
}

#[cfg(feature = "ssr")]
pub fn runtime_shutdown_seconds() -> anyhow::Result<u64> {
    let seconds = config::setting("PLATFORM_SHUTDOWN_SECONDS")?
        .map(|value| value.parse::<u64>())
        .transpose()?
        .unwrap_or(15);
    anyhow::ensure!(
        (1..=120).contains(&seconds),
        "PLATFORM_SHUTDOWN_SECONDS must be between 1 and 120"
    );
    Ok(seconds)
}
