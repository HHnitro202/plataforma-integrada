#![cfg_attr(
    not(all(feature = "hydrate", target_arch = "wasm32")),
    allow(dead_code, unused_variables, unused_imports)
)]

use crate::{
    registry::browser_only,
    working_company::{confirm_switch, WorkingCompany},
};
use leptos::prelude::*;
use module_esocial::{consultation::RuleSelection, payroll_review::*};
use std::collections::BTreeMap;

#[derive(Clone)]
pub(super) struct Edit {
    pub stored: Versioned,
    pub draft: Draft,
    pub fixed: String,
    pub reason: String,
}

impl Edit {
    fn from_review(row: &LinkReview) -> Self {
        let fixed = match row.usado.divisor {
            Divisor::Fixo(value) => value.to_string(),
            _ => String::new(),
        };
        Self {
            stored: row.revisao.clone(),
            draft: row.usado.clone(),
            fixed,
            reason: String::new(),
        }
    }

    pub fn changed(&self) -> bool {
        self.draft != self.stored.estado || self.fixed_is_invalid()
    }

    pub fn fixed_is_invalid(&self) -> bool {
        let Divisor::Fixo(value) = self.draft.divisor else {
            return false;
        };
        let parsed = self
            .fixed
            .trim()
            .replace(',', ".")
            .parse::<module_esocial::model::Decimal>();
        parsed.ok().filter(|amount| !amount.is_sign_negative()) != Some(value)
    }
}

#[derive(Clone, Copy)]
pub(super) struct PageState {
    pub context: WorkingCompany,
    configuration: Signal<RuleSelection>,
    applied_configuration: RwSignal<RuleSelection>,
    pub purpose: RwSignal<Purpose>,
    pub reference: RwSignal<String>,
    pub first: RwSignal<String>,
    pub last: RwSignal<String>,
    pub search: RwSignal<String>,
    term: RwSignal<String>,
    pub choice_page: RwSignal<u32>,
    pub choices: RwSignal<Option<Choices>>,
    pub searching: RwSignal<bool>,
    pub search_error: RwSignal<Option<String>>,
    pub selected: RwSignal<Vec<LinkChoice>>,
    pub applied: RwSignal<Option<Window>>,
    pub report: RwSignal<Option<Batch>>,
    pub expanded: RwSignal<Option<i64>>,
    pub edits: RwSignal<BTreeMap<i64, Edit>>,
    pub busy: RwSignal<bool>,
    pub saving: RwSignal<bool>,
    pub error: RwSignal<Option<String>>,
    pub notice: RwSignal<Option<String>>,
    search_generation: RwSignal<u64>,
    report_generation: RwSignal<u64>,
}

impl PageState {
    pub fn new(context: WorkingCompany, configuration: Signal<RuleSelection>) -> Self {
        let state = Self {
            context,
            configuration,
            applied_configuration: RwSignal::new(RuleSelection::default()),
            purpose: RwSignal::new(Purpose::default()),
            reference: RwSignal::new(String::new()),
            first: RwSignal::new(String::new()),
            last: RwSignal::new(String::new()),
            search: RwSignal::new(String::new()),
            term: RwSignal::new(String::new()),
            choice_page: RwSignal::new(0),
            choices: RwSignal::new(None),
            searching: RwSignal::new(false),
            search_error: RwSignal::new(None),
            selected: RwSignal::new(Vec::new()),
            applied: RwSignal::new(None),
            report: RwSignal::new(None),
            expanded: RwSignal::new(None),
            edits: RwSignal::new(BTreeMap::new()),
            busy: RwSignal::new(false),
            saving: RwSignal::new(false),
            error: RwSignal::new(None),
            notice: RwSignal::new(None),
            search_generation: RwSignal::new(0),
            report_generation: RwSignal::new(0),
        };
        browser_only! {
            Effect::new(move |previous| {
                let company = state.context.active();
                if previous != Some(company) {
                    batch(|| {
                        state.clear_report();
                        state.selected.set(Vec::new());
                        state.search.set(String::new());
                        state.term.set(String::new());
                        state.choice_page.set(0);
                    });
                    state.load_choices(company, String::new(), 0);
                }
                company
            });
            Effect::new(move |_| state.context.dirty.set(state.edits.with(|edits| edits.values().any(|edit| edit.changed() || !edit.reason.trim().is_empty()))));
        }
        state
    }

