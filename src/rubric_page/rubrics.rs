use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Sort {
    Code,
    Description,
    Nature,
    Kind,
    Validity,
    Source,
    Status,
}

impl Sort {
    fn label(self) -> &'static str {
        match self {
            Self::Code => "Código",
            Self::Description => "Descrição",
            Self::Nature => "Natureza",
            Self::Kind => "Tipo",
            Self::Validity => "Vigência",
            Self::Source => "Origem",
            Self::Status => "Situação",
        }
    }

    fn key(self, row: &Definition) -> String {
        match self {
            Self::Code => row.code.clone(),
            Self::Description => row.description.to_lowercase(),
            Self::Nature => row.nature.clone().unwrap_or_default(),
            Self::Kind => row.kind.clone().unwrap_or_default(),
            Self::Validity => row.first.clone(),
            Self::Source => row.provenance.to_lowercase(),
            Self::Status => if row.active { "Ativa" } else { "Inativa" }.into(),
        }
    }
}

pub(super) fn matches_search(row: &Definition, search: &str) -> bool {
    [
        &row.code,
        &row.table,
        &row.description,
        row.nature.as_deref().unwrap_or(""),
    ]
    .iter()
    .any(|text| text.to_lowercase().contains(search))
}

pub(super) fn sort_by_code(left: &Definition, right: &Definition) -> std::cmp::Ordering {
    fn key(code: &str) -> (bool, usize, &str) {
        if !code.is_empty() && code.bytes().all(|byte| byte.is_ascii_digit()) {
            let digits = code.trim_start_matches('0');
            (false, digits.len(), digits)
        } else {
            (true, 0, code)
        }
    }
    (key(&left.code), &left.code, &left.table, &left.first).cmp(&(
        key(&right.code),
        &right.code,
        &right.table,
        &right.first,
    ))
}

#[component]
pub(super) fn RubricsTab(s: Screen) -> impl IntoView {
    view! {
        <section class="rubric-tab-panel" aria-label="Rubricas">
            <div class="section-head">
                <h2>"Rubricas"</h2>
                <div class="rubric-toolbar rubric-rubrics-actions">
                    <button type="button" class="registry-secondary"
                        on:click=move |_|s.open(Panel::Observations)>"Ver observadas no eSocial"</button>
                    <a class="registry-secondary" href="/esocial/rubricas/modelo.csv" download="rubricas.csv">"Baixar modelo"</a>
                    <button type="button" class="registry-secondary"
                        on:click=move |_|s.open(Panel::Import)>"Importar CSV/XLSX"</button>
                    <button type="button" class="primary" on:click=move |_|s.create_definition()>"+ Nova rubrica"</button>
                </div>
            </div>
            <Show when=move ||s.panel.get()==Panel::Definition><DefinitionEditor s/></Show>
            <Show when=move ||s.panel.get()==Panel::Import><ImportPanel s/></Show>
            <Show when=move ||s.panel.get()==Panel::Observations><Observed s/></Show>
            <Show when=move ||s.rows.with(Vec::is_empty) && s.panel.get()==Panel::None>
                <EmptyState title="Nenhuma rubrica neste catálogo" detail="Importe a tabela do seu sistema de folha ou cadastre a primeira rubrica manualmente."/>
            </Show>
            <Show when=move ||!s.rows.with(Vec::is_empty)><CatalogTable s/></Show>
        </section>
    }
}

