#![recursion_limit = "256"]

pub mod app;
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
#[cfg(feature = "ssr")]
pub mod db;
mod esocial;
#[cfg(feature = "ssr")]
pub mod esocial_http;
#[cfg(feature = "ssr")]
pub mod pending_http;
mod pending_page;
mod registry;
#[cfg(feature = "ssr")]
pub mod registry_http;
#[cfg(feature = "ssr")]
pub mod rubric_http;
mod rubric_page;

#[cfg(feature = "hydrate")]
#[wasm_bindgen::prelude::wasm_bindgen]
pub fn hydrate() {
    console_error_panic_hook::set_once();
    leptos::mount::hydrate_body(app::App);
}

#[cfg(feature = "ssr")]
pub mod ingest_jobs;
mod ingest_page;

#[cfg(feature = "hydrate")]
pub(crate) fn csrf_header(
    request: gloo_net::http::RequestBuilder,
) -> gloo_net::http::RequestBuilder {
    use wasm_bindgen::JsCast;
    let token = leptos::prelude::document()
        .dyn_into::<web_sys::HtmlDocument>()
        .ok()
        .and_then(|document| document.cookie().ok())
        .and_then(|cookies| {
            cookies.split(';').find_map(|cookie| {
                cookie
                    .trim()
                    .strip_prefix("__Host-platform-csrf=")
                    .map(str::to_owned)
            })
        });
    if let Some(token) = token {
        request.header("x-platform-csrf", &token)
    } else {
        request
    }
}
