mod batches;
mod cadastral_store;
mod http;
mod multipart;
mod reconcile_store;
mod report;
mod repository;
mod storage;
mod worker;

pub use http::routes;
pub(crate) use reconcile_store::{lock as lock_publication, lock_review as lock_published_review};
pub use report::check as check_bulk_payroll;
pub use worker::{run, run_until};

use anyhow::{ensure, Context, Result};
use module_esocial::ingestion::SCRATCH_BYTES_PER_WORKER;
use std::{path::PathBuf, sync::Arc};

#[derive(Clone)]
pub struct Config {
    store: Arc<storage::Storage>,
    local: Option<PathBuf>,
    worker_scratch: Option<PathBuf>,
    local_snapshots: Arc<tokio::sync::Semaphore>,
    max_bytes: u64,
    retained_budget: u64,
    concurrency: i32,
}

#[derive(Clone, Copy)]
pub struct StartupMode {
    development_storage: bool,
    pub run_worker: bool,
}

impl StartupMode {
    pub fn is_development(self) -> bool {
        self.development_storage
    }

    pub fn detect(explicit_dev: bool) -> Result<Self> {
        let environment = crate::config::setting("LEPTOS_ENV")?;
        Self::resolve(
            environment.as_deref(),
            std::env::var_os("LEPTOS_WATCH").is_some(),
            explicit_dev,
        )
    }

    fn resolve(environment: Option<&str>, watching: bool, explicit_dev: bool) -> Result<Self> {
        let development = environment.map(is_development);
        ensure!(
            !explicit_dev || development != Some(false),
            "--dev requires LEPTOS_ENV=DEV. In production start the installed platform services."
        );
        let local_start = watching || explicit_dev;
        let development_storage = development.unwrap_or(local_start);
        Ok(Self {
            development_storage,
            run_worker: development_storage && local_start,
        })
    }
}

impl Config {
    pub fn from_env(site_root: Option<&str>) -> Result<Self> {
        Self::load(site_root, StartupMode::detect(false)?)
    }

    pub fn load(site_root: Option<&str>, mode: StartupMode) -> Result<Self> {
        let root = storage_root(
            crate::config::setting("ESOCIAL_STORAGE_DIR")?,
            mode.development_storage,
        );
        let max_bytes = number("ESOCIAL_JOB_UPLOAD_MAX_BYTES", 256 * 1024 * 1024)?;
        let concurrency = number("ESOCIAL_JOB_WORKERS", 2)?;
        let budget = number("ESOCIAL_JOB_STORAGE_BYTES", 8 * 1024 * 1024 * 1024)?;
        ensure!(
            (1..=2 * 1024 * 1024 * 1024).contains(&max_bytes),
            "ESOCIAL_JOB_UPLOAD_MAX_BYTES must be between 1 and 2147483648"
        );
        ensure!(
            (1..=4).contains(&concurrency),
            "ESOCIAL_JOB_WORKERS must be between 1 and 4"
        );
        ensure!(
            budget <= i64::MAX as u64,
            "ESOCIAL_JOB_STORAGE_BYTES exceeds supported storage size"
        );
        // Account for a verified disk snapshot and any local staging/recovery
        // alongside the existing bounded nested ZIP spill.
        let scratch = concurrency * (SCRATCH_BYTES_PER_WORKER + 2 * max_bytes);
        let retained_budget = budget
            .checked_sub(scratch)
            .context("Storage quota is too small for worker scratch space")?;
        ensure!(
            retained_budget >= max_bytes,
            "Storage quota must retain at least one maximum-size source"
        );
        let configured_site = crate::config::setting("LEPTOS_SITE_ROOT")?;
        let shared = match crate::config::setting("ESOCIAL_STORAGE_SHARED")?.as_deref() {
            None | Some("0") => false,
            Some("1") => true,
            _ => anyhow::bail!("ESOCIAL_STORAGE_SHARED must be 0 or 1"),
        };
        let store = storage::Storage::open(root.clone(), site_root.or(configured_site.as_deref()), shared)
            .with_context(|| format!("Cannot initialize managed eSocial storage at {}. Provision mode 0700 for one service identity or mode 2770 for the dedicated service group", root.display()))?;
        let local = crate::config::setting("ESOCIAL_IMPORT_DIR")?
            .filter(|value| !value.trim().is_empty())
            .map(PathBuf::from);
        Ok(Self {
            store: Arc::new(store),
            local,
            worker_scratch: crate::config::setting("ESOCIAL_WORKER_SCRATCH_DIR")?
                .filter(|value| !value.trim().is_empty())
                .map(PathBuf::from),
            local_snapshots: Arc::new(tokio::sync::Semaphore::new(1)),
            max_bytes,
            retained_budget,
            concurrency: concurrency as i32,
        })
    }
}

fn is_development(value: &str) -> bool {
    value.eq_ignore_ascii_case("dev") || value.eq_ignore_ascii_case("development")
}

fn storage_root(configured: Option<String>, development: bool) -> PathBuf {
    configured
        .filter(|value| !value.trim().is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(if development {
                "./storage/esocial"
            } else {
                "/var/lib/platform/esocial"
            })
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn watch_and_explicit_development_start_the_worker() {
        let watched = StartupMode::resolve(None, true, false).unwrap();
        assert!(watched.development_storage && watched.run_worker);
        let explicit = StartupMode::resolve(None, false, true).unwrap();
        assert!(explicit.development_storage && explicit.run_worker);
        let standalone_dev = StartupMode::resolve(Some("DEV"), false, false).unwrap();
        assert!(standalone_dev.development_storage && !standalone_dev.run_worker);
    }

    #[test]
    fn production_keeps_separate_storage_and_worker_even_with_watch_enabled() {
        for (environment, watching) in [(None, false), (Some("PROD"), true)] {
            let mode = StartupMode::resolve(environment, watching, false).unwrap();
            assert!(!mode.development_storage && !mode.run_worker);
        }
        assert!(StartupMode::resolve(Some("PROD"), false, true).is_err());
    }

    #[test]
    fn development_and_production_default_to_private_local_storage() {
        assert_eq!(storage_root(None, true), PathBuf::from("./storage/esocial"));
        assert_eq!(
            storage_root(Some("  ".into()), true),
            storage_root(None, true)
        );
        assert_eq!(
            storage_root(None, false),
            PathBuf::from("/var/lib/platform/esocial")
        );
        for development in [true, false] {
            assert_eq!(
                storage_root(Some("./override/esocial".into()), development),
                PathBuf::from("./override/esocial")
            );
        }
    }
}

fn number(name: &'static str, default: u64) -> Result<u64> {
    crate::config::setting(name)?
        .filter(|s| !s.trim().is_empty())
        .map(|s| {
            s.parse()
                .with_context(|| format!("{name} must be an unsigned integer"))
        })
        .transpose()
        .map(|n| n.unwrap_or(default))
}

pub(crate) async fn admin_worker(pool: &sqlx::PgPool, config: &Config) -> sqlx::Result<bool> {
    worker::available(pool, config).await
}

impl Config {
    pub(crate) fn admin_disk(&self) -> Result<u64> {
        self.store.available_bytes()
    }
}
