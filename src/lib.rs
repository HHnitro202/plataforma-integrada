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
