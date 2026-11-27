#![cfg(feature = "ssr")]

use axum::{
    body::{to_bytes, Body},
    http::{header, Request, StatusCode},
    Router,
};
use leptos::prelude::LeptosOptions;
use leptos_axum::{generate_route_list, LeptosRoutes};
use module_esocial::model::PayrollPreview;
use platform_web::{
    app::{shell, App},
    esocial_http::{routes, ImportConfig},
};
use serde_json::{json, Value};
use std::{path::Path, process::Command};
use tower::ServiceExt;

#[allow(dead_code)]
#[path = "support/remuneration.rs"]
mod synthetic;

const XML: &[u8] = synthetic::REMUNERATION.as_bytes();
const PREVIEW: &str = "/api/esocial/preview";
const FILES: &str = "/api/esocial/files";
const REQUEST_HEADER: &str = "x-esocial-request";
const BOUNDARY: &str = "synthetic-esocial-test";

fn api(directory: Option<&Path>, limit: usize) -> Router {
    routes(ImportConfig::new(directory.map(Path::to_path_buf), limit, 2).unwrap())
}

fn get(uri: &str) -> Request<Body> {
    Request::builder()
        .uri(uri)
        .header(header::HOST, "localhost:8080")
        .header(REQUEST_HEADER, "1")
        .body(Body::empty())
        .unwrap()
}

fn multipart(fields: &[(&str, &str)], upload: Option<(&str, &[u8])>) -> Request<Body> {
    let mut body = Vec::new();
    for (field, value) in fields {
        body.extend_from_slice(
            format!(
            "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"{field}\"\r\n\r\n{value}\r\n"
        )
            .as_bytes(),
        );
    }
    if let Some((filename, contents)) = upload {
        body.extend_from_slice(format!(
            "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{filename}\"\r\nContent-Type: application/octet-stream\r\n\r\n"
        ).as_bytes());
        body.extend_from_slice(contents);
        body.extend_from_slice(b"\r\n");
    }
    body.extend_from_slice(format!("--{BOUNDARY}--\r\n").as_bytes());
    Request::builder()
        .method("POST")
        .uri(PREVIEW)
        .header(header::HOST, "localhost:8080")
        .header(REQUEST_HEADER, "1")
        .header(
            header::CONTENT_TYPE,
            format!("multipart/form-data; boundary={BOUNDARY}"),
        )
        .header(header::CONTENT_LENGTH, body.len())
        .body(Body::from(body))
        .unwrap()
}

const SELECTION: &[(&str, &str)] = &[
    ("competence", "2026-01"),
    ("matricula", "9001"),
    ("additional_percentage", "4,5"),
];

async fn response(router: &Router, request: Request<Body>) -> (StatusCode, Value) {
    let response = router.clone().oneshot(request).await.unwrap();
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap())
}

async fn preview_local(router: &Router, id: &str) -> (StatusCode, Value) {
    let mut fields = SELECTION.to_vec();
    fields.push(("local_file", id));
    response(router, multipart(&fields, None)).await
}

fn cli(file: &Path) -> Value {
    let output = Command::new(env!("CARGO_BIN_EXE_platform-web"))
        .args(["--preview-payroll"])
        .arg(file)
        .args(["--competence", "2026-01", "--matricula", "9001"])
        .env(
            "DATABASE_URL",
            "an-invalid-url-that-cannot-initialize-postgresql",
        )
        .output()
        .unwrap();
    assert!(output.status.success());
    assert!(output.stderr.is_empty());
    serde_json::from_slice(&output.stdout).unwrap()
}

