use super::state::PageState;
use leptos::prelude::*;
use module_esocial::{model::Decimal, payroll_review::*};

#[component]
pub(super) fn ReviewResults(state: PageState) -> impl IntoView {
    view! {
        {move || state.report.get().map(|review| {
            let writable = review.pode_salvar;
            view! {
                <section class="payroll-result" aria-labelledby="averages-result">
                    <h2 id="averages-result">"Conferência por vínculo"</h2>
                    <Show when=move || state.stale()>
                        <p class="notice" role="status">"Os filtros mudaram. Consulte novamente para atualizar estes resultados."</p>
                    </Show>
                    {(!writable).then(|| view! { <p class="notice">"Você pode consultar e simular. Esta conta não pode salvar revisões nesta empresa."</p> })}
                    <div class="payroll-table-wrap" role="region" tabindex="0" aria-label="Resultados por vínculo">
                        <table class="payroll-table averages-results">
                            <thead><tr><th scope="col">"Vínculo"</th><th scope="col">"Incluídas"</th>
                                <th scope="col">"Divisor"</th><th scope="col">"Média em R$"</th><th scope="col">"Média em horas"</th>
                                <th scope="col">"Competências"</th></tr></thead>
                            <tbody>{review.vinculos.into_iter().map(|review| {
                                let id = review.vinculo.vinculo;
                                view! {
                                    <tr><th scope="row">{review.vinculo.nome}
                                        <small class="payroll-partial">{review.vinculo.matricula.unwrap_or_else(|| format!("Sem matrícula · vínculo {id}"))}</small>
                                    </th>
                                    <td>{review.calculo.incluidas}</td><td>{number(review.calculo.divisor)}</td>
                                    <td>{amount(review.calculo.media_valor)}</td><td>{amount(review.calculo.media_horas)}</td>
                                    <td><button class="registry-secondary" type="button"
                                        aria-pressed=move || state.expanded.get() == Some(id)
                                        on:click=move |_| state.expanded.set(Some(id))>"Conferir"</button></td></tr>
                                }
                            }).collect_view()}</tbody>
                        </table>
                    </div>
                    <ActiveReview state/>
                </section>
            }
        })}
    }.into_any()
}

#[component]
fn ActiveReview(state: PageState) -> impl IntoView {
    view! {
        {move || {
            let id = state.expanded.get()?;
            let (row, writable) = state.report.with(|report| report.as_ref().and_then(|batch|
                batch.vinculos.iter().find(|row| row.vinculo.vinculo == id).cloned().map(|row| (row, batch.pode_salvar))
            ))?;
            Some(view! { <ReviewDetail state row writable/> })
        }}
    }.into_any()
}

