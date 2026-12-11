use crate::working_company::{scoped_path, Area as CompanyArea, CompanyPicker, WorkingCompany};
use leptos::prelude::*;

pub(crate) const STYLESHEET: &str = "/pkg/platform-web.css";

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Screen {
    Home,
    Companies,
    Workers,
    RegistryImport,
    Consultation,
    PayrollAverages,
    History,
    Pending,
    Rubrics,
    Import,
    Preview,
    Administration,
    Users,
    Roles,
    CompanyAccess,
    PlatformSessions,
    Jobs,
    Health,
    Settings,
    Diagnostics,
    AdminHelp,
    Audit,
    Security,
    Password,
    Sessions,
    Help,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Area {
    Home,
    Registry,
    Workers,
    Esocial,
    Administration,
    Account,
    Help,
}

impl Screen {
    const ESOCIAL: &[Self] = &[
        Self::Consultation,
        Self::History,
        Self::Pending,
        Self::Rubrics,
        Self::Import,
        Self::Preview,
    ];
    const PEOPLE: &[Self] = &[
        Self::Users,
        Self::Roles,
        Self::CompanyAccess,
        Self::PlatformSessions,
    ];
    const OPERATIONS: &[Self] = &[
        Self::Jobs,
        Self::Health,
        Self::Settings,
        Self::Diagnostics,
        Self::AdminHelp,
    ];
    const OVERSIGHT: &[Self] = &[Self::Audit, Self::Security];
    const WORKERS: &[Self] = &[Self::Workers, Self::RegistryImport];

    pub(crate) fn path(self) -> &'static str {
        self.details().0
    }

    pub(crate) fn company_area(self) -> Option<CompanyArea> {
        match self {
            Self::Companies | Self::Workers => Some(CompanyArea::Registry),
            Self::Consultation | Self::PayrollAverages | Self::Rubrics => {
                Some(CompanyArea::Payroll)
            }
            Self::Pending => Some(CompanyArea::Pending),
            _ => None,
        }
    }

    fn company_path(self, context: Option<WorkingCompany>) -> String {
        scoped_path(
            self.path(),
            self.company_area()
                .and_then(|_| context.and_then(WorkingCompany::active)),
        )
    }

    fn label(self) -> &'static str {
        self.details().1
    }

    fn area(self) -> Area {
        self.details().2
    }

    fn details(self) -> (&'static str, &'static str, Area) {
        use Screen::*;
        match self {
            Home => ("/", "Visão geral", Area::Home),
            Companies => ("/empresas", "Empresas", Area::Registry),
            Workers => (
                "/departamento-pessoal/trabalhadores",
                "Trabalhadores",
                Area::Workers,
            ),
            RegistryImport => (
                "/departamento-pessoal/importar-trabalhadores",
                "Importar relação",
                Area::Workers,
            ),
            Consultation => ("/esocial/horas-extras/consulta", "Consultar", Area::Esocial),
            PayrollAverages => ("/esocial/medias", "Médias da folha", Area::Esocial),
            History => ("/esocial/importacoes", "Histórico", Area::Esocial),
            Pending => ("/esocial/pendencias", "Pendências", Area::Esocial),
            Rubrics => ("/esocial/rubricas", "Rubricas", Area::Esocial),
            Import => ("/esocial/importar", "Importar eventos", Area::Esocial),
            Preview => ("/esocial/previa", "Prévia de processamento", Area::Esocial),
            Administration => ("/administracao", "Visão geral", Area::Administration),
            Users => ("/administracao/usuarios", "Usuários", Area::Administration),
            Roles => (
                "/administracao/funcoes",
                "Funções e permissões",
                Area::Administration,
            ),
            CompanyAccess => (
                "/administracao/empresas",
                "Acesso às empresas",
                Area::Administration,
            ),
            PlatformSessions => ("/administracao/sessoes", "Sessões", Area::Administration),
            Jobs => (
                "/administracao/processamentos",
                "Processamentos",
                Area::Administration,
            ),
            Health => (
                "/administracao/saude",
                "Saúde do sistema",
                Area::Administration,
            ),
            Settings => (
                "/administracao/configuracoes",
                "Configurações",
                Area::Administration,
            ),
            Diagnostics => (
                "/administracao/diagnostico",
                "Diagnóstico",
                Area::Administration,
            ),
            AdminHelp => (
                "/administracao/ajuda",
                "Ajuda administrativa",
                Area::Administration,
            ),
            Audit => (
                "/administracao/auditoria",
                "Auditoria",
                Area::Administration,
            ),
            Security => (
                "/administracao/seguranca",
                "Segurança",
                Area::Administration,
            ),
            Password => ("/conta/senha", "Alterar senha", Area::Account),
            Sessions => ("/conta/sessoes", "Minhas sessões", Area::Account),
            Help => ("/ajuda", "Central de ajuda", Area::Help),
        }
    }

    fn navigation() -> impl Iterator<Item = Self> {
        [
            &[Self::Companies, Self::Administration][..],
            Self::WORKERS,
            Self::ESOCIAL,
            Self::PEOPLE,
            Self::OPERATIONS,
            Self::OVERSIGHT,
        ]
        .into_iter()
        .flatten()
        .copied()
    }

    pub(crate) fn from_path(path: &str) -> Option<Self> {
        Self::navigation()
            .chain([
                Self::PayrollAverages,
                Self::Home,
                Self::Password,
                Self::Sessions,
                Self::Help,
            ])
            .find(|screen| screen.path() == path)
    }

    fn help(self, session: &ShellSession) -> &'static str {
        if self.area() == Area::Administration && session.allows(Self::AdminHelp) {
            return Self::AdminHelp.path();
        }
        match self {
            Self::Users => "/ajuda#usuarios",
            Self::Password => "/ajuda#senha",
            Self::Sessions => "/ajuda#sessao",
            Self::Companies | Self::Workers | Self::RegistryImport => "/ajuda#usuarios",
            _ => "/ajuda",
        }
    }
}