#[component]
fn CatalogTable(s: Screen) -> impl IntoView {
    let search = RwSignal::new(String::new());
    let status = RwSignal::new(String::new());
    let (sort, descending) = (RwSignal::new(Sort::Code), RwSignal::new(false));
    let page = RwSignal::new(0usize);
    let rows = Memo::new(move |_| {
        let q = search.get().trim().to_lowercase();
        let filter = status.get();
        let key = sort.get();
        let mut rows: Vec<_> = s
            .rows
            .get()
            .into_iter()
            .map(|row| row.definition)
            .filter(|row| {
                matches_search(row, &q) && (filter.is_empty() || row.active == (filter == "ativa"))
            })
            .collect();
        if key == Sort::Code {
            rows.sort_by(sort_by_code);
        } else {
            rows.sort_by_cached_key(|row| {
                (
                    key.key(row),
                    row.code.clone(),
                    row.table.clone(),
                    row.first.clone(),
                )
            });
        }
        if descending.get() {
            rows.reverse();
        }
        rows
    });
    view! {
        <div class="rubric-toolbar rubric-filters">
            <label class="payroll-field">"Buscar rubricas"
                <input type="search" placeholder="Código, descrição ou natureza" maxlength="300"
                    on:input=move |event|{search.set(event_target_value(&event));page.set(0);}/>
            </label>
            <label class="payroll-field">"Situação"
                <select on:change=move |event|{status.set(event_target_value(&event));page.set(0);}>
                    <option value="">"Todas"</option><option value="ativa">"Ativas"</option><option value="inativa">"Inativas"</option>
                </select>
            </label>
        </div>
        <div class="payroll-table-wrap" tabindex="0" role="region" aria-label="Rubricas cadastradas">
            <table class="payroll-table rubric-table" aria-label="Rubricas cadastradas">
                <thead><tr>
                    {[Sort::Code, Sort::Description, Sort::Nature, Sort::Kind, Sort::Validity, Sort::Source, Sort::Status].into_iter().map(|key| view! {
                        <th scope="col" aria-sort=move || if sort.get()==key {if descending.get() {"descending"} else {"ascending"}} else {"none"}>
                            <button type="button" class="rubric-sort" on:click=move |_| {
                                if sort.get_untracked()==key { descending.update(|value| *value = !*value); }
                                else { sort.set(key); descending.set(false); }
                                page.set(0);
                            }>{key.label()}{move ||(sort.get()==key).then(||if descending.get() {" ↓"} else {" ↑"})}</button>
                        </th>
                    }).collect_view()}<th scope="col">"Ação"</th>
                </tr></thead>
                <tbody>{move ||rows.with(|rows| rows.iter().skip(page.get()*25).take(25).cloned().map(|row|{
                    let editor=row.clone();
                    view!{<tr>
                        <th scope="row">{row.code}{(!row.table.is_empty()).then(||view!{<small class="rubric-note">{row.table}</small>})}</th>
                        <td class="rubric-description">{row.description}</td>
                        <td>{row.nature.unwrap_or_else(||"—".into())}</td>
                        <td>{type_label(row.kind.as_deref())}</td>
                        <td>{span(&row.first,row.last.as_deref())}</td>
                        <td title=row.provenance.clone()>{origin_label(&row.provenance)}</td>
                        <td><span class="status-pill" data-status=if row.active {"completed"} else {"inactive"}>
                            {if row.active {"Ativa"} else {"Inativa"}}</span></td>
                        <td><button type="button" class="registry-secondary rubric-row-action" on:click=move |_|{
                            s.edit(Edit::Definition,editor.clone(),None);
                        }>"Editar"</button></td>
                    </tr>}
                }).collect_view())}</tbody>
            </table>
        </div>
        <Show when=move ||rows.with(Vec::is_empty)><p class="rubric-note">"Nenhuma rubrica corresponde aos filtros."</p></Show>
        <Show when=move || { rows.with(Vec::len)>25 }>
            <div class="rubric-toolbar rubric-pagination">
                <button type="button" class="registry-secondary" disabled=move ||page.get()==0
                    on:click=move |_|page.update(|index|*index=index.saturating_sub(1))>"Anterior"</button>
                <span>{move ||format!("Página {} de {}",page.get()+1,rows.with(Vec::len).div_ceil(25))}</span>
                <button type="button" class="registry-secondary" disabled=move || { (page.get()+1)*25>=rows.with(Vec::len) }
                    on:click=move |_|page.update(|index|*index+=1)>"Próxima"</button>
            </div>
        </Show>
    }
}

fn type_label(kind: Option<&str>) -> &'static str {
    match kind {
        Some("1") => "Vencimento",
        Some("2") => "Desconto",
        Some("3") => "Informativa",
        Some("4") => "Informativa dedutora",
        _ => "—",
    }
}

fn origin_label(origin: &str) -> String {
    if origin.starts_with("Arquivo SHA-256") {
        "Arquivo importado".into()
    } else if let Some((label, hash)) = origin.rsplit_once(" · ") {
        if hash.len() == 64 && hash.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            label.into()
        } else {
            origin.into()
        }
    } else {
        origin.into()
    }
}

