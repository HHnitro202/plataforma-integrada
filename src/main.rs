#[cfg(feature = "ssr")]
#[path = "runtime/shutdown.rs"]
mod shutdown;

#[cfg(feature = "ssr")]
fn main() -> anyhow::Result<()> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let result = runtime.block_on(start());
    // Tokio cannot cancel a running blocking syscall. The supervisor has
    // already afforded services their drain deadline before process exit.
    runtime.shutdown_background();
    result
}

#[cfg(feature = "ssr")]
async fn start() -> anyhow::Result<()> {
    use anyhow::Context;
    use axum::{http::StatusCode, middleware, routing::get, Router};
    use leptos::prelude::*;
    use leptos_axum::{generate_route_list, LeptosRoutes};
    use platform_web::{
        app::{shell, App},
        auth, db, esocial_http, ingest_jobs,
    };
    use std::net::SocketAddr;

    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut explicit_dev = false;
    match args.first().map(String::as_str) {
        Some("--inspect-zip") if args.len() == 2 => {
            let inventory = module_esocial::inspect(std::path::Path::new(&args[1]))?;
            println!("{}", serde_json::to_string_pretty(&inventory)?);
            return Ok(());
        },
        Some("--preview-payroll") => return preview_payroll(&args[1..]),
        Some("--check-bulk-payroll") if matches!(args.len(), 3 | 6) => {
            let check = ingest_jobs::check_bulk_payroll(db::connect().await?, &args[1], &args[2], &args[3..]).await?;
            println!("{}", serde_json::to_string_pretty(&check)?);
            return Ok(());
        },
        Some("--migrate") if args.len() == 1 || args.get(1).map(String::as_str) == Some("--bootstrap-admin") && args.len() == 2 => {
            let bootstrap_hash = if args.len() == 2 {
                Some(auth::read_bootstrap_password()?)
            } else {
                None
            };
            let pool = db::connect().await?;
            sqlx::migrate!("./migrations").run(&pool).await?;
            println!("Database migrations complete");
            if let Some(hash) = bootstrap_hash {
                auth::bootstrap_admin(&pool, hash).await?;
                println!("Created username admin. Change its temporary password at first login.");
            }
            return Ok(());
        },
        Some(mode @ ("--provision-admin" | "--recover-admin")) if args.len() == 2 => {
            anyhow::ensure!(std::io::IsTerminal::is_terminal(&std::io::stdout()), "Run administrator provisioning from a private interactive console");
            println!("{}", auth::provision(db::connect().await?, mode, &args[1]).await?);
            return Ok(());
        },
        Some("--worker") if args.len() == 1 || (args.len() == 2 && args[1] == "--once") => {
            let config = ingest_jobs::Config::from_env(None)?;
            let pool = db::worker_connection().await?;
            let shutdown = shutdown::Shutdown::install()?;
            let worker = ingest_jobs::run_until(pool.clone(), config, args.len() == 2, shutdown.receiver());
            return shutdown.supervise(worker, None, pool).await;
        },
        Some("--dev") if args.len() == 1 => explicit_dev = true,
        None => {},
        _ => anyhow::bail!("usage: platform-web [--dev | --migrate [--bootstrap-admin] | --worker [--once] | --inspect-zip FILE | --check-bulk-payroll FROM TO [EMPLOYER_TYPE EMPLOYER_NUMBER ENVIRONMENT] | --preview-payroll FILE --competence YYYY-MM --matricula NUMBER [--additional-rate DECIMAL]]"),
    }

    let conf = get_configuration(None)?;
    let mut options = conf.leptos_options;
    let mode = ingest_jobs::StartupMode::detect(explicit_dev)?;
    let network = auth::Network::from_env(
        options.site_addr,
        options.reload_port,
        std::env::var_os("LEPTOS_WATCH").is_some(),
        mode.is_development(),
    )?;
    let tls = network.tls_config().await?;
    let addr = network.addr;
    let shutdown = shutdown::Shutdown::install()?;
    db::install(db::connect_lazy()?)?;
    let ingestion = match ingest_jobs::Config::load(Some(options.site_root.as_ref()), mode) {
        Ok(config) => Some(config),
        Err(error) => {
            eprintln!("eSocial import initialization failed: {error:#}");
            None
        }
    };
    let pool = db::pool()?.clone();
    let routes = generate_route_list(App);
    let access = auth::Service::from_network(pool.clone(), &network)?;
    let mut app = Router::new();
    if let Some(reload_addr) = network.reload_addr {
        options.reload_external_port = Some(u32::from(network.external_port));
        app = app.merge(auth::reload_route(reload_addr, shutdown.receiver()));
    }
    let app = app
        .merge(auth::routes(access.clone()))
        .merge(ingest_jobs::routes(pool.clone(), ingestion.clone()))
        .merge(platform_web::pending_http::routes(db::pool()?.clone()))
        .merge(platform_web::rubric_http::routes(db::pool()?.clone()))
        .merge(platform_web::absence_http::routes(pool.clone()))
        .merge(platform_web::payroll_averages_http::routes(pool.clone()))
        .merge(platform_web::payroll_workspace::routes(pool.clone()))
        .merge(platform_web::consultation_http::routes(db::pool()?.clone()))
        .merge(esocial_http::routes(esocial_http::ImportConfig::from_env()?))
        .merge(platform_web::registry_http::routes(
            db::pool()?.clone(),
            platform_web::registry_http::directory_setting()?,
        ))
        .route("/health/live", get(|| async { StatusCode::OK }))
        .leptos_routes(&options, routes, {
            if let Some(parts) = use_context::<axum::http::request::Parts>() {
                if let Some(principal) = parts.extensions.get::<auth::Principal>() {
                    provide_context(principal.clone());
                }
            }
            let options = options.clone();
            move || shell(options.clone())
        })
        .fallback(leptos_axum::file_and_error_handler(shell))
        .layer(axum::Extension(auth::AdminRuntime::new(
            ingestion.clone(),
            network.mode,
        )))
        .layer(middleware::from_fn_with_state(access, auth::protect))
        .with_state(options);
    let web_stop = shutdown.receiver();
    let drain_limit = shutdown.limit();
    let web = async {
        if let Some(tls) = tls {
            let listener =
                std::net::TcpListener::bind(addr).context("Cannot bind HTTPS listener")?;
            listener.set_nonblocking(true)?;
            println!("Bootstrap listening on https://{addr}");
            let handle = axum_server::Handle::new();
            let server = axum_server::tls_rustls::from_tcp_rustls(listener, tls)?
                .handle(handle.clone())
                .serve(app.into_make_service_with_connect_info::<SocketAddr>());
            tokio::pin!(server);
            tokio::select! {
                result = &mut server => result?,
                _ = shutdown::requested(web_stop) => {
                    handle.graceful_shutdown(Some(drain_limit));
                    server.await?;
                }
            }
        } else {
            if network.mode == auth::TransportMode::Http {
                eprintln!("WARNING: Direct HTTP sends credentials and session traffic without encryption. Use only on an isolated development or test network.");
            }
            let listener = tokio::net::TcpListener::bind(addr).await?;
            println!("Bootstrap listening on http://{addr}");
            axum::serve(
                listener,
                app.into_make_service_with_connect_info::<SocketAddr>(),
            )
            .with_graceful_shutdown(shutdown::requested(web_stop))
            .await?;
        }
        Ok::<(), anyhow::Error>(())
    };
    let processor = if let (true, Some(ingestion)) = (mode.run_worker, ingestion) {
        let stop = shutdown.receiver();
        Some(tokio::spawn(async move {
            let connected = tokio::select! {
                _ = shutdown::requested(stop.clone()) => return,
                connected = db::optional_worker_connection() => connected,
            };
            match connected {
                Ok(Some(pool)) => {
                    println!("Starting eSocial import processor with the development web server");
                    let result = ingest_jobs::run_until(pool.clone(), ingestion, false, stop).await;
                    pool.close().await;
                    if let Err(error) = result {
                        eprintln!("The development import processor failed: {error:#}");
                    }
                }
                Ok(None) => {
                    println!("eSocial import processor is unavailable: configure a dedicated worker database login to enable background processing.");
                }
                Err(error) => eprintln!("eSocial import processor unavailable: {error}"),
            }
        }))
    } else {
        None
    };
    shutdown.supervise(web, processor, pool).await
}

