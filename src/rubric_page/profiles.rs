use super::rubrics::{flag_label, matches_search, sort_by_code};
use super::*;

const EXCLUDED: Switches = Switches {
    include_value: false,
    count_hours: false,
};

fn current(s: Screen, id: i64, original: Option<Switches>) -> Option<Switches> {
    s.draft
        .with(|changes| changes.get(&id).copied())
        .or(original)
}

fn change(s: Screen, id: i64, original: Option<Switches>, apply: impl FnOnce(&mut Switches)) {
    let mut flags = s
        .draft
        .with_untracked(|draft| draft.get(&id).copied())
        .or(original)
        .unwrap_or(EXCLUDED);
    apply(&mut flags);
    s.draft.update(|draft| {
        if Some(flags) == original {
            draft.remove(&id);
        } else {
            draft.insert(id, flags);
        }
    });
}

#[cfg(all(feature = "hydrate", target_arch = "wasm32"))]
async fn save(s: Screen) -> Result<(), String> {
    let catalog = s.catalog.get_untracked();
    let profile = s.profile.get_untracked();
    let drafts = s.draft.get_untracked();
    let requests: Vec<_> = s
        .rows
        .get_untracked()
        .into_iter()
        .filter_map(|row| {
            let id = row.definition.id?;
            let flags = drafts.get(&id).copied()?;
            Some((id, row.definition, flags))
        })
        .collect();
    let mut failed = Vec::new();
    for (id, definition, flags) in requests {
        let badge = definition.code.clone();
        let result = api::post::<i64>(
            &format!("/api/esocial/rubricas/catalogos/{catalog}"),
            &SaveDefinition {
                definition,
                profile_id: Some(profile),
                switches: Some(flags),
            },
        )
        .await;
        if s.draft.is_disposed() {
            return Ok(());
        }
        match result {
            Ok(_) => {
                s.draft.update(|draft| {
                    draft.remove(&id);
                });
                s.rows.update(|rows| {
                    if let Some(row) = rows.iter_mut().find(|row| row.definition.id == Some(id)) {
                        row.switches = Some(flags);
                        row.definition.revision =
                            row.definition.revision.map(|revision| revision + 1);
                    }
                });
            }
            Err(error) => failed.push(format!("{badge}: {error}")),
        }
    }
    s.rows().await?;
    s.links().await?;
    if s.message.is_disposed() {
        return Ok(());
    }
    if failed.is_empty() {
        s.message.set(Some((true, "Perfil salvo.".into())));
        Ok(())
    } else {
        Err(format!(
            "Algumas regras continuam pendentes. {}",
            failed.join(" ")
        ))
    }
}

#[component]
pub(super) fn ProfilesTab(s: Screen) -> impl IntoView {
    view! {<section class="rubric-tab-panel" aria-label="Perfis de cálculo">
        <div class="section-head">
            <div><h2>"Perfis de cálculo"</h2><p class="rubric-note">"Escolha separadamente quais rubricas entram no valor e nas horas."</p></div>
            <button type="button" class="registry-secondary" disabled=move ||!s.draft.with(BTreeMap::is_empty)
                on:click=move |_|s.open(Panel::Profile)>"Novo perfil"</button>
        </div>
        <Show when=move ||s.panel.get()==Panel::Profile><NameForm s catalog=false/></Show>
        <div class="rubric-toolbar rubric-filters rubric-profile-picker">
            <label class="payroll-field">"Perfil selecionado"
                <select disabled=move ||!s.draft.with(BTreeMap::is_empty)
                    on:change=move |e|{
                        s.profile.set(event_target_value(&e).parse().unwrap_or(0));
                        s.selected.set(BTreeSet::new());
                        browser_only!{s.task(async move {s.rows().await});}
                    }>
                    {move ||s.options.get().profiles.into_iter().map(|p|view!{
                        <option value=p.id.to_string() prop:selected=move ||s.profile.get()==p.id>{p.name}</option>
                    }).collect_view()}
                </select>
            </label>
        </div>
        <Show when=move ||s.rows.with(Vec::is_empty)>
            <EmptyState title="Cadastre as rubricas do catálogo" detail="Depois de cadastrar as rubricas, você poderá escolher quais itens entram no cálculo.">
                <button type="button" class="registry-secondary" on:click=move |_|s.tab(Workspace::Rubrics)>"Ir para rubricas"</button>
            </EmptyState>
        </Show>
        <Show when=move ||!s.rows.with(Vec::is_empty)><ProfileTable s/></Show>
    </section>}
}