#[component]
pub(super) fn DefinitionEditor(s: Screen) -> impl IntoView {
    let d = s.definition;
    let flags = s.switches;
    let advanced = RwSignal::new(false);
    view! {
        <form class="payroll-card rubric-editor" id="editar-rubrica" on:submit=move |event| {event.prevent_default();s.save();}>
            <h3>{move || match s.editing.get() {
                Edit::Review(row) => format!("Corrigir linha {row}"),
                Edit::Exception => "Exceção da empresa".into(),
                Edit::Definition if d.with(|d|d.id.is_some()) => "Editar rubrica".into(),
                Edit::Definition => "Nova rubrica".into(),
            }}</h3>
            <div class="payroll-fields rubric-definition-fields">
                <label class="payroll-field">"Código"<input required maxlength="128" readonly=move ||d.with(|d|d.id.is_some())
                    prop:value=move ||d.with(|d|d.code.clone()) on:input=move |e|d.update(|d|d.code=event_target_value(&e))/></label>
                <label class="payroll-field">"Descrição"<input required maxlength="300"
                    prop:value=move ||d.with(|d|d.description.clone()) on:input=move |e|d.update(|d|d.description=event_target_value(&e))/></label>
                <Show when=move ||s.editing.get()!=Edit::Exception>
                    <label class="payroll-field">"Natureza eSocial"<input maxlength="4" inputmode="numeric"
                        prop:value=move ||d.with(|d|d.nature.clone().unwrap_or_default()) on:input=move |e|d.update(|d|d.nature=Some(event_target_value(&e)))/></label>
                </Show>
            </div>
            <button type="button" class="registry-secondary" aria-expanded=move ||advanced.get().to_string()
                on:click=move |_|advanced.update(|value|*value=!*value)>{move ||if advanced.get() {"Ocultar dados avançados"} else {"Dados avançados"}}</button>
            <Show when=move || advanced.get() || d.with(|d|d.first.is_empty()) || s.editing.get()==Edit::Exception>
                <div class="payroll-fields rubric-advanced">
                    <label class="payroll-field">"Tabela"<input maxlength="128" readonly=move ||d.with(|d|d.id.is_some())
                        prop:value=move ||d.with(|d|d.table.clone()) on:input=move |e|d.update(|d|d.table=event_target_value(&e))/></label>
                    <Show when=move ||s.editing.get()!=Edit::Exception>
                        <label class="payroll-field">"Tipo eSocial"<select prop:value=move ||d.with(|d|d.kind.clone().unwrap_or_default())
                            on:change=move |e|d.update(|d|d.kind=Some(event_target_value(&e)))>
                            <option value="">"Sem tipo"</option><option value="1">"1 · Vencimento"</option>
                            <option value="2">"2 · Desconto"</option><option value="3">"3 · Informativa"</option>
                            <option value="4">"4 · Informativa dedutora"</option>
                        </select></label>
                        <label class="payroll-field">"Origem"<input maxlength="160" readonly=move ||d.with(|d|d.id.is_some()) || matches!(s.editing.get(),Edit::Review(_))
                            prop:value=move ||d.with(|d|d.provenance.clone()) on:input=move |e|d.update(|d|d.provenance=event_target_value(&e))/></label>
                        <label class="rubric-check"><input type="checkbox" prop:checked=move ||d.with(|d|d.active)
                            on:change=move |e|d.update(|d|d.active=event_target_checked(&e))/>" Definição ativa"</label>
                    </Show>
                    <label class="payroll-field">"Início da vigência"<input required type="month"
                        prop:value=move ||d.with(|d|d.first.clone()) on:input=move |e|d.update(|d|d.first=event_target_value(&e))/></label>
                    <label class="payroll-field">"Fim da vigência"<input type="month"
                        prop:value=move ||d.with(|d|d.last.clone().unwrap_or_default()) on:input=move |e|d.update(|d|d.last=Some(event_target_value(&e)))/></label>
                </div>
            </Show>
            <Show when=move ||s.editing.get()!=Edit::Definition>
                <label class="rubric-check"><input type="checkbox" prop:checked=move ||flags.with(Option::is_some)
                    disabled=move ||s.editing.get()==Edit::Exception
                    on:change=move |e|flags.set(event_target_checked(&e).then_some(Switches{include_value:false,count_hours:false}))/>" Definir inclusões"</label>
                <Show when=move ||flags.with(Option::is_some)>
                    <div class="rubric-toolbar">
                        <label class="rubric-check"><input type="checkbox" prop:checked=move ||flags.with(|f|f.is_some_and(|f|f.include_value))
                            on:change=move |e|flags.update(|f|if let Some(f)=f{f.include_value=event_target_checked(&e)})/>" Incluir valor"</label>
                        <label class="rubric-check"><input type="checkbox" prop:checked=move ||flags.with(|f|f.is_some_and(|f|f.count_hours))
                            on:change=move |e|flags.update(|f|if let Some(f)=f{f.count_hours=event_target_checked(&e)})/>" Contar horas"</label>
                    </div>
                </Show>
            </Show>
            <div class="rubric-toolbar">
                <button type="submit" class="primary">{move ||match s.editing.get() {
                    Edit::Review(_) => "Aplicar correção", Edit::Exception => "Salvar exceção", Edit::Definition => "Salvar rubrica",
                }}</button>
                <button type="button" class="registry-secondary" on:click=move |_|s.open(match s.editing.get_untracked() {
                    Edit::Review(_) => Panel::Import, Edit::Exception => Panel::CompanyDetails, Edit::Definition => Panel::None,
                })>"Cancelar"</button>
            </div>
        </form>
    }
}