#[cfg(feature = "ssr")]
fn preview_payroll(args: &[String]) -> anyhow::Result<()> {
    use anyhow::{bail, ensure, Context};
    use module_esocial::payroll::{parse_rate, preview, REFERENCE_PROFILE};
    use std::path::Path;

    const USAGE: &str = "usage: platform-web --preview-payroll FILE --competence YYYY-MM --matricula NUMBER [--additional-rate DECIMAL]";
    let (archive, flags) = args.split_first().context(USAGE)?;
    let mut options = flags.chunks_exact(2);
    let (mut competence, mut matricula, mut rate) = (None, None, None);
    for pair in &mut options {
        let target = match pair[0].as_str() {
            "--competence" => &mut competence,
            "--matricula" => &mut matricula,
            "--additional-rate" => &mut rate,
            _ => bail!("{USAGE}"),
        };
        ensure!(target.replace(pair[1].as_str()).is_none(), "{USAGE}");
    }
    ensure!(options.remainder().is_empty(), "{USAGE}");

    let result = preview(
        Path::new(archive),
        competence.context(USAGE)?,
        matricula.context(USAGE)?,
        REFERENCE_PROFILE,
        parse_rate(rate)?,
    )?;
    println!("{}", serde_json::to_string_pretty(&result)?);
    Ok(())
}

#[cfg(not(feature = "ssr"))]
fn main() {}