#[derive(Clone, Default)]
pub(crate) struct ShellSession {
    login: String,
    csrf: Option<String>,
    must_change_password: bool,
    navigation: Option<Vec<Screen>>,
}

impl ShellSession {
    pub(crate) fn allows(&self, screen: Screen) -> bool {
        self.navigation
            .as_ref()
            .is_some_and(|links| links.contains(&screen))
    }

    fn entry(&self, screens: &[Screen]) -> Option<Screen> {
        screens.iter().copied().find(|screen| self.allows(*screen))
    }

    fn link_paths(&self) -> Option<String> {
        self.navigation.as_ref().map(|links| {
            links
                .iter()
                .map(|screen| screen.path())
                .collect::<Vec<_>>()
                .join(" ")
        })
    }

    #[cfg(all(feature = "hydrate", target_arch = "wasm32"))]
    pub(crate) fn from_document() -> Option<Self> {
        // Hydrate against the same navigation the authenticated request rendered.
        let frame = document().get_element_by_id("platform-frame")?;
        let login = frame.get_attribute("data-shell-login")?;
        let csrf = frame
            .query_selector("#platform-account input[name=csrf]")
            .ok()
            .flatten()
            .and_then(|input| input.get_attribute("value"));
        let navigation = frame.get_attribute("data-shell-links").map(|paths| {
            paths
                .split_ascii_whitespace()
                .filter_map(Screen::from_path)
                .collect()
        });
        Some(Self {
            login,
            csrf,
            must_change_password: frame
                .get_attribute("data-shell-password-required")
                .as_deref()
                == Some("true"),
            navigation,
        })
    }

    #[cfg(feature = "ssr")]
    pub(crate) async fn for_request(
        service: &crate::auth::Service,
        who: &crate::auth::Principal,
        headers: &axum::http::HeaderMap,
    ) -> Self {
        let navigation = if who.must_change_password() {
            Some(Vec::new())
        } else {
            authorized_navigation(service, who).await.ok()
        };
        Self {
            login: who.login.clone(),
            csrf: crate::auth::form_csrf(service, headers, who),
            must_change_password: who.must_change_password(),
            navigation,
        }
    }
}