fn identity(code: &str, table: &str) -> String {
    if table.is_empty() {
        code.into()
    } else {
        format!("{code} / {table}")
    }
}

pub(super) fn flag_label(flags: Option<Switches>) -> &'static str {
    match flags {
        None => "Sem regra",
        Some(Switches {
            include_value: true,
            count_hours: true,
        }) => "Valor e horas",
        Some(Switches {
            include_value: true,
            count_hours: false,
        }) => "Apenas valor",
        Some(Switches {
            include_value: false,
            count_hours: true,
        }) => "Apenas horas",
        Some(_) => "Excluída",
    }
}

#[component]
fn ImportPanel(s: Screen) -> impl IntoView {
    let profile = RwSignal::new(s.profile.get_untracked());
    let advanced = RwSignal::new(false);
    view! {
        <section class="payroll-card rubric-editor" id="rubric-focused">
            <h3>"Importar rubricas"</h3>
            <Show when=move ||s.preview.with(Option::is_none)>
                <p class="payroll-help">"Selecione um CSV ou XLSX. Você poderá conferir e corrigir as linhas antes de salvar."</p>
                <form class="rubric-toolbar" on:submit=move |event|{
                    event.prevent_default();
                    browser_only!{
                        let form=event_target::<leptos::web_sys::HtmlFormElement>(&event);
                        if let Ok(data)=leptos::web_sys::FormData::new_with_form(&form) {
                            let catalog=s.catalog.get_untracked();
                            let profile_id=profile.get_untracked();
                            let suffix=if profile_id==0 {String::new()} else {format!("?profile_id={profile_id}")};
                            s.task(async move {
                                let draft=api::multipart(&format!("/api/esocial/rubricas/catalogos/{catalog}/importar{suffix}"),data).await?;
                                if !s.preview.is_disposed() {s.preview.set(Some(draft));}
                                Ok(())
                            });
                        }
                    }
                }>
                    <label class="payroll-field">"Arquivo CSV ou XLSX"<input name="arquivo" type="file" required accept=".xlsx,.csv"/></label>
                    <button type="button" class="registry-secondary" aria-expanded=move ||advanced.get().to_string()
                        on:click=move |_|advanced.update(|value|*value=!*value)>"Opções de importação"</button>
                    <Show when=move ||advanced.get()>
                    <label class="payroll-field">"Perfil para inclusões do arquivo"
                        <select on:change=move |e|profile.set(event_target_value(&e).parse().unwrap_or(0))>
                            <option value="0" prop:selected=move ||profile.get()==0>"Sem inclusões"</option>
                            {move ||s.options.get().profiles.into_iter().map(|p|view!{
                                <option value=p.id.to_string() prop:selected=move ||profile.get()==p.id>{p.name}</option>
                            }).collect_view()}
                        </select>
                    </label>
                    </Show>
                    <button type="submit" class="primary">"Revisar arquivo"</button>
                    <button type="button" class="registry-secondary" on:click=move |_|s.open(Panel::None)>"Cancelar"</button>
                </form>
            </Show>
            {move ||s.preview.get().map(|draft|view!{<ReviewPanel s draft/>})}
        </section>
    }
}

#[component]
fn ReviewPanel(s: Screen, draft: Preview) -> impl IntoView {
    let issues = draft.rows.iter().any(|row| !row.issues.is_empty());
    view! {
        <h4>"Revisão do arquivo"</h4>
        <div class="payroll-table-wrap" tabindex="0" role="region" aria-label="Revisão das rubricas importadas"><table class="payroll-table rubric-table">
            <thead><tr><th>"Linha"</th><th>"Rubrica"</th><th>"Vigência"</th><th>"Inclusões"</th><th>"Situação"</th><th>"Ação"</th></tr></thead>
            <tbody>{draft.rows.into_iter().map(|row|{
                let editor=Definition{id:None,revision:None,..row.definition.clone()};
                let number=row.row;
                view!{<tr><th>{number}</th><td class="rubric-description">{identity(&row.definition.code,&row.definition.table)} " · " {row.definition.description}</td>
                    <td>{span(&row.definition.first,row.definition.last.as_deref())}</td><td>{flag_label(row.switches)}</td>
                    <td class="rubric-description">{if row.issues.is_empty() {if row.unchanged {"Sem alterações".into()} else {"Pronta para confirmar".into()}} else {row.issues.join(" ")}}</td>
                    <td><button type="button" class="registry-secondary rubric-row-action"
                        on:click=move |_|s.edit(Edit::Review(number),editor.clone(),row.switches)>"Corrigir linha"</button></td></tr>}
            }).collect_view()}</tbody>
        </table></div>
        <div class="rubric-toolbar">
            <button type="button" class="primary" disabled=issues on:click=move |_|s.review(true)>"Confirmar importação"</button>
            <button type="button" class="registry-secondary" on:click=move |_|{s.discard_preview();s.open(Panel::None);}>"Cancelar revisão"</button>
        </div>
    }
}

