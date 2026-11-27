use super::{browser_only, registration_input::display_registration, Message, WorkerFields};
use crate::esocial::LocalFiles;
use leptos::prelude::*;
use module_esocial::registry::{Field, PendingReview, PreviewRow, WorkerInput};

#[derive(Clone)]
struct RowEdit {
    row: PreviewRow,
    revision: u64,
    input: RwSignal<WorkerInput>,
}

#[derive(Clone, Copy)]
struct Editor {
    review: RwSignal<Option<PendingReview>>,
    rows: RwSignal<Vec<RowEdit>>,
    legal_name: RwSignal<String>,
    company_id: RwSignal<Option<i64>>,
    changed: RwSignal<bool>,
}

impl Editor {
    fn new() -> Self {
        Self {
            review: RwSignal::new(None),
            rows: RwSignal::new(Vec::new()),
            legal_name: RwSignal::new(String::new()),
            company_id: RwSignal::new(None),
            changed: RwSignal::new(false),
        }
    }

    #[cfg(all(feature = "hydrate", target_arch = "wasm32"))]
    fn reset(&self, pending: PendingReview) {
        let previous = self.rows.get_untracked();
        self.rows.set(
            pending
                .review
                .rows
                .iter()
                .map(|row| RowEdit {
                    row: row.clone(),
                    revision: pending.revision,
                    input: RwSignal::new(row.input.clone()),
                })
                .collect(),
        );
        self.legal_name.set(pending.review.legal_name.clone());
        self.company_id.set(pending.review.company_id.filter(|id| {
            pending
                .review
                .candidates
                .iter()
                .any(|company| company.id == *id)
        }));
        self.review.set(Some(pending));
        self.changed.set(false);
        for row in previous {
            row.input.dispose();
        }
    }

    fn add_row(self) {
        let current = self.review.get_untracked();
        let mut input = WorkerInput::default();
        if let Some(review) = current.as_ref().map(|item| &item.review) {
            if let Some(reg) = review.employer.as_ref() {
                input.fields.insert(Field::EmployerKind, reg.kind.clone());
                input
                    .fields
                    .insert(Field::EmployerNumber, reg.number.clone());
            }
            if let [site] = review.establishments.as_slice() {
                input
                    .fields
                    .insert(Field::EstablishmentKind, site.kind.clone());
                input
                    .fields
                    .insert(Field::EstablishmentNumber, site.number.clone());
            }
        }
        // Give manual additions an identity independent of worksheet row numbers and removed rows.
        let mut row_number = self
            .rows
            .with_untracked(|rows| rows.iter().map(|row| row.row.row).max().unwrap_or(0))
            + 1;
        if row_number < 1000 {
            row_number = 1000;
        }
        self.rows.update(|rows| {
            rows.push(RowEdit {
                row: PreviewRow {
                    row: row_number,
                    input: input.clone(),
                    issues: Vec::new(),
                    suggested: Default::default(),
                    disposition: Default::default(),
                },
                revision: current.map_or(0, |item| item.revision),
                input: RwSignal::new(input),
            })
        });
        self.changed.set(true);
    }

    #[cfg(all(feature = "hydrate", target_arch = "wasm32"))]
    fn clear(self) {
        for row in self.rows.get_untracked() {
            row.input.dispose();
        }
        self.rows.set(Vec::new());
        self.review.set(None);
    }
}

