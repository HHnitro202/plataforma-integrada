use crate::app_shell::{AppFrame, Screen, ShellSession, STYLESHEET};
use crate::working_company::WorkingCompany;
use leptos::prelude::*;
use leptos_meta::{provide_meta_context, MetaTags, Stylesheet, Title};
use leptos_router::{
    components::{Outlet, ParentRoute, Route, Router, Routes},
    hooks::{use_location, use_query_map},
    path, StaticSegment,
};

#[derive(Clone, serde::Deserialize, serde::Serialize)]
pub struct DashboardStatus {
    #[serde(flatten)]
    status: platform_core::PlatformStatus,
    can_open_admin_console: bool,
}

#[server(endpoint = "platform-status")]
pub async fn platform_status() -> Result<DashboardStatus, ServerFnError> {
    let who = use_context::<axum::http::request::Parts>()
        .and_then(|parts| parts.extensions.get::<crate::auth::Principal>().cloned())
        .ok_or_else(|| ServerFnError::new("Sessão encerrada"))?;
    let unavailable = |_| ServerFnError::new("Banco de dados indisponível");
    let db = crate::db::pool().map_err(unavailable)?;
    let status = who
        .dashboard(db)
        .await
        .map_err(|_| ServerFnError::new("Banco de dados indisponível"))?;
    let can_open_admin_console = who
        .can_open_admin_console(db)
        .await
        .map_err(|_| ServerFnError::new("Banco de dados indisponível"))?;
    Ok(DashboardStatus {
        status,
        can_open_admin_console,
    })
}

#[server(endpoint = "admin-console-access")]
pub async fn admin_console_access() -> Result<bool, ServerFnError> {
    let who = use_context::<axum::http::request::Parts>()
        .and_then(|parts| parts.extensions.get::<crate::auth::Principal>().cloned())
        .ok_or_else(|| ServerFnError::new("Sessão encerrada"))?;
    let db = crate::db::pool().map_err(|_| ServerFnError::new("Banco de dados indisponível"))?;
    who.can_open_admin_console(db)
        .await
        .map_err(|_| ServerFnError::new("Banco de dados indisponível"))
}

pub fn shell(options: LeptosOptions) -> impl IntoView {
    view! {
        <!DOCTYPE html>
        <html lang="pt-BR">
            <head>
                <meta charset="utf-8"/>
                <meta name="viewport" content="width=device-width, initial-scale=1"/>
                <AutoReload options=options.clone()/>
                <HydrationScripts options/>
                <MetaTags/>
            </head>
            <body><App/></body>
        </html>
    }
}

#[component]
pub fn App() -> impl IntoView {
    provide_meta_context();
    view! {
        <Stylesheet id="leptos" href=STYLESHEET/>
        <Title text="Plataforma Integrada"/>
        <Router>
            <Routes fallback=|| "Página não encontrada.">
                <ParentRoute path=StaticSegment("") view=PlatformLayout>
                    <Route path=StaticSegment("") view=Dashboard/>
                    <Route path=path!("/esocial/importar") view=crate::ingest_page::ImportJobsPage/>
                    <Route path=path!("/esocial/previa") view=crate::esocial::ImportPage/>
                    <Route path=path!("/esocial/importacoes") view=crate::ingest_page::ImportHistoryPage/>
                    <Route path=path!("/esocial/pendencias") view=crate::pending_page::PendingPage/>
                    <Route path=path!("/esocial/medias") view=crate::consultation_page::ConsultationPage/>
                    <Route path=path!("/esocial/horas-extras/consulta") view=crate::consultation_page::ConsultationPage/>
                    <Route path=path!("/esocial/rubricas") view=crate::rubric_page::RubricPage/>
                    <Route path=path!("/empresas") view=crate::registry::Companies/>
                    <Route path=path!("/departamento-pessoal/trabalhadores") view=crate::registry::Workers/>
                    <Route path=path!("/departamento-pessoal/importar-trabalhadores") view=crate::registry::RegistryImport/>
                </ParentRoute>
            </Routes>
        </Router>
    }
}

