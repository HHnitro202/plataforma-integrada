#![cfg(feature = "ssr")]

use axum::{
    body::{to_bytes, Body},
    extract::ConnectInfo,
    http::{header, Method, Request, StatusCode},
    middleware,
    response::Response,
    Router,
};
use platform_web::auth;
use sqlx::{postgres::PgConnectOptions, PgPool};
use std::net::SocketAddr;
use tower::ServiceExt;

const PROOF: &str = "dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd";

fn request(method: Method, path: &str, cookie: &str, form: &str) -> Request<Body> {
    Request::builder()
        .method(method)
        .uri(path)
        .header(header::HOST, "localhost")
        .header(header::ORIGIN, "https://localhost")
        .header(header::COOKIE, cookie)
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .header("x-forwarded-proto", "https")
        .header("x-forwarded-for", "127.0.0.1")
        .header("x-platform-proxy-proof", PROOF)
        .extension(ConnectInfo(
            "127.0.0.1:50012".parse::<SocketAddr>().unwrap(),
        ))
        .body(Body::from(form.to_owned()))
        .unwrap()
}

fn cookies(response: &Response) -> String {
    response
        .headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .map(|cookie| cookie.to_str().unwrap().split(';').next().unwrap())
        .collect::<Vec<_>>()
        .join("; ")
}

#[tokio::test]
#[ignore = "requires an empty identity_bootstrap_test database with the three platform roles"]
async fn administrator_must_rotate_before_using_the_platform() {
    use std::{
        io::Write,
        process::{Command, Stdio},
    };
    let owner_url = std::env::var("AUTH_BOOTSTRAP_TEST_OWNER").unwrap();
    let runtime_url = std::env::var("AUTH_BOOTSTRAP_TEST_RUNTIME").unwrap();
    for url in [&owner_url, &runtime_url] {
        let options: PgConnectOptions = url.parse().unwrap();
        assert_eq!(options.get_database(), Some("identity_bootstrap_test"));
    }
    const TEMP: &str = "Fictional9";
    const FINAL: &str = "Fictional-long-password";
    let bootstrap = || {
        let mut command = Command::new(env!("CARGO_BIN_EXE_platform-web"));
        let mut child = command
            .env("DATABASE_URL", &owner_url)
            .args(["--migrate", "--bootstrap-admin"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        writeln!(child.stdin.take().unwrap(), "{TEMP}").unwrap();
        child.wait_with_output().unwrap()
    };
    let result = bootstrap();
    assert!(
        result.status.success(),
        "bootstrap migration should succeed"
    );
    assert!(!result
        .stdout
        .windows(TEMP.len())
        .any(|part| part == TEMP.as_bytes()));
    assert!(!bootstrap().status.success());
    let owner = PgPool::connect(&owner_url).await.unwrap();
    let runtime = PgPool::connect(&runtime_url).await.unwrap();
    let service = auth::Service::new(
        runtime,
        "https://localhost".into(),
        Some(("127.0.0.1".parse().unwrap(), PROOF.into())),
        3600,
        43200,
    )
    .unwrap();
    let app = Router::new()
        .merge(auth::routes(service.clone()))
        .layer(middleware::from_fn_with_state(service, auth::protect));

    let entry = app
        .clone()
        .oneshot(request(Method::GET, "/entrar", "", ""))
        .await
        .unwrap();
    let cookie = cookies(&entry);
    let csrf = cookie.split_once('=').unwrap().1;
    let login = app
        .clone()
        .oneshot(request(
            Method::POST,
            "/entrar",
            &cookie,
            &format!("login=admin&password={TEMP}&csrf={csrf}"),
        ))
        .await
        .unwrap();
    assert_eq!(
        login.headers().get(header::LOCATION).unwrap(),
        "/conta/senha"
    );
    let temporary = cookies(&login);
    let admin = app
        .clone()
        .oneshot(request(
            Method::GET,
            "/administracao/usuarios",
            &temporary,
            "",
        ))
        .await
        .unwrap();
    assert_eq!(
        admin.headers().get(header::LOCATION).unwrap(),
        "/conta/senha"
    );
    let api = app
        .clone()
        .oneshot(request(
            Method::GET,
            "/api/esocial/consulta/empresas",
            &temporary,
            "",
        ))
        .await
        .unwrap();
    assert_eq!(api.status(), StatusCode::FORBIDDEN);
    let csrf = temporary
        .split("; ")
        .find_map(|cookie| cookie.strip_prefix("__Host-platform-csrf="))
        .unwrap();
    let change = app
        .clone()
        .oneshot(request(
            Method::POST,
            "/conta/senha",
            &temporary,
            &format!("current={TEMP}&password={FINAL}&csrf={csrf}"),
        ))
        .await
        .unwrap();
    assert_eq!(change.status(), StatusCode::SEE_OTHER);
    let renewed = cookies(&change);
    let admin = app
        .clone()
        .oneshot(request(
            Method::GET,
            "/administracao/usuarios",
            &renewed,
            "",
        ))
        .await
        .unwrap();
    assert_eq!(admin.status(), StatusCode::OK);
    assert!(to_bytes(admin.into_body(), 64 * 1024)
        .await
        .unwrap()
        .windows(b"Criar conta".len())
        .any(|part| part == b"Criar conta"));
    let csrf = renewed
        .split("; ")
        .find_map(|cookie| cookie.strip_prefix("__Host-platform-csrf="))
        .unwrap();
    let email = app
        .clone()
        .oneshot(request(
            Method::POST,
            "/administracao/usuarios",
            &renewed,
            &format!("action=create&login=worker%40example.test&csrf={csrf}"),
        ))
        .await
        .unwrap();
    assert_eq!(email.status(), StatusCode::BAD_REQUEST);
    let username = app
        .clone()
        .oneshot(request(
            Method::POST,
            "/administracao/usuarios",
            &renewed,
            &format!("action=create&login=fictional.worker&csrf={csrf}"),
        ))
        .await
        .unwrap();
    assert_eq!(username.status(), StatusCode::OK);
    let old = app
        .oneshot(request(
            Method::GET,
            "/administracao/usuarios",
            &temporary,
            "",
        ))
        .await
        .unwrap();
    assert_eq!(old.headers().get(header::LOCATION).unwrap(), "/entrar");
    let state: (bool, i64, i64) = sqlx::query_as(
        "SELECT must_change_password,credential_version,
           (SELECT count(*) FROM audit.events WHERE action='bootstrap_admin') FROM auth.users WHERE login='admin'",
    ).fetch_one(&owner).await.unwrap();
    assert_eq!(state, (false, 1, 1));
}