    pub fn window(self) -> Option<Window> {
        self.context.active().map(|empresa| Window {
            empresa,
            finalidade: self.purpose.get(),
            referencia: self.reference.get(),
            inicio_calculo: self.first.get(),
            fim_calculo: self.last.get(),
        })
    }

    pub fn stale(self) -> bool {
        self.applied_configuration.get() != self.configuration.get()
            || self.applied.get() != self.window()
            || self.report.with(|report| {
                report.as_ref().is_some_and(|batch| {
                    self.selected.with(|choices| {
                        !choices
                            .iter()
                            .map(|choice| choice.vinculo)
                            .eq(batch.vinculos.iter().map(|row| row.vinculo.vinculo))
                    })
                })
            })
    }

    pub fn search(self) {
        let term = self.search.get_untracked();
        self.term.set(term.clone());
        self.choice_page.set(0);
        let company = untrack(|| self.context.active());
        self.load_choices(company, term, 0);
    }

    pub fn page(self, page: u32) {
        self.choice_page.set(page);
        self.load_choices(
            untrack(|| self.context.active()),
            self.term.get_untracked(),
            page,
        );
    }

    fn load_choices(self, company: Option<i64>, term: String, page: u32) {
        let generation = self.search_generation.get_untracked().wrapping_add(1);
        self.search_generation.set(generation);
        self.search_error.set(None);
        self.choices.set(None);
        self.searching.set(company.is_some());
        browser_only! {
            let Some(company) = company else { return; };
            let term = leptos::web_sys::js_sys::encode_uri_component(&term).as_string().unwrap_or_default();
            let url = format!("/api/esocial/medias/vinculos?empresa={company}&busca={term}&pagina={page}");
            leptos::task::spawn_local(async move {
                let response = crate::registry::api::get(&url).await;
                if self.search_generation.is_disposed() || self.search_generation.get_untracked() != generation { return; }
                self.searching.set(false);
                match response {
                    Ok(choices) => self.choices.set(Some(choices)),
                    Err(error) => self.search_error.set(Some(error)),
                }
            });
        }
    }

    pub fn add(self, link: LinkChoice) {
        if self.selected.with_untracked(|selected| selected.len()) >= MAX_LINKS {
            self.error.set(Some(format!(
                "Selecione até {MAX_LINKS} vínculos por consulta."
            )));
        } else {
            self.selected.update(|choices| {
                if !choices.iter().any(|choice| choice.vinculo == link.vinculo) {
                    choices.push(link);
                }
            });
        }
    }

    pub fn remove(self, id: i64) {
        let dirty = self.edits.with_untracked(|state| {
            state
                .get(&id)
                .is_some_and(|edit| edit.changed() || !edit.reason.trim().is_empty())
        });
        if confirm_switch(dirty) {
            self.selected
                .update(|choices| choices.retain(|choice| choice.vinculo != id));
            self.edits.update(|edits| {
                edits.remove(&id);
            });
        }
    }

    pub fn clear_report(self) {
        self.report_generation
            .update(|generation| *generation = generation.wrapping_add(1));
        self.report.set(None);
        self.applied.set(None);
        self.expanded.set(None);
        self.edits.set(BTreeMap::new());
        self.error.set(None);
        self.notice.set(None);
        self.busy.set(false);
        self.saving.set(false);
    }