#[cfg(feature = "ssr")]
async fn authorized_navigation(
    service: &crate::auth::Service,
    who: &crate::auth::Principal,
) -> crate::auth::Result<Vec<Screen>> {
    use futures_util::{stream, StreamExt, TryStreamExt};

    // The route policy is authoritative. Limit concurrent reads on the web pool.
    stream::iter(Screen::navigation())
        .map(|screen| async move {
            use crate::auth::Error;
            match crate::auth::authorize_screen(service, who, screen.path()).await {
                Ok(()) => Ok(Some(screen)),
                Err(Error::Denied) => Ok(None),
                Err(error) => Err(error),
            }
        })
        .buffered(4)
        .try_filter_map(|screen| async move { Ok(screen) })
        .try_collect()
        .await
}

#[component]
pub(crate) fn AppFrame(
    screen: Signal<Option<Screen>>,
    session: Signal<ShellSession>,
    #[prop(optional)] context: Option<WorkingCompany>,
    children: Children,
) -> impl IntoView {
    view! {
        <div class="layout" id="platform-frame"
            data-shell-login=move || session.with(|session| session.login.clone())
            data-shell-links=move || session.with(ShellSession::link_paths)
            data-shell-password-required=move || session.with(|session| session.must_change_password.to_string())>
            <a class="skip-link" href="#conteudo" rel="external">"Ir para o conteúdo"</a>
            <header class="platform-bar">
                <button type="button" class="shell-menu-button" popovertarget="platform-navigation">
                    "Menu"
                </button>
                <a class="mobile-brand" href="/" rel="external">"Plataforma Integrada"</a>
                {move || view! { <Breadcrumbs screen=screen.get()/> }}
                <div class="shell-tools">
                    {move || {
                        let session = session.get();
                        let current = screen.get();
                        let href = current.map_or("/ajuda", |screen| screen.help(&session));
                        (!session.must_change_password && current.map(Screen::path) != Some(href)).then(|| {
                            view! { <a class="shell-help" href=href rel="external">"Ajuda"</a> }
                        })
                    }}
                    {move || view! { <AccountMenu session=session.get() screen=screen.get()/> }}
                </div>
            </header>
            <aside class="main-sidebar" id="platform-navigation" popover="auto">
                <div class="sidebar-heading">
                    <Brand/>
                    <button type="button" class="sidebar-close" popovertarget="platform-navigation" popovertargetaction="hide">
                        "Fechar"
                    </button>
                </div>
                {move || view! { <SidebarNavigation session=session.get() screen=screen.get()/> }}
            </aside>
            <main class="shell-main" id="conteudo" tabindex="-1">
                {move || {
                    let context = context?;
                    let screen = screen.get()?;
                    let area = screen.company_area()?;
                    Some(view! { <CompanyPicker context area path=screen.path()/> }.into_any())
                }}
                {move || view! { <ModuleNavigation session=session.get() screen=screen.get()/> }}
                {children()}
            </main>
        </div>
    }
}

#[component]
fn Brand() -> impl IntoView {
    view! {
        <div class="brand">
            <span class="brand-mark" aria-hidden="true">"PI"</span>
            <span>"Plataforma"<small>"Integrada"</small></span>
        </div>
    }
}

#[component]
fn Breadcrumbs(screen: Option<Screen>) -> impl IntoView {
    let (parents, title): (&[&str], &str) = match screen {
        Some(Screen::Consultation | Screen::PayrollAverages) => {
            (&["Departamento Pessoal", "eSocial"][..], "Consulta")
        }
        Some(Screen::Administration) => (&["Plataforma"][..], "Administração"),
        Some(screen) => (
            match screen.area() {
                Area::Registry => &["Cadastro"][..],
                Area::Workers => &["Departamento Pessoal"],
                Area::Esocial => &["Departamento Pessoal", "eSocial"],
                Area::Administration => &["Administração"],
                Area::Account => &["Minha conta"],
                Area::Home | Area::Help => &["Plataforma"],
            },
            screen.label(),
        ),
        None => (&["Plataforma"][..], "Acesso negado"),
    };
    view! {
        <nav class="platform-context" aria-label="Você está em">
            <ol>
                {parents.iter().map(|parent| view! { <li>{*parent}</li> }).collect_view()}
                <li aria-current="page">{title}</li>
            </ol>
        </nav>
    }
}