#[component]
pub(crate) fn RegistryImport() -> AnyView {
    let editor = Editor::new();
    let busy = RwSignal::new(false);
    let message = RwSignal::new(None::<String>);
    let form = NodeRef::<leptos::html::Form>::new();
    let files = RwSignal::new(LocalFiles::default());
    let local = RwSignal::new(false);
    Effect::new(move |_| {
        browser_only! {
            leptos::task::spawn_local(async move {
                if let Ok(list)=super::api::get("/api/registry/files").await {
                    if !files.is_disposed() { files.set(list); }
                }
            });
        }
    });
    let upload = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        browser_only! {
            let Some(data)=super::form_data(form,message) else{return;};
            busy.set(true); message.set(None);
            leptos::task::spawn_local(async move {
                let result=super::api::multipart("/api/registry/previews",data).await;
                if busy.is_disposed(){return;}
                busy.set(false);
                match result{Ok(pending)=>editor.reset(pending),Err(error)=>message.set(Some(error))}
            });
        }
    };
    view!{
        <section class="content registry-page">
            <h1>"Importar Relação de Trabalhadores"</h1>
            <p class="lead">"Revise a empresa e os vínculos antes de gravar o cadastro."</p>
            <Show when=move || editor.review.with(Option::is_none)>
                <form class="payroll-card" method="post" enctype="multipart/form-data" node_ref=form on:submit=upload>
                    <h2>"1. Selecionar planilha"</h2>
                    <div class="payroll-fields registry-fields">
                        <label class="payroll-field">"Origem do arquivo"
                            <select on:change=move |event|local.set(event_target_value(&event)=="server")>
                                <option value="browser">"Meu computador"</option>
                                <option value="server" disabled=move || !files.with(|f|f.enabled)>"Pasta do servidor"</option>
                            </select>
                        </label>
                        <Show when=move || local.get() fallback=move || view!{
                            <label class="payroll-field">"Relação de Trabalhadores XLSX"
                                <input type="file" name="file" accept=".xlsx" required/>
                            </label>
                        }>
                            <label class="payroll-field">"Planilha da pasta"
                                <select name="local_file" required>
                                    <option value="">"Selecione uma planilha"</option>
                                    {move || files.with(|list|list.files.iter().cloned().map(|file|view!{
                                        <option value=file.id>{file.name}</option>
                                    }).collect_view())}
                                </select>
                            </label>
                        </Show>
                    </div>
                    <button class="primary" disabled=move || busy.get()>"Preparar revisão"</button>
                </form>
            </Show>
            <Show when=move || editor.review.with(Option::is_some)>
                <CompanyReview editor/>
                <section class="payroll-card registry-step">
                    <h2>"3. Revisar trabalhadores e vínculos"</h2>
                    <p>"As situações sugeridas dependem das datas da planilha. Confirme a situação de cada vínculo quando houver informação suficiente."</p>
                    <For each=move || editor.rows.get()
                        key=|entry|(entry.row.row,entry.revision)
                        children=move |entry|view!{<ReviewRow entry editor/>}/>
                    <button type="button" class="registry-secondary" on:click=move |_|editor.add_row()>"Adicionar vínculo"</button>
                </section>
                <ReviewActions editor busy message/>
            </Show>
            <p role="status">{move || busy.get().then_some("Processando…")}</p>
            <Message message/>
        </section>
    }.into_any()
}

#[component]
fn CompanyReview(editor: Editor) -> AnyView {
    view!{
        <section class="payroll-card registry-step">
            <h2>"2. Revisar empresa"</h2>
            {move || editor.review.with(|pending|pending.as_ref().map(|pending|{
                let result=&pending.review;
                let employer=result.employer.as_ref().map(|r|display_registration(r,true)).unwrap_or_else(||"Inscrição a confirmar".into());
                let establishments=result.establishments.iter().map(|r|display_registration(r,false)).collect::<Vec<_>>().join(", ");
                view!{<p>{format!("Empregador {} · Estabelecimentos {}",employer,establishments)}</p>}
            }))}
            <div class="payroll-fields registry-fields">
                <Show when=move || editor.review.with(|p|p.as_ref().is_some_and(|p|!p.review.candidates.is_empty()))>
                    <label class="payroll-field">"Associação com empresa existente"
                        <select prop:value=move || editor.company_id.get().map(|id|id.to_string()).unwrap_or_default()
                            on:change=move |event|{
                                editor.company_id.set(event_target_value(&event).parse().ok());editor.changed.set(true);
                            }>
                            <option value="">"Selecione a empresa"</option>
                            {move || editor.review.with(|p|p.as_ref().map(|p|super::company_options(p.review.candidates.clone(),false)))}
                        </select>
                    </label>
                </Show>
                <label class="payroll-field">"Razão social"
                    <input type="text" maxlength="300" readonly=move ||editor.review.with(|p|p.as_ref().is_some_and(|p|p.review.company_id.is_some()))
                        prop:value=move ||editor.legal_name.get()
                        on:input=move |event|{editor.legal_name.set(event_target_value(&event));editor.changed.set(true);}/>
                </label>
            </div>
            {move ||editor.review.with(|pending|pending.as_ref().map(|p|view!{
                <ul class="registry-issues">
                    {p.review.problems.iter().cloned().map(|problem|view!{<li>{problem}</li>}).collect_view()}
                </ul>
            }))}
        </section>
    }.into_any()
}

