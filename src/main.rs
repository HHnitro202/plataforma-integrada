#[cfg(feature = "ssr")]
#[tokio::main]
async fn main() -> anyhow::Result<()> {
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
        Some("--migrate") if args.len() == 1 => {
            let pool = db::connect().await?;
            sqlx::migrate!("./migrations").run(&pool).await?;
            println!("Database migrations complete");
            return Ok(());
        },
        Some(mode @ ("--provision-admin" | "--recover-admin")) if args.len() == 2 => {
            anyhow::ensure!(std::io::IsTerminal::is_terminal(&std::io::stdout()), "Run administrator provisioning from a private interactive console");
            println!("{}", auth::provision(db::connect().await?, mode, &args[1]).await?);
            return Ok(());
        },
        Some("--worker") if args.len() == 1 || (args.len() == 2 && args[1] == "--once") => {
            let config = ingest_jobs::Config::from_env(None)?;
            return ingest_jobs::run(db::worker_connection().await?, config, args.len() == 2).await;
        },
        Some("--dev") if args.len() == 1 => explicit_dev = true,
        None => {},
        _ => anyhow::bail!("usage: platform-web [--dev | --migrate | --worker [--once] | --inspect-zip FILE | --check-bulk-payroll FROM TO [EMPLOYER_TYPE EMPLOYER_NUMBER ENVIRONMENT] | --preview-payroll FILE --competence YYYY-MM --matricula NUMBER [--additional-rate DECIMAL]]"),
    }

    let conf = get_configuration(None)?;
    let options = conf.leptos_options;
    let addr = options.site_addr;
    let mode = ingest_jobs::StartupMode::detect(explicit_dev)?;
    let development_wildcard = mode.run_worker && addr.is_ipv4() && addr.ip().is_unspecified();
    if !addr.ip().is_loopback() && !development_wildcard {
        anyhow::bail!("Bind to loopback or use 0.0.0.0 with the development server");
    }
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
    let access = auth::Service::from_env(pool.clone())?;
    let app = Router::new()
        .merge(auth::routes(access.clone()))
        .merge(ingest_jobs::routes(pool.clone(), ingestion.clone()))
        .merge(platform_web::pending_http::routes(db::pool()?.clone()))
        .merge(platform_web::rubric_http::routes(db::pool()?.clone()))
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
        .layer(middleware::from_fn_with_state(access, auth::protect))
        .layer(middleware::from_fn(require_loopback_for_app))
        .with_state(options);
    let listener = tokio::net::TcpListener::bind(addr).await?;
    println!("Bootstrap listening on http://{addr}");
    let web = axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    );
    if let (true, Some(ingestion)) = (mode.run_worker, ingestion) {
        let worker_pool = db::worker_connection().await?;
        println!("Starting eSocial import processor with the development web server");
        tokio::select! {
            result = web => result?,
            result = ingest_jobs::run(worker_pool, ingestion, false) => result?,
        }
    } else {
        web.await?;
    }
    Ok(())
}

#[cfg(feature = "ssr")]
async fn require_loopback_for_app(
    axum::extract::ConnectInfo(peer): axum::extract::ConnectInfo<std::net::SocketAddr>,
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    use axum::{
        http::{Method, StatusCode},
        response::IntoResponse,
    };

    let health_probe = request.uri().path() == "/health/live"
        && matches!(*request.method(), Method::GET | Method::HEAD);
    if peer.ip().is_loopback() || health_probe {
        next.run(request).await
    } else {
        (
            StatusCode::FORBIDDEN,
            "Acesso à plataforma restrito a conexões locais e ao túnel SSH.",
        )
            .into_response()
    }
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