#[component]
fn SidebarNavigation(session: ShellSession, screen: Option<Screen>) -> impl IntoView {
    let companies = session.allows(Screen::Companies);
    let workers = session.entry(Screen::WORKERS);
    let esocial = session.entry(Screen::ESOCIAL);
    let admin = session.entry(&[Screen::Administration, Screen::Audit, Screen::Security]);
    let area = screen.map(Screen::area);
    view! {
        <nav class="primary-nav" aria-label="Navegação principal">
            {(!session.must_change_password).then(|| view! {
                <SidebarLink target=Screen::Home label="Visão geral" current=screen active=area == Some(Area::Home)/>
            })}
            {companies.then(|| view! {
                <div class="nav-group">
                    <span class="nav-label">"Cadastro"</span>
                    <SidebarLink target=Screen::Companies label="Empresas" current=screen active=area == Some(Area::Registry)/>
                </div>
            })}
            {(workers.is_some() || esocial.is_some()).then(|| view! {
                <div class="nav-group">
                    <span class="nav-label">"Departamento Pessoal"</span>
                    {workers.map(|target| view! { <SidebarLink target label=target.label() current=screen active=area == Some(Area::Workers)/> })}
                    {esocial.map(|target| view! { <SidebarLink target label="eSocial" current=screen active=area == Some(Area::Esocial)/> })}
                </div>
            })}
            {admin.map(|target| view! {
                <div class="nav-group">
                    <SidebarLink target label="Administração" current=screen active=area == Some(Area::Administration)/>
                </div>
            })}
            {(session.navigation.is_none() && !session.login.is_empty()).then(|| view! {
                <p class="shell-nav-status" role="status">"Navegação indisponível. Recarregue a página."</p>
            })}
        </nav>
    }
}

#[component]
fn SidebarLink(
    target: Screen,
    label: &'static str,
    current: Option<Screen>,
    active: bool,
) -> impl IntoView {
    let context = use_context::<WorkingCompany>();
    view! {
        <a href=move || target.company_path(context) rel="external" class="nav" class:active=active aria-current=(current == Some(target)).then_some("page")>
            {label}
        </a>
    }
}

#[component]
fn AccountMenu(session: ShellSession, screen: Option<Screen>) -> impl IntoView {
    if session.login.is_empty() {
        return ().into_any();
    }
    view! {
        <nav class="platform-account" aria-label="Conta">
            <button class="account-trigger" type="button" popovertarget="platform-account">
                <span class="account-caption">"Minha conta"</span>
                <strong>{session.login}</strong>
            </button>
            <div class="account-menu" id="platform-account" popover="auto">
                <a href=Screen::Password.path() rel="external" aria-current=(screen == Some(Screen::Password)).then_some("page")>
                    "Alterar senha"
                </a>
                <a href=Screen::Sessions.path() rel="external" aria-current=(screen == Some(Screen::Sessions)).then_some("page")>
                    "Minhas sessões"
                </a>
                {match session.csrf {
                    Some(csrf) => view! {
                        <form method="post" action="/sair">
                            <input type="hidden" name="csrf" value=csrf/>
                            <button type="submit">"Sair"</button>
                        </form>
                    }.into_any(),
                    None => view! { <a href="/conta/sessoes#sair" rel="external">"Sair"</a> }.into_any(),
                }}
            </div>
        </nav>
    }.into_any()
}