#[component]
fn ReviewRow(entry: RowEdit, editor: Editor) -> AnyView {
    let row = entry.row.row;
    let input = entry.input;
    let title = if row < 1000 {
        format!("Linha {row}")
    } else {
        "Vínculo adicionado".into()
    };
    let disposition = entry.row.disposition.label();
    let suggested = entry.row.suggested.label();
    view!{
        <details class="registry-row">
            <summary>
                <span>{title}</span>
                <strong>{move ||input.with(|record|record.get(Field::Name).to_owned())}</strong>
                <span class="registry-disposition">{disposition}</span>
            </summary>
            <p>{format!("Situação sugerida: {suggested}")}</p>
            {move || input.with(|record| record.get(Field::Matricula).is_empty()).then_some(
                "Matrícula não informada. O vínculo ficará disponível para revisão no cadastro de trabalhadores."
            )}
            <ul class="registry-issues">{entry.row.issues.into_iter().map(|issue|view!{
                <li>{format!("{} — {}",issue.field.label(),issue.message)}</li>
            }).collect_view()}</ul>
            <WorkerFields input include_employer=true changed=editor.changed/>
            <label class="registry-confirm-option">
                <input type="checkbox" prop:checked=move ||input.with(|record|record.replace_confirmed)
                    on:change=move |event|{
                        input.update(|record|record.replace_confirmed=event_target_checked(&event));editor.changed.set(true);
                    }/>
                "Autorizar a substituição dos dados divergentes após a revisão"
            </label>
            <button type="button" class="registry-secondary" on:click=move |_|{
                editor.rows.update(|rows|rows.retain(|entry|entry.row.row!=row));editor.changed.set(true);
            }>"Remover da proposta"</button>
        </details>
    }.into_any()
}

#[component]
#[cfg_attr(
    not(all(feature = "hydrate", target_arch = "wasm32")),
    allow(unused_variables)
)]
fn ReviewActions(
    editor: Editor,
    busy: RwSignal<bool>,
    message: RwSignal<Option<String>>,
) -> AnyView {
    let update = move |_| {
        browser_only! {
            let Some(pending)=editor.review.get_untracked() else{return;};
            let rows=editor.rows.with_untracked(|rows| {
                rows.iter().map(|entry| {
                    super::worker_payload(entry.input.get_untracked())
                        .map(|input| (entry.row.row, input))
                        .map_err(|field| (entry.row.row, field))
                }).collect::<Result<Vec<_>, _>>()
            });
            let rows=match rows {
                Ok(rows)=>rows,
                Err((row, field))=>{
                    message.set(Some(format!("Confira o campo {} na linha {}.",field.label(),row)));
                    return;
                }
            };
            let data=module_esocial::registry::ReviewEdit{
                revision:pending.revision,company_id:editor.company_id.get_untracked(),legal_name:editor.legal_name.get_untracked(),
                rows,
            };
            busy.set(true);
            leptos::task::spawn_local(async move{
                let response=super::api::put(&format!("/api/registry/previews/{}",pending.id),&data).await;
                if busy.is_disposed(){return;}
                busy.set(false);
                match response{Ok(pending)=>{editor.reset(pending);message.set(None);},Err(error)=>message.set(Some(error))}
            });
        }
    };
    let confirm = move |_| {
        browser_only! {
            let Some(pending)=editor.review.get_untracked() else{return;};
            busy.set(true);
            leptos::task::spawn_local(async move{
                let response=super::api::post::<module_esocial::registry::Counts>(
                    &format!("/api/registry/previews/{}/confirm",pending.id),&std::collections::BTreeMap::from([("revision",pending.revision)])).await;
                if busy.is_disposed(){return;}
                busy.set(false);
                match response{Ok(counts)=>{editor.clear();message.set(Some(format!("Importação confirmada. {} novos vínculos e {} alterações.",counts.new,counts.updated)));},
                    Err(error)=>{editor.changed.set(true);message.set(Some(error));}}
            });
        }
    };
    let cancel = move |_| {
        browser_only! {
            let Some(pending)=editor.review.get_untracked() else{return;};
            busy.set(true);
            leptos::task::spawn_local(async move{
                let response=super::api::delete(&format!("/api/registry/previews/{}",pending.id)).await;
                if busy.is_disposed(){return;}
                busy.set(false);
                match response{Ok(())=>{editor.clear();message.set(Some("Importação cancelada.".into()));},Err(error)=>message.set(Some(error))}
            });
        }
    };
    view!{
        <section class="payroll-card registry-step">
            <h2>"4. Confirmar importação"</h2>
            {move ||editor.review.with(|pending|pending.as_ref().map(|p|{
                let c=&p.review.counts;
                view!{<p>{format!("{} novos · {} atualizados · {} sem alteração · {} conflitos",c.new,c.updated,c.unchanged,c.conflicting)}</p>}
            }))}
            <p>{move ||editor.changed.get().then_some("Atualize a revisão para aplicar suas alterações à proposta.")}</p>
            <div class="payroll-actions">
                <button type="button" class="registry-secondary" disabled=move ||busy.get() on:click=update>"Atualizar revisão"</button>
                <button type="button" class="primary"
                    disabled=move ||busy.get()||editor.changed.get()||!editor.review.with(|p|p.as_ref().is_some_and(|p|p.review.ready))
                    on:click=confirm>"Confirmar importação"</button>
                <button type="button" class="registry-secondary" disabled=move ||busy.get() on:click=cancel>"Cancelar"</button>
            </div>
        </section>
    }.into_any()
}
