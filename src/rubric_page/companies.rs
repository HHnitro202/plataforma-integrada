use super::rubrics::{flag_label, DefinitionEditor};
use super::*;

#[cfg(all(feature = "hydrate", target_arch = "wasm32"))]
use serde::Serialize;

#[derive(Clone)]
struct PlannedLink {
    assignment: Assignment,
    message: Option<String>,
    saved: bool,
}

pub(super) fn current_month() -> String {
    #[cfg(all(feature = "hydrate", target_arch = "wasm32"))]
    {
        let day = leptos::web_sys::js_sys::Date::new_0();
        format!("{:04}-{:02}", day.get_full_year(), day.get_month() + 1)
    }
    #[cfg(not(all(feature = "hydrate", target_arch = "wasm32")))]
    String::new()
}

pub(super) fn in_effect(assignment: &Assignment, period: &str) -> bool {
    assignment.first.as_str() <= period
        && assignment.last.as_deref().is_none_or(|last| last >= period)
}

#[component]
pub(super) fn CompaniesTab(s: Screen) -> impl IntoView {
    let show_history = RwSignal::new(false);
    view! {
        <section class="rubric-tab-panel" aria-label="Empresas vinculadas">
            <div class="section-head">
                <div><h2>"Empresas vinculadas"</h2><p class="rubric-note">"Associe as empresas que usam este sistema de folha."</p></div>
                <button type="button" class="primary" on:click=move |_|s.open(Panel::Companies)>"Vincular empresas"</button>
            </div>
            <Show when=move ||s.panel.get()==Panel::Companies><LinkCompanies s/></Show>
            <Show when=move ||s.panel.get()==Panel::CompanyDetails><CompanyDetails s/></Show>
            <Show when=move ||s.panel.get()==Panel::Definition><DefinitionEditor s/></Show>
            <Show when=move ||s.links.with(|data|data.assignments.iter().all(|item|!in_effect(item,&current_month())))
                    && !show_history.get() && s.panel.get()==Panel::None>
                <EmptyState title="Nenhuma empresa vinculada" detail="Vincule uma ou mais empresas para aplicar este catálogo às consultas de remuneração."/>
            </Show>
            <Show when=move ||s.links.with(|data|data.assignments.iter().any(|item|!in_effect(item,&current_month())))>
                <label class="rubric-check"><input type="checkbox" prop:checked=move ||show_history.get()
                    on:change=move |e|show_history.set(event_target_checked(&e))/>" Mostrar vínculos fora da vigência"</label>
            </Show>
            <Show when=move ||s.links.with(|data|data.assignments.iter().any(|item|show_history.get() || in_effect(item,&current_month())))>
                <div class="payroll-table-wrap" tabindex="0" role="region" aria-label="Empresas do catálogo"><table class="payroll-table rubric-table">
                    <thead><tr><th scope="col">"Empresa"</th><th scope="col">"Perfil de cálculo"</th><th scope="col">"Situação"</th><th scope="col">"Ação"</th></tr></thead>
                    <tbody>{move ||s.links.with(|links|{
                        let month=current_month();
                        links.assignments.iter().filter(|a|show_history.get() || in_effect(a,&month)).cloned().map(|a|{
                            let status = if month<a.first {"Programado"} else if a.last.as_ref().is_some_and(|last|last < &month) {"Encerrado"} else {"Vinculada"};
                            let company = s.company_name(a.company_id);
                            let profile = s.profile_name(a.profile_id);
                            view!{<tr><th scope="row">{company}</th><td>{profile}</td>
                                <td><span class="status-pill" data-status=if status=="Vinculada" {"completed"} else {""}>{status}</span></td>
                                <td><button type="button" class="registry-secondary rubric-row-action" on:click=move |_|{
                                    s.company.set(a.company_id);s.focus_assignment.set(Some(a.clone()));
                                    s.rules.set(CompanyRules::default());s.open(Panel::CompanyDetails);
                                    browser_only!{s.task(async move {s.company_rules().await});}
                                }>"Configurar"</button></td></tr>}
                        }).collect_view()
                    })}</tbody>
                </table></div>
            </Show>
        </section>
    }
}