#[component]
fn ReviewDetail(state: PageState, row: LinkReview, writable: bool) -> impl IntoView {
    let id = row.vinculo.vinculo;
    let title = row.vinculo.matricula.as_ref().map_or_else(
        || format!("{} · vínculo {id}", row.vinculo.nome),
        |matricula| format!("{} · {matricula}", row.vinculo.nome),
    );
    let used = StoredValue::new(row.usado.clone());
    let recalculation_needed = move || {
        state.edits.with(|edits| {
            edits.get(&id).is_some_and(|edit| {
                used.with_value(|previous| &edit.draft != previous) || edit.fixed_is_invalid()
            })
        })
    };
    let calc = row.calculo;
    let include_candidates = calc
        .competencias
        .iter()
        .filter(|m| m.candidata)
        .map(|m| m.competencia.clone())
        .collect::<Vec<_>>();
    let enable_save = move || {
        writable
            && !state.stale()
            && !state.busy.get()
            && !state.saving.get()
            && !recalculation_needed()
            && state.edits.with(|edits| {
                edits
                    .get(&id)
                    .is_some_and(|edit| edit.changed() && !edit.reason.trim().is_empty())
            })
    };
    view! {
        <section class="payroll-result averages-detail" aria-label="Detalhe do vínculo">
            <h3>{title}</h3>
            <PeriodsOverview state periods=row.periodos/>
            <div class="payroll-actions">
                <button type="button" class="registry-secondary" disabled=move || state.stale() || state.busy.get() || state.saving.get()
                    on:click=move |_| state.edits.update(|edits| if let Some(edit) = edits.get_mut(&id) {
                        for month in &include_candidates {
                            edit.draft.competencias.entry(month.clone()).or_insert(Decision::Incluir);
                        }
                    })>"Incluir candidatas sem decisão"</button>
            </div>
            <MonthTable state id months=calc.competencias/>
            <fieldset class="payroll-card averages-method">
                <legend>"Divisor e resultado"</legend>
                <MethodInput state id/>
                <dl class="payroll-totals">
                    <div><dt>"Numerador em R$"</dt><dd>{amount(Some(calc.numerador_valor))}</dd></div>
                    <div><dt>"Numerador em horas"</dt><dd>{amount(Some(calc.numerador_horas))}</dd></div>
                    <div><dt>"Divisor aplicado"</dt><dd>{number(calc.divisor)}</dd></div>
                    <div><dt>"Competências incluídas"</dt><dd>{calc.incluidas}</dd></div>
                </dl>
                <div class="averages-means">
                    <p><strong>"Média em R$ "</strong>{amount(calc.media_valor)}</p>
                    <p><strong>"Média em horas "</strong>{amount(calc.media_horas)}</p>
                </div>
                {calc.aviso.map(|message| view! { <p class="notice">{message}</p> })}
                {calc.aviso_horas.map(|message| view! { <p class="notice">{message}</p> })}
                <Show when=recalculation_needed>
                    <p role="status">"O resultado exibido corresponde à última conferência. Recalcule para atualizar."</p>
                </Show>
                <div class="payroll-actions">
                    <button class="registry-secondary" type="button" disabled=move || state.stale() || state.busy.get() || state.saving.get()
                        on:click=move |_| state.consult(false)>"Recalcular"</button>
                    <Show when=move || writable>
                        <button type="button" class="registry-secondary" disabled=move || state.busy.get() || state.saving.get() || state.stale()
                            on:click=move |_| state.consult(true)>"Recarregar revisão salva"</button>
                    </Show>
                </div>
            </fieldset>
            <Show when=move || writable>
                <div class="payroll-card averages-save">
                    <Show when=move || state.edits.with(|edits| edits.get(&id).is_some_and(|edit| edit.changed()))>
                        <p role="status">"Rascunho com alterações sem salvar."</p>
                    </Show>
                    <label class="payroll-field">"Justificativa das alterações"
                        <textarea rows="2" maxlength="1000"
                            prop:value=move || state.edits.with(|edits| edits.get(&id).map(|edit| edit.reason.clone()).unwrap_or_default())
                            on:input=move |event| state.edits.update(|edits| if let Some(edit) = edits.get_mut(&id) { edit.reason = event_target_value(&event); })></textarea>
                    </label>
                    <div class="payroll-actions">
                        <button type="button" class="primary" disabled=move || !enable_save() on:click=move |_| state.save(id)>"Salvar revisão"</button>
                        <span role="status">{move || if state.saving.get() { Some("Salvando revisão…".into()) } else { state.notice.get() }}</span>
                    </div>
                    {move || state.edits.with(|edits| edits.get(&id).and_then(|edit| edit.stored.justificativa.clone()))
                        .map(|text| view! { <p class="payroll-help">"Última justificativa registrada: "{text}</p> })}
                    {move || state.error.get().map(|message| view! { <p role="alert" class="payroll-error">{message}</p> })}
                </div>
            </Show>
        </section>
    }.into_any()
}

#[component]
fn MonthTable(state: PageState, id: i64, months: Vec<Month>) -> impl IntoView {
    view! {
        <div class="payroll-table-wrap" role="region" tabindex="0" aria-label="Competências do vínculo">
            <table class="payroll-table averages-months">
                <thead><tr><th scope="col">"Competência"</th><th scope="col">"Cobertura"</th><th scope="col">"Férias"</th>
                    <th scope="col">"Base em R$"</th><th scope="col">"Horas da base"</th><th scope="col">"Ocorrência"</th><th scope="col">"Decisão"</th></tr></thead>
                <tbody>{months.into_iter().map(|month| view! { <MonthRow state id month/> }).collect_view()}</tbody>
            </table>
        </div>
    }.into_any()
}