#[component]
fn ProfileTable(s: Screen) -> impl IntoView {
    let search = RwSignal::new(String::new());
    let filter = RwSignal::new(String::new());
    let bulk = RwSignal::new(String::new());
    let page = RwSignal::new(0usize);
    let rows = Memo::new(move |_| {
        let query = search.get().trim().to_lowercase();
        let filter = filter.get();
        let mut matching = s
            .rows
            .get()
            .into_iter()
            .filter(|row| {
                let id = row.definition.id.unwrap_or_default();
                if id <= 0 || !matches_search(&row.definition, &query) {
                    return false;
                }
                match filter.as_str() {
                    "pending" => s.draft.with(|map| map.contains_key(&id)),
                    "missing" => current(s, id, row.switches).is_none(),
                    "defined" => current(s, id, row.switches).is_some(),
                    _ => true,
                }
            })
            .collect::<Vec<_>>();
        matching.sort_by(|a, b| sort_by_code(&a.definition, &b.definition));
        matching
    });

    view! {
        <div class="rubric-toolbar rubric-statusbar">
            <p role="status" class="rubric-note">
                {move ||s.draft.with(|map| if map.is_empty() {"Nenhuma alteração pendente.".into()}
                    else {if map.len()==1 {"1 regra com alterações não salvas.".into()} else {format!("{} regras com alterações não salvas.",map.len())}})}
            </p>
            <button type="button" class="registry-secondary" disabled=move ||s.draft.with(BTreeMap::is_empty)
                on:click=move |_|{s.draft.set(BTreeMap::new());s.message.set(None);}>"Descartar alterações"</button>
            <button type="button" class="primary" disabled=move || s.profile.get()==0 || s.draft.with(BTreeMap::is_empty)
                on:click=move |_|{browser_only!{s.task(async move {save(s).await});}}>"Salvar perfil"</button>
        </div>
        <div class="rubric-toolbar rubric-filters">
            <label class="payroll-field">"Buscar no perfil"
                <input type="search" placeholder="Código, descrição ou natureza" maxlength="300"
                    on:input=move |event|{search.set(event_target_value(&event));page.set(0);}/>
            </label>
            <label class="payroll-field">"Mostrar"
                <select on:change=move |e|{filter.set(event_target_value(&e));page.set(0);}>
                    <option value="">"Todas as rubricas"</option>
                    <option value="defined">"Com regra"</option><option value="missing">"Sem regra"</option>
                    <option value="pending">"Com alterações"</option>
                </select>
            </label>
        </div>
        <div class="rubric-toolbar rubric-bulk">
            <label class="rubric-check"><input type="checkbox"
                prop:checked=move ||rows.with(|rows|!rows.is_empty() && rows.iter().all(|r|s.selected.with(|ids|ids.contains(&r.definition.id.unwrap_or_default()))))
                on:change=move |event| {
                    let checked=event_target_checked(&event);
                    s.selected.update(|set|rows.with(|rows|for id in rows.iter().filter_map(|r|r.definition.id) {
                        if checked {set.insert(id);} else {set.remove(&id);}
                    }));
                }/>" Selecionar resultados"</label>
            <span class="rubric-note">{move ||s.selected.with(|ids| if ids.len()==1 {"1 selecionada".into()} else {format!("{} selecionadas",ids.len())})}</span>
            <label class="payroll-field">"Ação para selecionadas"
                <select on:change=move |e|bulk.set(event_target_value(&e))>
                    <option value="">"Escolher ação"</option><option value="value-on">"Incluir valor"</option>
                    <option value="value-off">"Retirar valor"</option><option value="hours-on">"Contar horas"</option>
                    <option value="hours-off">"Retirar horas"</option><option value="exclude">"Excluir do cálculo"</option>
                </select>
            </label>
            <button type="button" class="registry-secondary" disabled=move ||bulk.with(String::is_empty) || s.selected.with(BTreeSet::is_empty)
                on:click=move |_| {
                    let intent=bulk.get_untracked();
                    let selected=s.selected.get_untracked();
                    s.rows.with_untracked(|rows|for row in rows {
                        if let Some(id)=row.definition.id.filter(|id|selected.contains(id)) {
                            change(s,id,row.switches,|flags|match intent.as_str() {
                                "value-on"=>flags.include_value=true,"value-off"=>flags.include_value=false,
                                "hours-on"=>flags.count_hours=true,"hours-off"=>flags.count_hours=false,
                                "exclude"=>*flags=EXCLUDED,_=>{}
                            });
                        }
                    });
                }>"Aplicar seleção"</button>
        </div>
        <div class="payroll-table-wrap" tabindex="0" role="region" aria-label="Inclusões do perfil"><table class="payroll-table rubric-table rubric-profile-table">
            <thead><tr><th scope="col">"Selecionar"</th><th scope="col">"Código"</th><th scope="col">"Descrição"</th>
                <th scope="col">"Incluir valor"</th><th scope="col">"Contar horas"</th><th scope="col">"Situação"</th></tr></thead>
            <tbody>{move ||rows.with(|rows|rows.iter().skip(page.get()*25).take(25).cloned().map(|row|{
                let id=row.definition.id.unwrap_or_default();
                let saved=row.switches;
                let code=row.definition.code.clone();
                let money_label=format!("Incluir valor · {code}");
                let hours_label=format!("Contar horas · {code}");
                view!{<tr class:rubric-dirty=move ||s.draft.with(|d|d.contains_key(&id))>
                    <td><input type="checkbox" aria-label=format!("Selecionar rubrica {code}")
                        prop:checked=move ||s.selected.with(|ids|ids.contains(&id)) on:change=move |e|s.selected.update(|ids|{
                            if event_target_checked(&e) {ids.insert(id);} else {ids.remove(&id);}
                        })/></td>
                    <th scope="row">{row.definition.code}{(!row.definition.table.is_empty()).then(||view!{<small class="rubric-note">{row.definition.table}</small>})}</th>
                    <td class="rubric-description">{row.definition.description}{(!row.definition.active).then_some(" · Inativa")}</td>
                    <td class="rubric-switch"><input type="checkbox" aria-label=money_label
                        prop:checked=move ||current(s,id,saved).is_some_and(|flags|flags.include_value)
                        on:change=move |e|change(s,id,saved,|flags|flags.include_value=event_target_checked(&e))/></td>
                    <td class="rubric-switch"><input type="checkbox" aria-label=hours_label
                        prop:checked=move ||current(s,id,saved).is_some_and(|flags|flags.count_hours)
                        on:change=move |e|change(s,id,saved,|flags|flags.count_hours=event_target_checked(&e))/></td>
                    <td><span class="status-pill" data-status=move ||if s.draft.with(|map|map.contains_key(&id)) {"pending"} else if saved.is_some() {"completed"} else {""}>
                        {move ||if s.draft.with(|map|map.contains_key(&id)) {"Não salva"} else {flag_label(saved)}}</span></td>
                </tr>}
            }).collect_view())}</tbody>
        </table></div>
        <Show when=move ||rows.with(Vec::is_empty)><p class="rubric-note">"Nenhuma rubrica corresponde aos filtros."</p></Show>
        <Show when=move || { rows.with(Vec::len)>25 }>
            <div class="rubric-toolbar rubric-pagination">
                <button type="button" class="registry-secondary" disabled=move ||page.get()==0
                    on:click=move |_|page.update(|i|*i=i.saturating_sub(1))>"Anterior"</button>
                <span>{move ||format!("Página {} de {}",page.get()+1,rows.with(Vec::len).div_ceil(25))}</span>
                <button type="button" class="registry-secondary" disabled=move || { (page.get()+1)*25>=rows.with(Vec::len) }
                    on:click=move |_|page.update(|i|*i+=1)>"Próxima"</button>
            </div>
        </Show>
    }
}