#[component]
fn LinkCompanies(s: Screen) -> impl IntoView {
    let selection = RwSignal::new(BTreeSet::<i64>::new());
    let plan = RwSignal::new(Vec::<PlannedLink>::new());
    let filter = RwSignal::new(String::new());
    let advanced = RwSignal::new(false);
    let dates = RwSignal::new((String::new(), String::new()));
    let profile = RwSignal::new(s.profile.get_untracked());
    view! {
        <section class="payroll-card rubric-editor" id="rubric-focused">
            <h3>"Vincular empresas"</h3>
            <Show when=move ||plan.with(Vec::is_empty)>
                <form on:submit=move |event|{
                    event.prevent_default();
                    browser_only!{
                        s.task(async move {
                            #[derive(Serialize)]
                            struct Company { company_id: i64 }
                            let ids = selection.get_untracked();
                            let (start, end) = dates.get_untracked();
                            let profile_id = profile.get_untracked();
                            let catalog_id = s.catalog.get_untracked();
                            let mut rows = Vec::with_capacity(ids.len());
                            for company_id in ids {
                                let first = if start.is_empty() {
                                    let months: Vec<String> = api::post("/api/esocial/consulta/competencias",&Company{company_id}).await?;
                                    months.into_iter().next().unwrap_or_else(current_month)
                                } else { start.clone() };
                                let last = (!end.is_empty()).then(||end.clone());
                                if last.as_ref().is_some_and(|last| last<&first) {
                                    return Err("O fim do vínculo deve ser igual ou posterior ao início.".into());
                                }
                                let existing: CompanyRules = api::get(&format!("/api/esocial/rubricas/empresas/{company_id}")).await?;
                                let overlaps = existing.assignments.iter().any(|a| {
                                    last.as_ref().is_none_or(|last|&a.first<=last)
                                        && a.last.as_ref().is_none_or(|last|&first<=last)
                                });
                                let message = overlaps.then(||"Já existe um vínculo neste período. Revise a vigência em Configurar.".into());
                                rows.push(PlannedLink { assignment: Assignment {company_id,catalog_id,profile_id,first,last},
                                    message, saved:false });
                            }
                            if !plan.is_disposed() {plan.set(rows);}
                            Ok(())
                        });
                    }
                }>
                    <div class="rubric-toolbar rubric-filters">
                        <label class="payroll-field">"Perfil para as empresas"
                            <select on:change=move |e|profile.set(event_target_value(&e).parse().unwrap_or(0))>
                                {move ||s.options.get().profiles.into_iter().map(|p|view!{
                                    <option value=p.id.to_string() prop:selected=move ||profile.get()==p.id>{p.name}</option>
                                }).collect_view()}
                            </select>
                        </label>
                        <label class="payroll-field">"Buscar empresas"<input type="search" maxlength="300"
                            placeholder="Nome da empresa" on:input=move |e|filter.set(event_target_value(&e))/></label>
                    </div>
                    <div class="rubric-company-options" role="group" aria-label="Selecionar empresas">
                        {move ||{
                            let q=filter.get().trim().to_lowercase();
                            let list=s.companies.get().into_iter().filter(|c|c.name.to_lowercase().contains(&q)).collect::<Vec<_>>();
                            if list.is_empty(){return view!{<p class="rubric-note">"Nenhuma empresa encontrada."</p>}.into_any();}
                            list.into_iter().map(|c|view!{<label class="rubric-check">
                                <input type="checkbox" prop:checked=move ||selection.with(|ids|ids.contains(&c.id))
                                    on:change=move |e|selection.update(|ids|{
                                        if event_target_checked(&e) {ids.insert(c.id);} else {ids.remove(&c.id);}
                                    })/>{c.name}
                            </label>}).collect_view().into_any()
                        }}
                    </div>
                    <p class="payroll-help">"A vigência começa na primeira competência com remuneração. Para empresas sem remuneração, começa no mês atual."</p>
                    <button type="button" class="registry-secondary" aria-expanded=move ||advanced.get().to_string()
                        on:click=move |_|{
                            if advanced.get_untracked() {dates.set((String::new(),String::new()));}
                            advanced.update(|value|*value=!*value);
                        }>{move ||if advanced.get() {"Usar vigência automática"} else {"Definir outra vigência"}}</button>
                    <Show when=move ||advanced.get()>
                        <div class="payroll-fields rubric-advanced">
                            <label class="payroll-field">"Início da associação"<input type="month" required
                                prop:value=move ||dates.with(|d|d.0.clone()) on:input=move |e|dates.update(|d|d.0=event_target_value(&e))/></label>
                            <label class="payroll-field">"Fim da associação"<input type="month"
                                prop:value=move ||dates.with(|d|d.1.clone()) on:input=move |e|dates.update(|d|d.1=event_target_value(&e))/></label>
                        </div>
                    </Show>
                    <div class="rubric-toolbar">
                        <button type="submit" class="primary" disabled=move ||profile.get()==0 || selection.with(BTreeSet::is_empty)>"Revisar vínculos"</button>
                        <button type="button" class="registry-secondary" on:click=move |_|s.open(Panel::None)>"Cancelar"</button>
                        <span class="rubric-note">{move ||selection.with(|ids| if ids.len()==1 {"1 empresa selecionada".into()} else {format!("{} empresas selecionadas",ids.len())})}</span>
                    </div>
                </form>
            </Show>
            <Show when=move ||!plan.with(Vec::is_empty)>
                <h4>"Confira a vigência antes de confirmar"</h4>
                <div class="payroll-table-wrap" tabindex="0" role="region" aria-label="Revisão dos vínculos"><table class="payroll-table rubric-table">
                    <thead><tr><th>"Empresa"</th><th>"Perfil"</th><th>"Vigência"</th><th>"Situação"</th></tr></thead>
                    <tbody>{move ||plan.get().into_iter().map(|row|view!{<tr>
                        <th>{s.company_name(row.assignment.company_id)}</th>
                        <td>{s.profile_name(row.assignment.profile_id)}</td>
                        <td>{span(&row.assignment.first,row.assignment.last.as_deref())}</td>
                        <td class="rubric-description">{row.message.unwrap_or_else(||if row.saved {"Vinculada".into()} else {"Pronta para vincular".into()})}</td>
                    </tr>}).collect_view()}</tbody>
                </table></div>
                <div class="rubric-toolbar">
                    <button type="button" class="primary" disabled=move ||!plan.with(|rows|rows.iter().any(|row|!row.saved && row.message.is_none()))
                        on:click=move |_|{browser_only!{
                            s.task(async move {
                                let rows=plan.get_untracked();
                                let mut added=0;
                                let mut failed=0;
                                for (index,row) in rows.into_iter().enumerate() {
                                    if row.saved || row.message.is_some() { continue; }
                                    let id=row.assignment.company_id;
                                    let response=api::post::<()>(&format!("/api/esocial/rubricas/empresas/{id}"),&row.assignment).await;
                                    if plan.is_disposed() { return Ok(()); }
                                    match response {
                                        Ok(()) => {added+=1; plan.update(|plan|plan[index].saved=true);}
                                        Err(error) => {failed+=1; plan.update(|plan|plan[index].message=Some(error));}
                                    }
                                }
                                s.links().await?;
                                if s.panel.is_disposed(){return Ok(());}
                                let complete=plan.with_untracked(|rows|rows.iter().all(|row|row.saved));
                                if complete {s.panel.set(Panel::None);}
                                if added>0 {
                                    let message=if added==1 {"1 empresa vinculada.".into()} else {format!("{added} empresas vinculadas.")};
                                    s.message.set(Some((true,message)));
                                }
                                if failed>0 {return Err("Alguns vínculos não foram salvos. Confira as mensagens por empresa.".into());}
                                Ok(())
                            });
                        }}>"Confirmar vínculos"</button>
                    <button type="button" class="registry-secondary" on:click=move |_|plan.set(Vec::new())>"Voltar à seleção"</button>
                    <button type="button" class="registry-secondary" on:click=move |_|s.open(Panel::None)>"Fechar"</button>
                </div>
            </Show>
        </section>
    }
}