#[component]
fn ModuleNavigation(session: ShellSession, screen: Option<Screen>) -> impl IntoView {
    let screen = screen.map(|screen| match screen {
        Screen::PayrollAverages => Screen::Consultation,
        other => other,
    });
    let links = match screen.map(Screen::area) {
        Some(Area::Administration) => view! {
            {session.allows(Screen::Administration).then(|| view! {
                <div class="workspace-group"><ModuleLink screen=Screen::Administration current=screen/></div>
            })}
            {section_links(&session, screen, Screen::PEOPLE, "Pessoas e acessos")}
            {section_links(&session, screen, Screen::OPERATIONS, "Operação")}
            {section_links(&session, screen, Screen::OVERSIGHT, "Auditoria e segurança")}
        }.into_any(),
        Some(Area::Esocial) if session.entry(Screen::ESOCIAL).is_some() => {
            visible_links(&session, Screen::ESOCIAL, screen).into_any()
        },
        Some(Area::Workers) if session.allows(Screen::RegistryImport) && session.allows(Screen::Workers) => view! {
            {visible_links(&session, Screen::WORKERS, screen)}
        }.into_any(),
        _ => return ().into_any(),
    };
    view! { <nav class="workspace-nav" aria-label="Navegação da área">{links}</nav> }.into_any()
}

fn section_links(
    session: &ShellSession,
    current: Option<Screen>,
    screens: &'static [Screen],
    label: &'static str,
) -> impl IntoView {
    let links = screens
        .iter()
        .copied()
        .filter(|screen| session.allows(*screen))
        .collect::<Vec<_>>();
    if links.is_empty() {
        return ().into_any();
    }
    let active = current.is_some_and(|screen| links.contains(&screen));
    view! {
        <div class="workspace-group">
            <details class="workspace-disclosure" class:active=active name="admin-sections">
                <summary>{label}</summary>
                <div class="workspace-links">
                    {links.into_iter().map(|screen| view! { <ModuleLink screen current/> }).collect_view()}
                </div>
            </details>
        </div>
    }.into_any()
}

fn visible_links(
    session: &ShellSession,
    screens: &[Screen],
    current: Option<Screen>,
) -> impl IntoView {
    screens
        .iter()
        .copied()
        .filter(|screen| session.allows(*screen))
        .map(|screen| view! { <ModuleLink screen current/> })
        .collect_view()
}

#[component]
fn ModuleLink(screen: Screen, current: Option<Screen>) -> impl IntoView {
    let context = use_context::<WorkingCompany>();
    view! {
        <a class="workspace-tab" href=move || screen.company_path(context) rel="external" aria-current=(current == Some(screen)).then_some("page")>
            {screen.label()}
        </a>
    }
}

#[cfg(feature = "ssr")]
pub(crate) fn native_page(
    title: &str,
    body: &str,
    shell: Option<(Option<Screen>, ShellSession)>,
) -> axum::response::Html<String> {
    // Escape title text separately because the browser treats markup inside <title> as text.
    let tab_title = format!("{title} | Plataforma Integrada")
        .replace('&', "&amp;")
        .replace('<', "&lt;");
    let title = title.to_owned();
    let body = body.to_owned();
    Owner::new().with(move || {
        let page = match shell {
            Some((screen, session)) => view! {
                <AppFrame screen=Signal::derive(move || screen) session=Signal::derive(move || session.clone())>
                    // Native form bodies already escape dynamic values in their server renderers.
                    <section class="content auth-page" aria-labelledby="native-page-title">
                        <h1 id="native-page-title">{title}</h1>
                        <div inner_html=body></div>
                    </section>
                </AppFrame>
            }.into_any(),
            None => view! {
                <div class="entry-layout">
                    <aside class="entry-brand"><Brand/></aside>
                    <main class="entry-content" id="conteudo">
                        <section class="auth-page entry-card" aria-labelledby="native-page-title">
                            <h1 id="native-page-title">{title}</h1>
                            <div inner_html=body></div>
                        </section>
                    </main>
                </div>
            }.into_any(),
        };
        axum::response::Html(view! {
            <!DOCTYPE html>
            <html lang="pt-BR">
                <head>
                    <meta charset="utf-8"/>
                    <meta name="viewport" content="width=device-width, initial-scale=1"/>
                    <title inner_html=tab_title></title>
                    <link rel="stylesheet" href=STYLESHEET/>
                </head>
                <body>{page}</body>
            </html>
        }.to_html())
    })
}