#[component]
fn MonthRow(state: PageState, id: i64, month: Month) -> impl IntoView {
    let key = StoredValue::new(month.competencia.clone());
    let change = month.competencia.clone();
    let field_label = format!("Decisão para {}", month.competencia);
    let current = move || {
        state.edits.with(|edits| {
            match edits
                .get(&id)
                .and_then(|edit| key.with_value(|key| edit.draft.competencias.get(key).copied()))
            {
                Some(Decision::Incluir) => "incluir",
                Some(Decision::Excluir) => "excluir",
                None => "",
            }
        })
    };
    let pending = month.rubricas_pendentes;
    let days = match (
        month.dias_outros_afastamentos,
        month.dias_afastamento_indeterminado,
    ) {
        (0, 0) => None,
        (other, uncertain) => Some(format!(
            "{other} dias de outros afastamentos e {uncertain} indeterminados"
        )),
    };
    view! {
        <tr>
            <th scope="row">{month.competencia}<small class="payroll-partial">{format!("{} dias na janela", month.dias_na_janela)}</small></th>
            <td class="averages-coverage"><strong>{coverage(&month.cobertura)}</strong>
                <small>{if month.candidata { "Candidata" } else if month.fora_da_vigencia { "Fora da vigência" } else { "Requer conferência" }}</small>
                <details><summary>"Evidência"</summary><p>{month.explicacao}</p>{days.map(|text| view! { <p>{text}</p> })}</details>
            </td>
            <td>{month.dias_ferias}</td>
            <td>{amount(month.valor)}
                {(!pending.is_empty()).then(|| view! {
                    <details class="averages-rubrics"><summary>{format!("{} rubricas pendentes",pending.len())}</summary>
                        <ul>{pending.into_iter().map(|item| view! { <li>{item}</li> }).collect_view()}</ul>
                    </details>
                })}
            </td>
            <td>{amount(month.horas)}</td><td>{month.ocorrencia}</td>
            <td><select aria-label=field_label disabled=move || state.stale() || state.busy.get() || state.saving.get()
                prop:value=current on:change=move |event| {
                    let selected = event_target_value(&event);
                    state.edits.update(|edits| if let Some(edit) = edits.get_mut(&id) {
                        match selected.as_str() {
                            "incluir" => { edit.draft.competencias.insert(change.clone(), Decision::Incluir); },
                            "excluir" => { edit.draft.competencias.insert(change.clone(), Decision::Excluir); },
                            _ => { edit.draft.competencias.remove(&change); },
                        }
                    });
                }>
                <option value="" selected=move || current().is_empty()>"Sem decisão"</option>
                <option value="incluir" selected=move || current()=="incluir">"Incluir"</option>
                <option value="excluir" selected=move || current()=="excluir">"Excluir"</option>
            </select></td>
        </tr>
    }.into_any()
}

#[component]
fn MethodInput(state: PageState, id: i64) -> impl IntoView {
    let current = move || {
        state.edits.with(
            |edits| match edits.get(&id).map(|edit| edit.draft.divisor) {
                Some(Divisor::Ocorrencias) => "ocorrencias",
                Some(Divisor::Fixo(_)) => "fixo",
                _ => "elegiveis",
            },
        )
    };
    let disabled = move || state.stale() || state.busy.get() || state.saving.get();
    view! {
        <div class="payroll-fields">
            <label class="payroll-field">"Método de divisor"
                <select prop:value=current disabled=disabled on:change=move |event| {
                    let value = event_target_value(&event);
                    state.edits.update(|edits| if let Some(edit) = edits.get_mut(&id) {
                        edit.draft.divisor = match value.as_str() {
                            "ocorrencias" => Divisor::Ocorrencias,
                            "fixo" => Divisor::Fixo(fixed(&edit.fixed).unwrap_or_default()),
                            _ => Divisor::Elegiveis,
                        };
                    });
                }>
                    <option value="elegiveis" selected=move || current()=="elegiveis">"Competências incluídas e candidatas"</option>
                    <option value="ocorrencias" selected=move || current()=="ocorrencias">"Competências com ocorrência"</option>
                    <option value="fixo" selected=move || current()=="fixo">"Divisor fixo"</option>
                </select>
            </label>
            <Show when=move || current()=="fixo">
                <label class="payroll-field">"Valor do divisor fixo"
                    <input inputmode="decimal" type="text" maxlength="35" disabled=disabled
                        prop:value=move || state.edits.with(|edits| edits.get(&id).map(|edit| edit.fixed.clone()).unwrap_or_default())
                        on:input=move |event| {
                            state.edits.update(|edits| if let Some(edit) = edits.get_mut(&id) {
                                edit.fixed = event_target_value(&event);
                                if let Some(value) = fixed(&edit.fixed) { edit.draft.divisor = Divisor::Fixo(value); }
                            });
                        }/>
                </label>
            </Show>
        </div>
        <p class="payroll-help">"Ocorrência conta o mês incluído quando uma rubrica da base tem valor ou quantidade diferente de zero. O divisor fixo é independente dos meses."</p>
    }.into_any()
}

