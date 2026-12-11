use crate::registry::browser_only;
use leptos::prelude::*;
use leptos_router::components::A;
use module_esocial::{consultation::CompanyOption, rubrics::*};
use std::collections::{BTreeMap, BTreeSet};

#[cfg(all(feature = "hydrate", target_arch = "wasm32"))]
use crate::registry::api;

mod companies;
mod profiles;
mod rubrics;

const ALL_PERIODS: &str = "0001-01";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Workspace {
    Rubrics,
    Profiles,
    Companies,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Panel {
    None,
    Catalog,
    Profile,
    Definition,
    Import,
    Observations,
    Companies,
    CompanyDetails,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Edit {
    Definition,
    Exception,
    Review(usize),
}

#[cfg(all(feature = "hydrate", target_arch = "wasm32"))]
#[derive(serde::Serialize)]
struct SaveDefinition {
    definition: Definition,
    profile_id: Option<i64>,
    switches: Option<Switches>,
}

#[derive(Clone, Copy)]
struct Screen {
    options: RwSignal<Options>,
    companies: RwSignal<Vec<CompanyOption>>,
    catalog: RwSignal<i64>,
    profile: RwSignal<i64>,
    company: RwSignal<i64>,
    rows: RwSignal<Vec<CatalogRow>>,
    links: RwSignal<CatalogLinks>,
    observed: RwSignal<Vec<Observation>>,
    rules: RwSignal<CompanyRules>,
    focus_assignment: RwSignal<Option<Assignment>>,
    selected: RwSignal<BTreeSet<i64>>,
    draft: RwSignal<BTreeMap<i64, Switches>>,
    definition: RwSignal<Definition>,
    switches: RwSignal<Option<Switches>>,
    editing: RwSignal<Edit>,
    preview: RwSignal<Option<Preview>>,
    workspace: RwSignal<Workspace>,
    panel: RwSignal<Panel>,
    ready: RwSignal<bool>,
    busy: RwSignal<bool>,
    message: RwSignal<Option<(bool, String)>>,
}

impl Screen {
    fn open(self, panel: Panel) {
        self.message.set(None);
        self.panel.set(panel);
        browser_only! {
            if panel != Panel::None {
                use wasm_bindgen::JsCast;
                request_animation_frame(move || {
                    let id = if panel == Panel::Definition { "editar-rubrica" } else { "rubric-focused" };
                    let Some(editor) = document().get_element_by_id(id) else { return };
                    if let Ok(Some(field)) = editor.query_selector("input:not([readonly]),select") {
                        if let Ok(field) = field.dyn_into::<leptos::web_sys::HtmlElement>() {
                            let _ = field.focus();
                        }
                    }
                });
            }
        }
    }

    fn tab(self, workspace: Workspace) {
        self.workspace.set(workspace);
        self.open(Panel::None);
    }

    fn edit(self, target: Edit, definition: Definition, switches: Option<Switches>) {
        self.editing.set(target);
        self.definition.set(definition);
        self.switches.set(switches);
        self.open(Panel::Definition);
    }

    fn create_definition(self) {
        self.edit(
            Edit::Definition,
            Definition {
                active: true,
                first: ALL_PERIODS.into(),
                ..Definition::default()
            },
            None,
        );
    }

    fn company_name(self, id: i64) -> String {
        self.companies.with(|companies| {
            companies
                .iter()
                .find(|company| company.id == id)
                .map_or_else(|| "Empresa".into(), |company| company.name.clone())
        })
    }

    fn profile_name(self, id: i64) -> String {
        self.options.with(|options| {
            options
                .profiles
                .iter()
                .find(|profile| profile.id == id)
                .map_or_else(
                    || "Perfil indisponível".into(),
                    |profile| profile.name.clone(),
                )
        })
    }

    #[cfg(all(feature = "hydrate", target_arch = "wasm32"))]
    fn task(self, job: impl std::future::Future<Output = Result<(), String>> + 'static) {
        if self.busy.get_untracked() {
            return;
        }
        self.busy.set(true);
        self.message.set(None);
        leptos::task::spawn_local(async move {
            let result = job.await;
            if self.busy.is_disposed() {
                return;
            }
            self.busy.set(false);
            if let Err(error) = result {
                self.message.set(Some((false, error)));
            }
        });
    }

    #[cfg(all(feature = "hydrate", target_arch = "wasm32"))]
    async fn options(self) -> Result<(), String> {
        let data: Options = api::get("/api/esocial/rubricas").await?;
        if !self.options.is_disposed() {
            if self.profile.get_untracked() == 0 {
                self.profile.set(data.profiles.first().map_or(0, |p| p.id));
            }
            if self.catalog.get_untracked() == 0 {
                self.catalog.set(data.catalogs.first().map_or(0, |c| c.id));
            }
            self.options.set(data);
        }
        Ok(())
    }

    #[cfg(all(feature = "hydrate", target_arch = "wasm32"))]
    async fn rows(self) -> Result<(), String> {
        if self.catalog.is_disposed() {
            return Ok(());
        }
        let id = self.catalog.get_untracked();
        if id == 0 {
            self.rows.set(Vec::new());
            return Ok(());
        }
        let profile = self.profile.get_untracked();
        let rows = api::get(&format!(
            "/api/esocial/rubricas/catalogos/{id}?profile_id={profile}"
        ))
        .await?;
        if !self.rows.is_disposed() {
            self.rows.set(rows);
        }
        Ok(())
    }

    #[cfg(all(feature = "hydrate", target_arch = "wasm32"))]
    async fn links(self) -> Result<(), String> {
        if self.catalog.is_disposed() {
            return Ok(());
        }
        let id = self.catalog.get_untracked();
        let links = if id == 0 {
            CatalogLinks::default()
        } else {
            api::get(&format!("/api/esocial/rubricas/catalogos/{id}/vinculos")).await?
        };
        if !self.links.is_disposed() {
            self.links.set(links);
        }
        Ok(())
    }

    #[cfg(all(feature = "hydrate", target_arch = "wasm32"))]
    async fn company_rules(self) -> Result<(), String> {
        if self.company.is_disposed() {
            return Ok(());
        }
        let id = self.company.get_untracked();
        let data = api::get(&format!("/api/esocial/rubricas/empresas/{id}")).await?;
        if !self.rules.is_disposed() {
            self.rules.set(data);
        }
        Ok(())
    }

    fn save(self) {
        let mode = self.editing.get_untracked();
        let definition = self.definition.get_untracked();
        let flags = self.switches.get_untracked();
        if let Edit::Review(number) = mode {
            self.preview.update(|draft| {
                if let Some(row) = draft
                    .as_mut()
                    .and_then(|draft| draft.rows.iter_mut().find(|row| row.row == number))
                {
                    row.definition = definition;
                    row.switches = flags;
                    row.issues.clear();
                }
            });
            self.panel.set(Panel::Import);
            self.review(false);
            return;
        }
        browser_only! {
            self.task(async move {
                if mode == Edit::Exception {
                    let company_id = self.company.get_untracked();
                    api::post::<()>(&format!("/api/esocial/rubricas/empresas/{company_id}/excecoes"),
                        &Exception { company_id, definition, switches: flags }).await?;
                    if self.panel.is_disposed() { return Ok(()); }
                    self.panel.set(Panel::CompanyDetails);
                    self.company_rules().await?;
                } else {
                    let catalog = self.catalog.get_untracked();
                    api::post::<i64>(&format!("/api/esocial/rubricas/catalogos/{catalog}"),
                        &SaveDefinition { definition, profile_id: None, switches: None }).await?;
                    if self.panel.is_disposed() { return Ok(()); }
                    self.panel.set(Panel::None);
                    self.rows().await?;
                }
                if !self.message.is_disposed() {
                    self.message.set(Some((true,"Rubrica salva.".into())));
                }
                Ok(())
            });
        }
    }

    fn review(self, _confirm: bool) {
        browser_only! {
            if let Some(preview) = self.preview.get_untracked() {
                self.task(async move {
                    #[derive(serde::Serialize)]
                    struct Review { revision:u64, rows: Vec<PreviewRow>, confirm: bool }
                    let result = api::post(&format!("/api/esocial/rubricas/revisoes/{}",preview.id),
                        &Review { revision:preview.revision, rows:preview.rows, confirm:_confirm }).await?;
                    if self.preview.is_disposed() {return Ok(());}
                    if _confirm {
                        self.preview.set(None);
                        self.panel.set(Panel::None);
                        self.rows().await?;
                        self.links().await?;
                        self.message.set(Some((true,"Importação confirmada.".into())));
                    } else { self.preview.set(Some(result)); }
                    Ok(())
                });
            }
        }
    }

    fn discard_preview(self) {
        let _preview = self.preview.get_untracked();
        self.preview.set(None);
        browser_only! {
            if let Some(preview) = _preview {
                leptos::task::spawn_local(async move {
                    let _ = api::delete(&format!("/api/esocial/rubricas/revisoes/{}",preview.id)).await;
                });
            }
        }
    }
}

#[cfg(all(feature = "hydrate", target_arch = "wasm32"))]
fn encoded(input: &str) -> String {
    input
        .bytes()
        .map(|byte| {
            if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
                char::from(byte).to_string()
            } else {
                format!("%{byte:02X}")
            }
        })
        .collect()
}

#[component]
pub(crate) fn RubricPage() -> AnyView {
    let s = Screen {
        options: RwSignal::new(Options::default()),
        companies: RwSignal::new(Vec::new()),
        catalog: RwSignal::new(0),
        profile: RwSignal::new(0),
        company: RwSignal::new(0),
        rows: RwSignal::new(Vec::new()),
        links: RwSignal::new(CatalogLinks::default()),
        observed: RwSignal::new(Vec::new()),
        rules: RwSignal::new(CompanyRules::default()),
        focus_assignment: RwSignal::new(None),
        selected: RwSignal::new(BTreeSet::new()),
        draft: RwSignal::new(BTreeMap::new()),
        definition: RwSignal::new(Definition::default()),
        switches: RwSignal::new(None),
        editing: RwSignal::new(Edit::Definition),
        preview: RwSignal::new(None),
        workspace: RwSignal::new(Workspace::Rubrics),
        panel: RwSignal::new(Panel::None),
        ready: RwSignal::new(false),
        busy: RwSignal::new(false),
        message: RwSignal::new(None),
    };
    let context = expect_context::<crate::working_company::WorkingCompany>();
    Effect::new(move |_| {
        browser_only! {

            s.task(async move {
                s.options().await?;
                let companies: Vec<CompanyOption> = api::get("/api/esocial/consulta/empresas").await?;
                if s.companies.is_disposed() {return Ok(());}

                s.companies.set(companies);
                s.rows().await?;
                s.links().await?;
                if !s.ready.is_disposed() { s.ready.set(true); }
                Ok(())
            });
        }
    });
    Effect::watch(
        move || context.active(),
        move |selected, _, _| {
            let id = selected.unwrap_or_default();
            if id != s.company.get_untracked() {
                s.company.set(id);
                s.rules.set(CompanyRules::default());
                s.observed.set(Vec::new());
                s.focus_assignment.set(None);
                browser_only! { if id > 0 { s.task(async move { s.company_rules().await }); } }
            }
        },
        false,
    );
    Effect::new(move |_| {
        context
            .dirty
            .set(!s.draft.with(BTreeMap::is_empty) || s.preview.with(Option::is_some));
    });
    view! {
        <section class="content registry-page rubric-workspace">
            <div class="section-head rubric-heading">
                <div><h1>"Catálogos de rubricas"</h1>
                    <p class="lead">"Gerencie as rubricas dos sistemas de folha utilizados pelo escritório."</p></div>
                <A attr:class="registry-secondary" href=move || {
                    let id=s.company.get();
                    if id>0 {format!("/esocial/horas-extras/consulta?empresa={id}")} else {"/esocial/horas-extras/consulta".into()}
                }>"Voltar à consulta"</A>
            </div>
            {move || s.message.get().map(|(ok,message)|view!{
                <p role=if ok {"status"} else {"alert"} class=if ok {"rubric-success"} else {"notice"}>{message}</p>
            })}
            <Show when=move || !s.ready.get() && s.message.with(Option::is_none)>
                <p role="status">"Carregando catálogos…"</p>
            </Show>
            <fieldset class="rubric-content" disabled=move || s.busy.get()>
                <Show when=move || s.ready.get() && s.catalog.get()!=0>
                    <CatalogHeader s/>
                    <div class="rubric-summary">
                        <div><span>"Rubricas cadastradas"</span><strong>{move ||s.rows.with(Vec::len)}</strong></div>
                        <div><span>"Empresas vinculadas"</span><strong>{move ||s.links.with(|links|{let month=companies::current_month();links.assignments.iter().filter(|item|companies::in_effect(item,&month)).map(|item|item.company_id).collect::<BTreeSet<_>>().len()})}</strong></div>
                        <div><span>"Perfis de cálculo"</span><strong>{move ||s.links.with(|links|links.profile_ids.len())}</strong></div>
                    </div>
                    <nav class="workspace-nav rubric-tabs" aria-label="Configurações do catálogo">
                        <WorkspaceTab s tab=Workspace::Rubrics label="Rubricas"/>
                        <WorkspaceTab s tab=Workspace::Profiles label="Perfis de cálculo"/>
                        <WorkspaceTab s tab=Workspace::Companies label="Empresas vinculadas"/>
                    </nav>
                    <Show when=move ||s.workspace.get()!=Workspace::Profiles && !s.draft.with(BTreeMap::is_empty)>
                        <div class="rubric-toolbar rubric-statusbar">
                            <p>"O perfil de cálculo tem alterações não salvas."</p>
                            <button type="button" class="registry-secondary" on:click=move |_|s.tab(Workspace::Profiles)>"Revisar perfil"</button>
                        </div>
                    </Show>
                    {move || match s.workspace.get() {
                        Workspace::Rubrics => view!{<rubrics::RubricsTab s/>}.into_any(),
                        Workspace::Profiles => view!{<profiles::ProfilesTab s/>}.into_any(),
                        Workspace::Companies => view!{<companies::CompaniesTab s/>}.into_any(),
                    }}
                </Show>
                <Show when=move || s.ready.get() && s.catalog.get()==0 && s.panel.get()!=Panel::Catalog>
                    <EmptyState title="Crie seu primeiro catálogo" detail="Comece pelo sistema de folha que o escritório utiliza. Depois, cadastre as rubricas que serão usadas na consulta.">
                        <button type="button" class="primary" on:click=move |_| s.open(Panel::Catalog)>"Novo catálogo"</button>
                    </EmptyState>
                </Show>
                <Show when=move || s.panel.get()==Panel::Catalog && s.catalog.get()==0>
                    <NameForm s catalog=true/>
                </Show>
            </fieldset>
        </section>
    }.into_any()
}

#[component]
fn WorkspaceTab(s: Screen, tab: Workspace, label: &'static str) -> impl IntoView {
    view! {
        <button type="button" class="workspace-tab" aria-current=move || (s.workspace.get()==tab).then_some("page")
            on:click=move |_| s.tab(tab)>{label}</button>
    }
}

#[component]
fn CatalogHeader(s: Screen) -> impl IntoView {
    view! {
        <div class="rubric-toolbar rubric-catalog-select">
            <label class="payroll-field">"Catálogo selecionado"
                <select disabled=move || !s.draft.with(BTreeMap::is_empty)
                    on:change=move |event|{
                        s.discard_preview();
                        s.catalog.set(event_target_value(&event).parse().unwrap_or(0));
                        s.rows.set(Vec::new()); s.links.set(CatalogLinks::default());
                        s.selected.set(BTreeSet::new()); s.observed.set(Vec::new());
                        s.tab(Workspace::Rubrics);
                        browser_only!{s.task(async move {s.rows().await?;s.links().await});}
                    }>
                    {move ||s.options.get().catalogs.into_iter().map(|c|view!{
                        <option value=c.id.to_string() prop:selected=move ||s.catalog.get()==c.id>{format!("{} · {}",c.name,c.source)}</option>
                    }).collect_view()}
                </select>
            </label>
            <button type="button" class="registry-secondary" disabled=move || !s.draft.with(BTreeMap::is_empty)
                on:click=move |_| s.open(Panel::Catalog)>"Novo catálogo"</button>
        </div>
        <Show when=move ||s.panel.get()==Panel::Catalog><NameForm s catalog=true/></Show>
    }
}

#[component]
fn NameForm(s: Screen, catalog: bool) -> impl IntoView {
    let name = RwSignal::new(String::new());
    let source = RwSignal::new(String::new());
    view! {
        <form class="payroll-card rubric-editor" id="rubric-focused" on:submit=move |event|{
            event.prevent_default();
            browser_only!{
                s.task(async move {
                    #[derive(serde::Serialize)]
                    struct Input { name:String, source:Option<String> }
                    let path=if catalog {"/api/esocial/rubricas/catalogos"} else {"/api/esocial/rubricas/perfis"};
                    let id=api::post::<i64>(path,&Input{name:name.get_untracked(),source:catalog.then(||source.get_untracked())}).await?;
                    if s.catalog.is_disposed() {return Ok(());}
                    if catalog {
                        s.catalog.set(id);
                        s.tab(Workspace::Rubrics);
                        s.rows.set(Vec::new()); s.links.set(CatalogLinks::default());
                    } else {s.profile.set(id);s.panel.set(Panel::None);}
                    s.selected.set(BTreeSet::new());
                    s.discard_preview();
                    s.options().await?; s.rows().await?; s.links().await?;
                    s.message.set(Some((true,if catalog {"Catálogo criado."} else {"Perfil criado."}.into())));
                    Ok(())
                });
            }
        }>
            <h2>{if catalog {"Novo catálogo"} else {"Novo perfil de cálculo"}}</h2>
            <div class="payroll-fields">
                <label class="payroll-field">{if catalog {"Nome do catálogo"} else {"Nome do perfil"}}
                    <input required maxlength="160" prop:value=move ||name.get() on:input=move |e|name.set(event_target_value(&e))/>
                </label>
                {catalog.then(||view!{<label class="payroll-field">"Sistema de folha"
                    <input required maxlength="160" prop:value=move ||source.get() on:input=move |e|source.set(event_target_value(&e))/>
                </label>})}
            </div>
            <div class="rubric-toolbar">
                <button type="submit" class="primary">{if catalog {"Criar catálogo"} else {"Criar perfil"}}</button>
                <button type="button" class="registry-secondary" on:click=move |_|s.open(Panel::None)>"Cancelar"</button>
            </div>
        </form>
    }
}

#[component]
fn EmptyState(
    title: &'static str,
    detail: &'static str,
    #[prop(optional)] children: Option<Children>,
) -> impl IntoView {
    view! {
        <section class="rubric-empty">
            <h2>{title}</h2><p>{detail}</p>{children.map(|children|children())}
        </section>
    }
}

fn span(first: &str, last: Option<&str>) -> String {
    match (first, last) {
        (ALL_PERIODS, None) => "Todo o histórico".into(),
        (ALL_PERIODS, Some(last)) => format!("Até {last}"),
        (_, Some(last)) if first == last => first.into(),
        (_, Some(last)) => format!("{first} a {last}"),
        (_, None) => format!("Desde {first}"),
    }
}