#[tokio::test]
async fn accepts_zip_and_xml_with_identical_cli_upload_and_local_results_without_a_database() {
    let directory = tempfile::tempdir().unwrap();
    let xml = directory.path().join("monthly.XML");
    let zip = directory.path().join("monthly.zip");
    let archive = synthetic::remuneration_zip();
    std::fs::write(&xml, XML).unwrap();
    std::fs::write(&zip, &archive).unwrap();
    let router = api(Some(directory.path()), 32_768);
    let (status, files) = response(&router, get(FILES)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(files["enabled"], true);
    assert_eq!(files["files"].as_array().unwrap().len(), 2);

    let expected = cli(&zip);
    assert_eq!(expected, cli(&xml));
    assert_eq!(expected["totals"]["hours"], "0.30");
    assert_eq!(expected["totals"]["value"], "1.11");
    assert_eq!(expected["totals"]["additional_value"], "0.04995");
    assert_eq!(expected["matricula"], "9001");
    assert!(serde_json::from_value::<PayrollPreview>(expected.clone()).is_ok());
    assert!(!expected.to_string().contains("00000000000"));

    for (label, bytes) in [("monthly.XML", XML), ("monthly.zip", archive.as_slice())] {
        // Actual contents determine the format even with a misleading upload filename.
        let (status, upload) = response(
            &router,
            multipart(SELECTION, Some(("misleading.dat", bytes))),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{upload}");
        assert_eq!(upload, expected);
        let id = files["files"]
            .as_array()
            .unwrap()
            .iter()
            .find(|file| file["name"] == label)
            .unwrap()["id"]
            .as_str()
            .unwrap();
        let (status, local) = preview_local(&router, id).await;
        assert_eq!(status, StatusCode::OK, "{local}");
        assert_eq!(local, expected);
    }
    assert_eq!(std::fs::read(xml).unwrap(), XML);
    assert_eq!(std::fs::read(zip).unwrap(), archive);
}

#[tokio::test]
async fn enforces_upload_file_and_http_body_limits() {
    let router = api(None, 32);
    for size in [33, 20_000] {
        let (status, error) = response(
            &router,
            multipart(SELECTION, Some(("monthly.xml", &vec![b'x'; size]))),
        )
        .await;
        assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE, "{error}");
        assert_eq!(error["code"], "upload_limit");
    }
}

#[tokio::test]
async fn reports_distinct_input_errors_without_echoing_xml() {
    let router = api(None, 32_768);
    let invalid_quantity = String::from_utf8(XML.to_vec()).unwrap().replacen(
        "<pay:qtdRubr>0.10",
        "<pay:qtdRubr>SECRET_MARKER",
        1,
    );
    let cases: &[(&[u8], &[(&str, &str)], &str)] = &[
        (b"arbitrary content", SELECTION, "unsupported_format"),
        (b"PK\x03\x04", SELECTION, "invalid_archive"),
        (b"<eSocial>SECRET_MARKER", SELECTION, "invalid_xml"),
        (b"<invoice/>", SELECTION, "invalid_xml"),
        (
            XML,
            &[("competence", "2026-01"), ("matricula", "UNKNOWN")],
            "missing_employee",
        ),
        (
            XML,
            &[("competence", "2026-02"), ("matricula", "9001")],
            "missing_competence",
        ),
        (XML, &[("matricula", "9001")], "missing_competence"),
        (
            invalid_quantity.as_bytes(),
            SELECTION,
            "invalid_remuneration",
        ),
    ];
    for &(bytes, fields, code) in cases {
        let (status, error) = response(&router, multipart(fields, Some(("test.xml", bytes)))).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{error}");
        assert_eq!(error["code"], code);
        assert!(!error.to_string().contains("SECRET_MARKER"));
    }
    let invalid = Request::builder()
        .method("POST")
        .uri(PREVIEW)
        .header(header::HOST, "localhost")
        .header(REQUEST_HEADER, "1")
        .body(Body::from("not multipart"))
        .unwrap();
    let (status, error) = response(&router, invalid).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(error["code"], "invalid_request");
}

#[tokio::test]
async fn rejects_traversal_symlinks_and_unlisted_file_types() {
    let directory = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let outside_file = outside.path().join("outside.xml");
    let allowed_file = directory.path().join("monthly.xml");
    std::fs::write(&outside_file, XML).unwrap();
    std::fs::write(&allowed_file, XML).unwrap();
    std::fs::write(directory.path().join("ineligible.txt"), XML).unwrap();
    std::fs::write(directory.path().join("employee-000.000.000-00.xml"), XML).unwrap();
    std::fs::create_dir(directory.path().join("folder.zip")).unwrap();
    std::os::unix::fs::symlink(&outside_file, directory.path().join("linked.xml")).unwrap();

    let router = api(Some(directory.path()), 32_768);
    let (_, files) = response(&router, get(FILES)).await;
    let entries = files["files"].as_array().unwrap();
    assert_eq!(entries.len(), 2);
    assert!(!files.to_string().contains("000.000.000-00"));
    let id = entries
        .iter()
        .find(|file| file["name"] == "monthly.xml")
        .unwrap()["id"]
        .as_str()
        .unwrap();
    for denied in [
        "../outside.xml",
        "..\\outside.xml",
        "/etc/passwd",
        "linked.xml",
        "ineligible.txt",
    ] {
        let (status, error) = preview_local(&router, denied).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(error["code"], "local_file_unavailable");
        assert!(!error.to_string().contains(denied));
    }
    std::fs::remove_file(&allowed_file).unwrap();
    std::os::unix::fs::symlink(&outside_file, &allowed_file).unwrap();
    let (status, error) = preview_local(&router, id).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(error["code"], "local_file_unavailable");
}

#[tokio::test]
async fn missing_directory_disables_local_source_only() {
    let router = api(None, 32_768);
    let (status, files) = response(&router, get(FILES)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(files, json!({"enabled":false,"files":[]}));
    let (status, problem) = preview_local(&router, "unknown").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(problem["code"], "local_disabled");
    let (status, _) = response(&router, multipart(SELECTION, Some(("monthly.xml", XML)))).await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn browser_api_accepts_only_local_same_origin_requests() {
    let router = api(None, 32_768);
    let mut wrong_host = get(FILES);
    wrong_host
        .headers_mut()
        .insert(header::HOST, "office.example.test".parse().unwrap());
    let mut cross_site = get(FILES);
    cross_site
        .headers_mut()
        .insert("sec-fetch-site", "cross-site".parse().unwrap());
    let mut no_marker = get(FILES);
    no_marker.headers_mut().remove(REQUEST_HEADER);
    for request in [wrong_host, cross_site, no_marker] {
        let (status, error) = response(&router, request).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        assert_eq!(error["code"], "request_origin");
    }
}

#[tokio::test]
async fn renders_import_page_in_the_existing_platform_layout() {
    let options = LeptosOptions::builder().output_name("platform-web").build();
    let app = Router::new()
        .leptos_routes(&options, generate_route_list(App), {
            let options = options.clone();
            move || shell(options.clone())
        })
        .with_state(options);
    let response = app.clone().oneshot(get("/esocial/previa")).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let html = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
    let html = std::str::from_utf8(&html).unwrap();
    for text in [
        "pt-BR",
        "Plataforma",
        "Área do eSocial",
        "Prévia de processamento do eSocial",
        "Processar arquivo",
        "Meu computador",
        "Pasta do servidor",
        "Matrícula",
        "Competência",
        "additional_percentage",
        "multipart/form-data",
    ] {
        assert!(html.contains(text), "missing {text}");
    }

    let sidebar = html
        .split_once("<aside>")
        .unwrap()
        .1
        .split_once("</aside>")
        .unwrap()
        .0;
    for label in ["Visão geral", "Empresas", "Trabalhadores", "eSocial"] {
        assert!(sidebar.contains(label), "missing {label} from the sidebar");
    }
    for operation in [
        "/esocial/importacoes",
        "/esocial/horas-extras/consulta",
        "/esocial/pendencias",
        "/esocial/previa",
        "/departamento-pessoal/importar-trabalhadores",
    ] {
        assert!(
            !sidebar.contains(operation),
            "{operation} is in the main sidebar"
        );
    }
    for route in [
        "/esocial/importar",
        "/esocial/importacoes",
        "/esocial/pendencias",
        "/esocial/horas-extras/consulta",
    ] {
        let response = app.clone().oneshot(get(route)).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK, "{route}");
        let html = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
        let html = std::str::from_utf8(&html).unwrap();
        let tabs = html
            .split_once("Área do eSocial")
            .unwrap()
            .1
            .split_once("</nav>")
            .unwrap()
            .0;
        for label in ["Importar", "Histórico", "Consultar", "Pendências"] {
            assert!(tabs.contains(label), "missing {label} on {route}");
        }
    }
    let response = app
        .oneshot(get("/departamento-pessoal/trabalhadores"))
        .await
        .unwrap();
    let html = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
    let html = std::str::from_utf8(&html).unwrap();
    let tabs = html
        .split_once("Área de trabalhadores")
        .unwrap()
        .1
        .split_once("</nav>")
        .unwrap()
        .0;
    assert!(tabs.contains("Importar relação de trabalhadores"));
}
