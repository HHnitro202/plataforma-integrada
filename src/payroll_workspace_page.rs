mod report;
mod state;

use crate::working_company::WorkingCompany;
use leptos::prelude::*;
use module_esocial::{
    consultation::RuleSelection,
    payroll_review::{Purpose, MAX_LINKS},
};
use state::PageState;

#[component]
pub(crate) fn PayrollWorkspace(selection: Signal<RuleSelection>) -> impl IntoView {
    let state = PageState::new(expect_context::<WorkingCompany>(), selection);
    view! {
        <section aria-label="Conferência por vínculo">
            <Show when=move || state.context.active().is_some()
                fallback=move || view! { <p role="status">"Selecione uma empresa de trabalho para consultar vínculos."</p> }>
                <WindowFields state/>
                <LinkSelection state/>
                <div class="payroll-actions">
                    <button type="button" class="primary" disabled=move || state.busy.get() || state.saving.get() || state.selected.with(Vec::is_empty)
                        on:click=move |_| state.consult(false)>"Consultar vínculos"</button>
                    <span role="status">{move || state.busy.get().then_some("Consultando vínculos…")}</span>
                </div>
                <p role="status">{move || state.notice.get()}</p>
                {move || state.error.get().map(|message| view! { <p class="payroll-error" role="alert">{message}</p> })}
                <report::ReviewResults state/>
            </Show>
        </section>
    }.into_any()
}

#[component]
fn WindowFields(state: PageState) -> impl IntoView {
    view! {
        <fieldset class="payroll-card averages-fields">
            <legend>"Períodos da consulta"</legend>
            <div class="payroll-fields">
                <label class="payroll-field">"Finalidade"
                    <select prop:value=move || state.purpose.get().key() on:change=move |event| {
                        state.purpose.set(if event_target_value(&event) == "conferencia_ferias" { Purpose::ConferenciaFerias } else { Purpose::Personalizada });
                    }>
                        <option value="personalizada">"Consulta personalizada"</option>
                        <option value="conferencia_ferias">"Conferência de férias"</option>
                    </select>
                </label>
                <label class="payroll-field">"Data de referência"
                    <input type="date" aria-describedby="ferias-referencia" prop:value=move || state.reference.get() on:input=move |event| state.reference.set(event_target_value(&event))/>
                </label>
                <label class="payroll-field">"Início do cálculo"
                    <input type="date" prop:value=move || state.first.get() on:input=move |event| state.first.set(event_target_value(&event))/>
                </label>
                <label class="payroll-field">"Fim do cálculo"
                    <input type="date" prop:value=move || state.last.get() on:input=move |event| state.last.set(event_target_value(&event))/>
                </label>
            </div>
            <p id="ferias-referencia" class="payroll-help">"A referência procura o gozo de férias que inclui essa data. A janela de cálculo é definida separadamente."</p>
        </fieldset>
    }.into_any()
}

#[component]
fn LinkSelection(state: PageState) -> impl IntoView {
    view! {
        <section class="payroll-result" aria-labelledby="averages-links">
            <h2 id="averages-links">"Vínculos"</h2>
            <div class="averages-selection">
                <div class="payroll-card">
                    <form on:submit=move |event| { event.prevent_default(); state.search(); }>
                        <label class="payroll-field">"Nome ou matrícula"
                            <input type="search" maxlength="120" prop:value=move || state.search.get()
                                on:input=move |event| state.search.set(event_target_value(&event))/>
                        </label>
                        <div class="payroll-actions">
                            <button class="registry-secondary" type="submit" disabled=move || state.searching.get()>"Buscar vínculos"</button>
                        </div>
                    </form>
                    <p role="status">{move || state.searching.get().then_some("Buscando vínculos…")}</p>
                    {move || state.search_error.get().map(|message| view! { <p role="alert" class="payroll-error">{message}</p> })}
                    <LinkChoices state/>
                </div>
                <div class="payroll-card">
                    <h3>{move || match state.selected.with(Vec::len) {
                        1 => "1 vínculo selecionado".into(),
                        count => format!("{count} vínculos selecionados"),
                    }}</h3>
                    <p class="payroll-help">{format!("Até {MAX_LINKS} vínculos por consulta.")}</p>
                    <Show when=move || state.selected.with(Vec::is_empty)>
                        <p>"Adicione os vínculos que deseja conferir."</p>
                    </Show>
                    <ul class="averages-link-list">
                        <For each=move || state.selected.get() key=|choice| choice.vinculo children=move |choice| {
                            let id = choice.vinculo;
                            let name = choice.nome;
                            let mat = choice.matricula;
                            view! {
                                <li>
                                    <span>{name}<small>{mat.unwrap_or_else(|| format!("Sem matrícula · vínculo {id}"))}</small></span>
                                    <button type="button" class="registry-secondary" on:click=move |_| state.remove(id)>"Remover"</button>
                                </li>
                            }
                        }/>
                    </ul>
                </div>
            </div>
        </section>
    }.into_any()
}

#[component]
fn LinkChoices(state: PageState) -> impl IntoView {
    view! {
        {move || state.choices.get().map(|choices| {
            let more = choices.mais;
            let empty = choices.vinculos.is_empty();
            view! {
                {empty.then_some(view! { <p>"Nenhum vínculo encontrado."</p> })}
                <ul class="averages-link-list">
                    {choices.vinculos.into_iter().map(|choice| {
                        let id = choice.vinculo;
                        let nome = choice.nome.clone();
                        let matricula = choice.matricula.clone().unwrap_or_else(|| format!("Sem matrícula · vínculo {id}"));
                        let marked = move || state.selected.with(|rows| rows.iter().any(|row| row.vinculo == id));
                        view! {
                            <li>
                                <span>{nome}<small>{matricula}</small></span>
                                <button type="button" class="registry-secondary" disabled=marked
                                    on:click=move |_| state.add(choice.clone())>{move || if marked() { "Selecionado" } else { "Adicionar" }}</button>
                            </li>
                        }
                    }).collect_view()}
                </ul>
                <div class="payroll-actions">
                    <button type="button" class="registry-secondary" disabled=move || state.choice_page.get() == 0
                        on:click=move |_| state.page(state.choice_page.get_untracked().saturating_sub(1))>"Anterior"</button>
                    <span>{move || format!("Página {}", state.choice_page.get().saturating_add(1))}</span>
                    <button type="button" class="registry-secondary" disabled=!more
                        on:click=move |_| state.page(state.choice_page.get_untracked().saturating_add(1))>"Próxima"</button>
                </div>
            }
        })}
    }.into_any()
}