#[component]
fn CompanyDetails(s: Screen) -> impl IntoView {
    let last = RwSignal::new(s.focus_assignment.with_untracked(|value| {
        value
            .as_ref()
            .and_then(|a| a.last.clone())
            .unwrap_or_default()
    }));
    Effect::new(move |_| {
        last.set(s.focus_assignment.with(|value| {
            value
                .as_ref()
                .and_then(|a| a.last.clone())
                .unwrap_or_default()
        }))
    });
    view! {
        <section class="payroll-card rubric-editor" id="rubric-focused">
            <div class="section-head"><h3>{move ||s.company_name(s.company.get())}</h3>
                <button type="button" class="registry-secondary" on:click=move |_|s.open(Panel::None)>"Fechar"</button></div>
            <h4>"Vigência do vínculo"</h4>
            <p class="payroll-help">"Para trocar de catálogo ou perfil a partir de outra competência, encerre este vínculo e crie o seguinte."</p>
            <form class="rubric-toolbar" on:submit=move |event|{
                event.prevent_default();
                browser_only!{
                    s.task(async move {
                        if let Some(mut assignment)=s.focus_assignment.get_untracked() {
                            let end=last.get_untracked();
                            assignment.last=(!end.is_empty()).then_some(end);
                            api::post::<()>(&format!("/api/esocial/rubricas/empresas/{}",assignment.company_id),&assignment).await?;
                            if s.focus_assignment.is_disposed() {return Ok(());}
                            s.focus_assignment.set(Some(assignment));
                            s.links().await?;
                            s.message.set(Some((true,"Vigência atualizada.".into())));
                        }
                        Ok(())
                    });
                }
            }>
                <div class="rubric-note">{move ||s.focus_assignment.with(|a|a.as_ref().map(|a|format!("{} · Início em {}",s.profile_name(a.profile_id),a.first)))}</div>
                <label class="payroll-field">"Fim da associação"<input type="month"
                   prop:value=move ||last.get() on:input=move |e|last.set(event_target_value(&e))/></label>
                <button type="submit" class="primary">"Salvar vigência"</button>
            </form>
            <div class="section-head rubric-advanced"><h4>"Exceções da empresa"</h4>
                <button type="button" class="registry-secondary" on:click=move |_|s.edit(Edit::Exception,
                    Definition{active:true,..Definition::default()},Some(Switches{include_value:false,count_hours:false}))>"Nova exceção"</button>
            </div>
            <Show when=move ||s.rules.with(|data|data.exceptions.is_empty())><p class="rubric-note">"Nenhuma exceção cadastrada."</p></Show>
            <ul class="rubric-exceptions">{move ||s.rules.get().exceptions.into_iter().map(|item|{
                let d=&item.definition;
                let label=format!("{} · {} · {} · {}",d.code,d.description,span(&d.first,d.last.as_deref()),flag_label(item.switches));
                view!{<li><span>{label}</span><button type="button" class="registry-secondary rubric-row-action"
                    on:click=move |_|s.edit(Edit::Exception,item.definition.clone(),item.switches)>"Editar exceção"</button></li>}
            }).collect_view()}</ul>
        </section>
    }
}