#[component]
fn Observed(s: Screen) -> impl IntoView {
    let q = RwSignal::new(String::new());
    let company = RwSignal::new(s.company.get_untracked());
    let searched = RwSignal::new(false);
    view! {
        <section class="payroll-card rubric-editor" id="rubric-focused">
            <h3>"Rubricas observadas no eSocial"</h3>
            <form class="rubric-toolbar" on:submit=move |event|{
                event.prevent_default(); browser_only!{s.task(async move{
                    let company=company.get_untracked();
                    let catalog=s.catalog.get_untracked();
                    let query=encoded(&q.get_untracked());
                    let data=api::get(&format!("/api/esocial/rubricas/empresas/{company}/observadas?catalog_id={catalog}&q={query}")).await?;
                    if !s.observed.is_disposed(){s.observed.set(data);searched.set(true);}
                    Ok(())
                });}
            }>
                <label class="payroll-field">"Empresa"
                    <select on:change=move |e|{company.set(event_target_value(&e).parse().unwrap_or(0));s.observed.set(Vec::new());searched.set(false);}>
                        <option value="0" prop:selected=move ||company.get()==0>"Selecione"</option>
                        {move ||s.companies.get().into_iter().map(|c|view!{
                            <option value=c.id.to_string() prop:selected=move ||company.get()==c.id>{c.name}</option>
                        }).collect_view()}
                    </select>
                </label>
                <label class="payroll-field">"Código, tabela ou natureza"<input type="search" maxlength="300"
                    prop:value=move ||q.get() on:input=move |e|q.set(event_target_value(&e))/></label>
                <button type="submit" class="primary" disabled=move ||company.get()==0>"Consultar observações"</button>
                <button type="button" class="registry-secondary" on:click=move |_|s.open(Panel::None)>"Fechar"</button>
            </form>
            <Show when=move ||searched.get() && s.observed.with(Vec::is_empty)><p>"Nenhuma observação encontrada."</p></Show>
            <Show when=move ||!s.observed.with(Vec::is_empty)>
                <div class="payroll-table-wrap" tabindex="0" role="region" aria-label="Rubricas observadas"><table class="payroll-table rubric-table">
                    <thead><tr><th>"Código / tabela"</th><th>"Descrição"</th><th>"Natureza"</th><th>"Tipo"</th><th>"Origem"</th><th>"Ação"</th></tr></thead>
                    <tbody>{move ||s.observed.get().into_iter().map(|item|{
                        let can_suggest = item.source!="S-1010 exclusão";
                        let suggestion=Definition{
                            code:item.code.clone(),table:item.table.clone(),description:item.description.clone().unwrap_or_default(),
                            nature:item.nature.clone(),kind:item.kind.clone(),first:item.first.clone().unwrap_or_else(||ALL_PERIODS.into()),
                            last:item.last.clone(),active:true,provenance:format!("{} · {}",item.source,item.hash),..Definition::default()
                        };
                        view!{<tr><th>{identity(&item.code,&item.table)}</th>
                            <td class="rubric-description">{item.description.unwrap_or_else(||"—".into())}
                                {item.conflict.then(||view!{<small class="rubric-note">"Diverge do catálogo"</small>})}</td>
                            <td>{item.nature.unwrap_or_else(||"—".into())}</td><td>{type_label(item.kind.as_deref())}</td>
                            <td>{item.source}<small class="rubric-note">{item.first.unwrap_or_else(||"Sem competência".into())}</small></td>
                            <td>{can_suggest.then(||view!{<button type="button" class="registry-secondary rubric-row-action"
                                on:click=move |_|s.edit(Edit::Definition,suggestion.clone(),None)>"Usar sugestão"</button>})}</td></tr>}
                    }).collect_view()}</tbody>
                </table></div>
            </Show>
        </section>
    }
}