#[component]
fn PlatformLayout() -> impl IntoView {
    let pathname = use_location().pathname;
    #[cfg(feature = "ssr")]
    let shell_session = use_context::<axum::http::request::Parts>()
        .and_then(|parts| parts.extensions.get::<ShellSession>().cloned());
    #[cfg(all(not(feature = "ssr"), feature = "hydrate", target_arch = "wasm32"))]
    let shell_session = ShellSession::from_document();
    #[cfg(not(any(feature = "ssr", all(feature = "hydrate", target_arch = "wasm32"))))]
    let shell_session: Option<ShellSession> = None;

    let shell_session = shell_session.unwrap_or_default();
    let session = Signal::derive(move || shell_session.clone());
    provide_context(session);
    let screen = Signal::derive(move || pathname.with(|path| Screen::from_path(path)));

    let query = use_query_map();
    let requested = Signal::derive(move || {
        query.with(|query| query.get("empresa").and_then(|value| value.parse().ok()))
    });
    let context = WorkingCompany::new(
        Signal::derive(move || screen.get().and_then(Screen::company_area)),
        requested,
    );
    provide_context(context);
    view! {
        <AppFrame screen session context>
            <Outlet/>
        </AppFrame>
    }
}

#[component]
fn Dashboard() -> impl IntoView {
    let session = expect_context::<Signal<ShellSession>>();
    let refresh = RwSignal::new(0u32);
    let status = Resource::new(move || refresh.get(), |_| platform_status());
    view! {
        <section class="content">
            <h1>"Visão geral"</h1>
            <section aria-labelledby="dashboard-operation">
                <div class="section-head">
                    <h2 id="dashboard-operation">"Situação da plataforma"</h2>
                    <button type="button" class="registry-secondary" on:click=move |_| refresh.update(|n| *n = n.wrapping_add(1))>"Atualizar"</button>
                </div>
                <Suspense fallback=move || view! { <p class="payroll-progress" role="status">"Consultando a situação da plataforma…"</p> }>
                    {move || status.get().map(|result| match result {
                        Ok(status) => view! {
                            <div class="metrics">
                                <article><small>"Banco de dados"</small><strong class="online">"Conectado"</strong></article>
                                <article><small>"Empresas cadastradas"</small><strong>{status.status.companies}</strong></article>
                                <article><small>"Tarefas em fila"</small><strong>{status.status.queued}</strong></article>
                                <article><small>"Tarefas concluídas"</small><strong>{status.status.completed}</strong></article>
                            </div>
                        }.into_any(),
                        Err(_) => view! { <p class="payroll-error" role="status">"Não foi possível consultar o banco de dados."</p> }.into_any(),
                    })}
                </Suspense>
            </section>
            {move || {
                let session = session.get();
                let links = [
                    (Screen::Companies, "Cadastro", "Empresas", "Consulte inscrições e estabelecimentos."),
                    (Screen::Workers, "Departamento Pessoal", "Trabalhadores", "Consulte pessoas e vínculos."),
                    (Screen::Consultation, "eSocial", "Consulta", "Consulte horas extras ou confira competências por vínculo."),
                    (Screen::History, "eSocial", "Histórico de importações", "Acompanhe os resultados dos envios."),
                    (Screen::Import, "eSocial", "Importar eventos", "Envie arquivos de eventos em manutenção."),
                    (Screen::RegistryImport, "Departamento Pessoal", "Importar relação", "Revise a relação de trabalhadores em XLSX."),
                ];
                let items = links.into_iter().filter(|(screen, ..)| session.allows(*screen)).map(
                    |(screen, area, title, detail)| view! {
                        <a class="dashboard-link payroll-card" href=screen.path() rel="external">
                            <small>{area}</small>
                            <strong>{title}</strong>
                            <span>{detail}</span>
                        </a>
                    }
                ).collect_view();
                (!items.is_empty()).then(|| view! {
                    <section class="dashboard-module" aria-labelledby="dashboard-department">
                        <h2 id="dashboard-department">"Acesso rápido"</h2>
                        <div class="dashboard-links">{items}</div>
                    </section>
                })
            }}
        </section>
    }
}