    pub fn consult(self, reload: bool) {
        browser_only! {
            let Some(window) = untrack(|| self.window()) else { return; };
            let is_new = self.applied.with_untracked(|applied| applied.as_ref() != Some(&window));
            let selected = self.selected.get_untracked();
            if selected.is_empty() {
                self.error.set(Some("Selecione ao menos um vínculo.".into()));
                return;
            }
            if window.referencia.is_empty() || window.inicio_calculo.is_empty() || window.fim_calculo.is_empty()
                || window.inicio_calculo > window.fim_calculo {
                self.error.set(Some("Informe a referência e as datas da janela de cálculo.".into()));
                return;
            }
            let reset = is_new || reload;
            if reset && self.context.dirty.get_untracked() &&
                !window_confirm("Há alterações locais. Deseja substituir o rascunho pela revisão salva?") {
                return;
            }
            let drafts = self.edits.get_untracked();
            if !reset && drafts.values().any(Edit::fixed_is_invalid) {
                self.error.set(Some("Informe um divisor fixo maior ou igual a zero.".into()));
                return;
            }
            let vinculos = selected.into_iter().map(|link| Selection {
                vinculo: link.vinculo,
                rascunho: (!reset).then(|| drafts.get(&link.vinculo).map(|edit| edit.draft.clone())).flatten(),
            }).collect();
            let input = Consult { janela: window, configuracao: self.configuration.get_untracked(), vinculos };
            let generation = self.report_generation.get_untracked().wrapping_add(1);
            self.report_generation.set(generation);
            self.busy.set(true);
            self.error.set(None);
            self.notice.set(None);
            leptos::task::spawn_local(async move {
                let response = crate::registry::api::post("/api/esocial/medias/conferir", &input).await;
                if self.report_generation.is_disposed() || self.report_generation.get_untracked() != generation { return; }
                self.busy.set(false);
                match response {
                    Ok(batch) => {
                        self.applied_configuration.set(input.configuracao);
                        self.apply_result(input.janela, batch, reset);
                    },
                    Err(error) => self.error.set(Some(error)),
                }
            });
        }
    }

    fn apply_result(self, applied: Window, report: Batch, reset: bool) {
        let mut edits = if reset {
            BTreeMap::new()
        } else {
            self.edits.get_untracked()
        };
        for row in &report.vinculos {
            edits
                .entry(row.vinculo.vinculo)
                .or_insert_with(|| Edit::from_review(row));
        }
        let active = self.expanded.get_untracked();
        if !report
            .vinculos
            .iter()
            .any(|row| Some(row.vinculo.vinculo) == active)
        {
            self.expanded
                .set(report.vinculos.first().map(|row| row.vinculo.vinculo));
        }
        self.edits.set(edits);
        self.applied.set(Some(applied));
        self.report.set(Some(report));
    }

    pub fn rebase(self, id: i64, stored: Versioned) {
        browser_only! {
            if window_confirm("Usar a versão mais recente como base e manter suas alterações locais?") {
                self.edits.update(|edits| if let Some(edit) = edits.get_mut(&id) { edit.stored = stored; });
                self.error.set(None);
            }
        }
    }

    pub fn save(self, id: i64) {
        browser_only! {
            if untrack(|| self.stale()) || self.saving.get_untracked() { return; }
            let Some(janela) = self.applied.get_untracked() else { return; };
            let Some(edit) = self.edits.with_untracked(|edits| edits.get(&id).cloned()) else { return; };
            let confirmacao = self.report.with_untracked(|report| report.as_ref().and_then(|batch|
                batch.vinculos.iter().find(|row| row.vinculo.vinculo == id && row.usado == edit.draft)
                .map(|row| row.confirmacao.clone())
            ));
            let input = Save { janela, configuracao: self.applied_configuration.get_untracked(), confirmacao, vinculo: id, versao: edit.stored.versao, estado: edit.draft, justificativa: edit.reason };
            let generation = self.report_generation.get_untracked();
            self.saving.set(true);
            self.error.set(None);
            self.notice.set(None);
            leptos::task::spawn_local(async move {
                let result = crate::registry::api::post::<Versioned>("/api/esocial/medias/revisao", &input).await;
                if self.report_generation.is_disposed() || self.report_generation.get_untracked() != generation { return; }
                self.saving.set(false);
                match result {
                    Ok(version) => {
                        self.edits.update(|edits| if let Some(edit) = edits.get_mut(&id) {
                            edit.stored = version.clone();
                            edit.reason.clear();
                        });
                        self.report.update(|batch| if let Some(row) = batch.as_mut().and_then(|batch|
                            batch.vinculos.iter_mut().find(|row| row.vinculo.vinculo == id)) {
                            row.revisao = version;
                        });
                        self.notice.set(Some("Revisão salva.".into()));
                    }
                    Err(error) => self.error.set(Some(error)),
                }
            });
        }
    }
}

#[cfg(all(feature = "hydrate", target_arch = "wasm32"))]
fn window_confirm(message: &str) -> bool {
    leptos::prelude::window()
        .confirm_with_message(message)
        .unwrap_or(false)
}
