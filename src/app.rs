use leptos::prelude::*;
use leptos_meta::{provide_meta_context, MetaTags, Stylesheet, Title};
use leptos_router::{
    components::{Outlet, ParentRoute, Route, Router, Routes, A},
    hooks::use_location,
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
        <Stylesheet id="leptos" href="/pkg/platform-web.css"/>
        <Title text="Plataforma Integrada"/>
        <Router>
            <Routes fallback=|| "Página não encontrada.">
                <ParentRoute path=StaticSegment("") view=PlatformLayout>
                    <Route path=StaticSegment("") view=Dashboard/>
                    <Route path=path!("/esocial/importar") view=crate::ingest_page::ImportJobsPage/>
                    <Route path=path!("/esocial/previa") view=crate::esocial::ImportPage/>
                    <Route path=path!("/esocial/importacoes") view=crate::ingest_page::ImportHistoryPage/>
                    <Route path=path!("/esocial/pendencias") view=crate::pending_page::PendingPage/>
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
    let admin_access = Resource::new(|| (), |_| admin_console_access());
    let esocial_area = move || pathname.with(|path| path.starts_with("/esocial/"));
    let worker_area = move || pathname.with(|path| path.starts_with("/departamento-pessoal/"));
    view! {
        <div class="layout">
            <aside class="main-sidebar">
                <div class="brand"><span class="brand-mark" aria-hidden="true">"PI"</span><div>"Plataforma"<small>"Integrada"</small></div></div>
                <nav class="primary-nav" aria-label="Navegação principal">
                    <A href="/" exact=true attr:class="nav payroll-link">"Visão geral"</A>
                    <A href="/empresas" attr:class="nav payroll-link">"Empresas"</A>
                    <div class="nav-label">"Departamento Pessoal"</div>
                    <A href="/departamento-pessoal/trabalhadores" attr:class=move || {
                        if worker_area() { "nav payroll-link active" } else { "nav payroll-link" }
                    }>"Trabalhadores"</A>
                    <A href="/esocial/importar" attr:class=move || {
                        if esocial_area() { "nav payroll-link active" } else { "nav payroll-link" }
                    }>"eSocial"</A>
                    <Suspense fallback=|| ()>
                        {move || matches!(admin_access.get(), Some(Ok(true))).then(|| view! {
                            <a href="/administracao" class="nav" rel="external">"Administração"</a>
                        })}
                    </Suspense>
                </nav>
                <div class="version">"Versão " {platform_core::VERSION}</div>
            </aside>
            <main>
                <header class="platform-bar">
                    <span class="platform-context">{move || if pathname.with(|path| path == "/esocial/rubricas") {
                        "Departamento Pessoal / eSocial / Configurações"
                    } else if esocial_area() {
                        "Departamento Pessoal / eSocial"
                    } else if worker_area() {
                        "Departamento Pessoal / Trabalhadores"
                    } else {
                        pathname.with(|path| match path.as_str() {
                            "/empresas" => "Cadastro / Empresas",
                            _ => "Plataforma / Visão geral",
                        })
                    }}</span>
                    <span class="tag">"Ambiente de desenvolvimento"</span>
                    <nav class="platform-account" aria-label="Conta">
                        <Suspense fallback=|| ()>
                            {move || admin_access.get().map(|access| {
                                let (href, label) = if matches!(access, Ok(true)) {
                                    ("/administracao", "Administração")
                                } else {
                                    ("/conta/sessoes", "Minha conta")
                                };
                                view! { <a href=href rel="external">{label}</a> }
                            })}
                        </Suspense>
                        <a href="/ajuda" rel="external">"Ajuda"</a>
                    </nav>
                </header>
                <Show when=esocial_area>
                    <nav class="workspace-nav workspace-nav-esocial" aria-label="Área do eSocial">
                        <A href="/esocial/importar" exact=true attr:class="workspace-tab">"Importar"</A>
                        <A href="/esocial/importacoes" exact=true attr:class="workspace-tab">"Histórico"</A>
                        <A href="/esocial/horas-extras/consulta" exact=true attr:class="workspace-tab">"Consultar"</A>
                        <A href="/esocial/pendencias" exact=true attr:class="workspace-tab">"Pendências"</A>
                        <A href="/esocial/previa" exact=true attr:class="workspace-tab workspace-diagnostic">"Prévia de processamento"</A>
                    </nav>
                </Show>
                <Show when=worker_area>
                    <nav class="workspace-nav" aria-label="Área de trabalhadores">
                        <A href="/departamento-pessoal/trabalhadores" exact=true attr:class="workspace-tab">"Trabalhadores e vínculos"</A>
                        <A href="/departamento-pessoal/importar-trabalhadores" exact=true attr:class="workspace-tab">"Importar relação de trabalhadores"</A>
                    </nav>
                </Show>
                <Outlet/>
            </main>
        </div>
    }
}

#[component]
fn Dashboard() -> impl IntoView {
    let refresh = RwSignal::new(0u32);
    let status = Resource::new(move || refresh.get(), |_| platform_status());
    view! {
        <section class="content">
            <h1>"Visão geral"</h1>
            <p class="lead">"Consulte os cadastros, as importações e os resultados do escritório."</p>
            <section aria-labelledby="dashboard-operation">
                <div class="section-head">
                    <h2 id="dashboard-operation">"Situação da plataforma"</h2>
                    <button type="button" class="registry-secondary" on:click=move |_| refresh.update(|n| *n = n.wrapping_add(1))>"Atualizar"</button>
                </div>
                <Suspense fallback=move || view! { <p class="payroll-progress" role="status">"Consultando PostgreSQL…"</p> }>
                    {move || status.get().map(|result| match result {
                        Ok(status) => view! {
                            <div class="metrics">
                                <article><small>"PostgreSQL"</small><strong class="online">"Conectado"</strong></article>
                                <article><small>"Empresas cadastradas"</small><strong>{status.status.companies}</strong></article>
                                <article><small>"Tarefas em fila"</small><strong>{status.status.queued}</strong></article>
                                <article><small>"Tarefas concluídas"</small><strong>{status.status.completed}</strong></article>
                            </div>
                        }.into_any(),
                        Err(_) => view! { <p class="payroll-error" role="status">"Não foi possível consultar o banco de dados."</p> }.into_any(),
                    })}
                </Suspense>
            </section>
            <section class="dashboard-module" aria-labelledby="dashboard-department">
                <h2 id="dashboard-department">"Departamento Pessoal"</h2>
                <div class="payroll-actions">
                    <A href="/esocial/importar" attr:class="primary payroll-link">"Importar eventos eSocial"</A>
                    <A href="/departamento-pessoal/trabalhadores">"Consultar trabalhadores e vínculos"</A>
                </div>
            </section>
        </section>
    }
}