#[component]
fn PeriodsOverview(state: PageState, periods: Periods) -> impl IntoView {
    let Periods {
        aquisitivo,
        gozo,
        explicacao,
        afastamentos,
    } = periods;
    view! {
        <dl class="payroll-totals averages-periods">
            <div><dt>"Período aquisitivo"</dt><dd>{period_label(aquisitivo)}</dd></div>
            <div><dt>"Gozo de férias"</dt><dd>{period_label(gozo)}</dd></div>
            <div><dt>"Janela de cálculo"</dt><dd>{move || state.applied.with(|window| window.as_ref()
                .map(|window| format!("{} a {}", date(&window.inicio_calculo), date(&window.fim_calculo))))}</dd></div>
        </dl>
        <p class="payroll-help">{explicacao}</p>
        {(!afastamentos.is_empty()).then(|| view! {
            <details><summary>"Afastamentos documentados"</summary>
                <ul>{afastamentos.into_iter().map(|period| {
                    let first = date(&period.inicio);
                    let last = period.fim.as_deref().map(date).unwrap_or_else(|| "fim em revisão".into());
                    let reason = match period.motivo.as_deref() {
                        Some("15") => "Férias".into(),
                        Some(code) => format!("Motivo {code}"),
                        None => "Motivo em revisão".into(),
                    };
                    view! { <li>{format!("{reason} · {first} a {last}")} <details>
                        <summary>"Documentos de origem"</summary>
                        <p>"Início "{period.documento_inicio}</p>{period.documento_fim.map(|hash| view! {<p>"Término "{hash}</p>})}
                    </details></li> }
                }).collect_view()}</ul>
            </details>
        })}
    }.into_any()
}

fn fixed(value: &str) -> Option<Decimal> {
    value
        .trim()
        .replace(',', ".")
        .parse::<Decimal>()
        .ok()
        .filter(|amount| !amount.is_sign_negative())
}

fn number(value: Decimal) -> String {
    value.normalize().to_string().replace('.', ",")
}

fn amount(value: Option<Decimal>) -> String {
    value.map_or_else(|| "—".into(), |value| crate::esocial::number(value, 2))
}

fn coverage(value: &str) -> &'static str {
    match value {
        "remuneracao_existente" => "Remuneração publicada",
        "valor_zero_explicito" => "Zero explícito",
        "sem_remuneracao_publicada_do_vinculo" => "Sem remuneração publicada no vínculo",
        "evidencia_insuficiente_ou_conflitante" => "Evidência insuficiente ou conflitante",
        _ => "Competência sem informação",
    }
}

fn period_label(period: Option<Period>) -> String {
    period.map_or_else(
        || "Sem período confirmado".into(),
        |period| {
            let start = date(&period.inicio);
            let end = period
                .fim
                .as_deref()
                .map(date)
                .unwrap_or_else(|| "fim em revisão".into());
            let note = if period.fim_sugerido {
                " (fim sugerido)"
            } else {
                ""
            };
            format!("{start} a {end}{note}")
        },
    )
}

fn date(input: &str) -> String {
    let parts = input.split('-').collect::<Vec<_>>();
    if let [year, month, day] = parts.as_slice() {
        format!("{day}/{month}/{year}")
    } else {
        input.to_owned()
    }
}
