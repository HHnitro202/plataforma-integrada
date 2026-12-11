use crate::registry::browser_only;
use leptos::prelude::*;
use platform_core::registry::Company;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Area {
    Registry,
    Payroll,
    Pending,
}

impl Area {
    #[cfg(feature = "ssr")]
    pub(crate) fn permission(self) -> &'static str {
        match self {
            Self::Registry => "registry.read",
            Self::Payroll => "payroll.read",
            Self::Pending => "relationships.resolve",
        }
    }
}

#[derive(Serialize, Deserialize)]
pub(crate) struct Search {
    pub(crate) area: Area,
    pub(crate) company: Option<i64>,
    pub(crate) text: String,
    pub(crate) offset: i64,
}

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Choice {
    pub(crate) company: Company,
    pub(crate) edit: bool,
    pub(crate) export: bool,
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub(crate) struct Page {
    pub(crate) choices: Vec<Choice>,
    pub(crate) active: Option<Choice>,
    pub(crate) more: bool,
    pub(crate) create: bool,
    pub(crate) people: bool,
    pub(crate) rubrics: bool,
    pub(crate) editable: Vec<i64>,
}

#[derive(Clone, Copy)]
pub(crate) struct WorkingCompany {
    pub(crate) page: RwSignal<Option<Page>>,
    pub(crate) dirty: RwSignal<bool>,
    pub(crate) refresh: RwSignal<u64>,
    requested: Signal<Option<i64>>,
    pending: RwSignal<bool>,
    error: RwSignal<Option<String>>,
    term: RwSignal<String>,
    submitted: RwSignal<String>,
    offset: RwSignal<i64>,
}

impl WorkingCompany {
    #[cfg_attr(
        not(all(feature = "hydrate", target_arch = "wasm32")),
        allow(unused_variables)
    )]
    pub(crate) fn new(area: Signal<Option<Area>>, requested: Signal<Option<i64>>) -> Self {
        let context = Self {
            page: RwSignal::new(None),
            dirty: RwSignal::new(false),
            refresh: RwSignal::new(0),
            requested,
            pending: RwSignal::new(true),
            error: RwSignal::new(None),
            term: RwSignal::new(String::new()),
            submitted: RwSignal::new(String::new()),
            offset: RwSignal::new(0),
        };
        browser_only! {
            let generation = RwSignal::new(0_u64);
            Effect::new(move |_| {
                let area = area.get();
                let company = requested.get();
                let text = context.submitted.get();
                let offset = context.offset.get();
                context.refresh.track();
                generation.update(|value| *value = value.wrapping_add(1));
                let request = generation.get_untracked();
                let Some(area) = area else { return; };
                context.pending.set(true);
                context.error.set(None);
                leptos::task::spawn_local(async move {
                    let result = crate::registry::api::post(
                        "/api/working-companies",
                        &Search {area, company, text, offset},
                    ).await;
                    if generation.is_disposed() || generation.get_untracked() != request {return;}
                    context.pending.set(false);
                    match result {
                        Ok(page) => context.page.set(Some(page)),
                        Err(error) => {
                            context.page.set(None);
                            context.error.set(Some(error));
                        }
                    }
                });
            });
        }
        context
    }

    pub(crate) fn active(self) -> Option<i64> {
        self.page.with(|page| {
            page.as_ref()
                .and_then(|page| page.active.as_ref())
                .map(|row| row.company.id)
        })
    }

    pub(crate) fn inspect(self, check: impl FnOnce(&Page) -> bool) -> bool {
        self.page.with(|page| page.as_ref().is_some_and(check))
    }
}

pub(crate) fn scoped_path(path: &str, company: Option<i64>) -> String {
    company.map_or_else(|| path.to_owned(), |id| format!("{path}?empresa={id}"))
}

pub(crate) fn confirm_switch(dirty: bool) -> bool {
    browser_only! {
        return !dirty || window().confirm_with_message("Há alterações locais. Deseja descartá-las e trocar de empresa?").unwrap_or(false);
    }
    #[cfg(not(all(feature = "hydrate", target_arch = "wasm32")))]
    !dirty
}

#[component]
pub(crate) fn CompanyPicker(
    context: WorkingCompany,
    area: Area,
    path: &'static str,
) -> impl IntoView {
    let navigate = leptos_router::hooks::use_navigate();
    let choose = move |id| {
        if confirm_switch(context.dirty.get_untracked()) {
            context.dirty.set(false);
            navigate(&scoped_path(path, id), Default::default());
        }
    };
    view! {
        <div class="working-company">
            <details>
                <summary>
                    <span>"Empresa de trabalho"</span>
                    <strong>{move || context.page.with(|page| {
                        page.as_ref().and_then(|page| page.active.as_ref()).map(|row| row.company.legal_name.clone())
                        .unwrap_or_else(|| if area == Area::Payroll { "Selecione uma empresa".into() } else { "Todas as empresas autorizadas".into() })
                    })}</strong>
                </summary>
                <div class="working-company-picker">
                    <form class="payroll-actions" on:submit=move |event| {
                        event.prevent_default();
                        batch(|| {
                            context.offset.set(0);
                            context.submitted.set(context.term.get_untracked());
                        });
                    }>
                        <label class="payroll-field">"Buscar por nome ou inscrição"
                            <input type="search" maxlength="300" on:input=move |event| context.term.set(event_target_value(&event))/>
                        </label>
                        <button class="registry-secondary" type="submit">"Buscar"</button>
                    </form>
                    {move || context.pending.get().then(|| view!{<p role="status">"Carregando empresas…"</p>})}
                    {move || context.error.get().map(|error| view!{<p role="alert">{error} <button class="registry-secondary"
                        on:click=move |_|context.refresh.update(|n|*n+=1)>"Tentar novamente"</button></p>})}
                    {move || context.page.get().map(|page| {
                        let choose = choose.clone();
                        view! {
                        {page.choices.is_empty().then_some("Nenhuma empresa encontrada.")}
                        <ul class="registry-list">
                            {{
                            let choose = choose.clone();
                            page.choices.into_iter().map(|row| {
                                let choose = choose.clone();
                                let id = row.company.id;
                                view!{<li><button class="registry-choice" type="button"
                                    aria-pressed=move || (context.active() == Some(id)).to_string()
                                    on:click=move |_|choose(Some(id))>{row.company.legal_name}</button></li>}
                            }).collect_view()}}
                        </ul>
                        <div class="payroll-actions">
                            {(area != Area::Payroll).then(|| view!{<button type="button" class="registry-secondary"
                                on:click=move |_| choose(None)>"Todas as empresas autorizadas"</button>})}
                            <button type="button" class="registry-secondary" disabled=move || context.pending.get() || context.offset.get()==0
                                on:click=move |_|context.offset.update(|offset|*offset-=25)>"Anterior"</button>
                            <button type="button" class="registry-secondary" disabled=move || context.pending.get() || !page.more
                                on:click=move |_| context.offset.update(|offset|*offset+=25)>"Próxima"</button>
                        </div>
                    }})}
                </div>
            </details>
            {move || context.page.with(|page| page.as_ref().is_some_and(|page| {
                context.requested.get().is_some() && page.active.is_none()
            })).then(|| view! {<p class="notice" role="status">"A empresa solicitada está indisponível para esta operação."</p>})}
            {move || context.page.with(|page| page.as_ref().is_some_and(|page| page.choices.is_empty() && page.active.is_none()))
                .then(|| view! {<p class="payroll-help" role="status">"Nenhuma empresa disponível nesta busca."</p>})}
        </div>
    }
}
