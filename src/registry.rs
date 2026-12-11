use crate::working_company::{confirm_switch, scoped_path, WorkingCompany};
mod import;
pub(crate) mod registration_input;

use leptos::prelude::*;
use leptos_router::{
    components::A,
    hooks::{use_navigate, use_query_map},
};
use module_esocial::registry::{Field, PersonEdit, Status, WorkerEdit, WorkerInput, WorkerRecord};
#[cfg(all(feature = "hydrate", target_arch = "wasm32"))]
use platform_core::registry::CompanyEdit;
#[cfg(any(
    all(test, feature = "ssr"),
    all(feature = "hydrate", target_arch = "wasm32")
))]
use platform_core::registry::Registration;
use platform_core::{
    identifier::IdentifierKind,
    registry::{Company, Establishment, Person},
};
use registration_input::{display_registration, format_number, IdentifierInput, RegistrationInput};

pub(crate) use import::RegistryImport;

#[component]
pub(crate) fn Companies() -> AnyView {
    let context = expect_context::<WorkingCompany>();
    let navigate = use_navigate();
    let selected = RwSignal::new(None::<Company>);
    let site = RwSignal::new(None::<Establishment>);
    let message = RwSignal::new(None::<String>);
    let busy = RwSignal::new(false);
    let form = NodeRef::<leptos::html::Form>::new();
    let editing_allowed = move || match selected.get().map(|company| company.id) {
        Some(id) => context.inspect(|page| page.editable.contains(&id)),
        None => context.inspect(|page| page.create),
    };
    Effect::new(move |_| {
        let company = context.page.with(|page| {
            page.as_ref()
                .and_then(|page| page.active.as_ref())
                .map(|row| row.company.clone())
        });
        if company.as_ref().map(|row| row.id) != selected.get_untracked().as_ref().map(|row| row.id)
        {
            selected.set(company);
            site.set(None);
            context.dirty.set(false);
        }
    });

    let change = {
        let navigate = navigate.clone();
        move |id: Option<i64>| {
            if confirm_switch(context.dirty.get_untracked()) {
                context.dirty.set(false);
                if id.is_none() {
                    selected.set(None);
                    site.set(None);
                }
                navigate(&scoped_path("/empresas", id), Default::default());
            }
        }
    };
    let submit = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        browser_only! {
            if !editing_allowed() { return; }
            let Some(data) = form_data(form, message) else { return; };
            let employer = form_registration(&data, true);
            let establishment = form_registration(&data, false);
            let (Ok(employer), Ok(establishment)) = (employer, establishment) else {
                message.set(Some("Confira as inscrições do empregador e do estabelecimento.".into()));
                return;
            };
            let Ok((employer, establishment)) = company_registrations(employer, establishment) else {
                message.set(Some("Salve primeiro o CNPJ da empresa. Depois, adicione o outro estabelecimento.".into()));
                return;
            };
            let edit = CompanyEdit {
                id: selected.with_untracked(|company| company.as_ref().map(|company| company.id)),
                legal_name: value(&data, "legal_name"),
                employer,
                establishment: establishment.map(|registration| Establishment {
                    registration,
                    label: Some(value(&data,"label")),
                }),
            };
            busy.set(true);
            let navigate = navigate.clone();
            leptos::task::spawn_local(async move {
                let result = api::post::<Company>("/api/registry/companies", &edit).await;
                if busy.is_disposed() { return; }
                busy.set(false);
                match result {
                    Ok(company) => {
                        let id = company.id;
                        selected.set(Some(company));
                        site.set(None);
                        context.dirty.set(false);
                        message.set(Some("Empresa salva.".into()));
                        navigate(&scoped_path("/empresas", Some(id)), Default::default());
                        context.refresh.update(|n|*n+=1);
                    }
                    Err(error) => message.set(Some(error)),
                }
            });
        }
    };

    view! {
        <section class="content registry-page">
            <h1>"Empresas"</h1>
            <p class="lead">"Consulte empresas, inscrições de empregadores e estabelecimentos."</p>
            <div class="registry-layout">
                <section class="payroll-card">
                    <h2>"Empresas disponíveis"</h2>
                    <p class="payroll-help">"Use Empresa de trabalho para buscar e avançar na lista."</p>
                    {move || context.inspect(|page| page.choices.is_empty()).then_some("Nenhuma empresa encontrada.")}
                    <ul class="registry-list">
                        {{
                        let change=change.clone();
                        move || context.page.with(|page|page.as_ref().map(|page|page.choices.clone()).unwrap_or_default()).into_iter().map(|row| {
                            let company = row.company;
                            let change=change.clone();
                            let id = company.id;
                            let title=company.legal_name.clone();
                            let registration=company.employer.as_ref().map(|employer|display_registration(employer, true));
                            view! {
                                <li>
                                    <button type="button" class="registry-choice" on:click=move |_| {
                                        change(Some(id));
                                    }><strong>{title}</strong><small>{registration}</small></button>
                                    <A href=format!("/departamento-pessoal/trabalhadores?empresa={id}")>"Vínculos"</A>
                                </li>
                            }
                        }).collect_view()}}
                    </ul>
                    <Show when=move || context.inspect(|page| page.create)>
                        {let change = change.clone(); view!{
                            <button type="button" class="registry-secondary" on:click=move |_| change(None)>"Nova empresa"</button>
                        }}
                    </Show>
                </section>

                <form class="payroll-card" method="post" node_ref=form on:submit=submit
                    on:input=move |_| if editing_allowed() { context.dirty.set(true); }>
                    <Show when=move || selected.with(Option::is_some) || context.inspect(|page|page.create)>
                    <h2>{move || if selected.with(Option::is_none) {"Nova empresa"} else if editing_allowed() {"Editar empresa"} else {"Dados da empresa"}}</h2>
                    <fieldset class="context-fields" disabled=move || !editing_allowed()>
                    <div class="payroll-fields">
                        <label class="payroll-field">"Razão social"
                            <input name="legal_name" required maxlength="300" prop:value=move || selected.with(|company|company.as_ref().map(|c|c.legal_name.clone()).unwrap_or_default())/>
                        </label>
                    </div>
                    <RegistrationInput employer=true
                        existing=Signal::derive(move || selected.with(|company| company.as_ref().and_then(|c|c.employer.clone())))
                        required=Signal::derive(move || selected.with(Option::is_none))
                    />
                    <h3>"Estabelecimentos"</h3>
                    <ul class="registry-list">
                        {move || selected.with(|company| company.as_ref().map(|c|c.establishments.clone()).unwrap_or_default()).into_iter().map(|record| {
                            let number=display_registration(&record.registration, false);
                            let label=record.label.clone();
                            view! { <li><button class="registry-choice" type="button" on:click=move |_|site.set(Some(record.clone()))>
                                {number}<small>{label}</small>
                            </button></li> }
                        }).collect_view()}
                    </ul>
                    <button type="button" class="registry-secondary" on:click=move |_| site.set(None)>"Novo estabelecimento"</button>
                    <RegistrationInput employer=false
                        existing=Signal::derive(move || {
                            selected.track();
                            site.with(|site|site.as_ref().map(|s|s.registration.clone()))
                        })
                        required=Signal::derive(|| false)
                    />
                    <div class="payroll-fields registry-fields">
                        <label class="payroll-field">"Nome do estabelecimento"
                            <input name="label" maxlength="300" prop:value=move || site.with(|site|site.as_ref().and_then(|s|s.label.clone()).unwrap_or_default())/>
                        </label>
                    </div>
                    <Show when=editing_allowed>
                        <button class="primary" disabled=move || busy.get()>"Salvar empresa"</button>
                    </Show>
                    </fieldset>
                    </Show>
                    <Message message/>
                </form>
            </div>
        </section>
    }.into_any()
}

#[derive(serde::Serialize)]
#[cfg(all(feature = "hydrate", target_arch = "wasm32"))]
struct Search {
    text: String,
    company_id: Option<i64>,
    status: Option<Status>,
}

#[component]
pub(crate) fn Workers() -> AnyView {
    let context = expect_context::<WorkingCompany>();
    let companies = RwSignal::new(Vec::<Company>::new());
    let workers = RwSignal::new(Vec::<WorkerRecord>::new());
    let people = RwSignal::new(Vec::<Person>::new());
    let text = RwSignal::new(String::new());
    let filter = RwSignal::new(None::<i64>);
    let status = RwSignal::new(None::<Status>);
    let edit = RwSignal::new(WorkerEdit::default());
    let input = RwSignal::new(WorkerInput::default());
    let open = RwSignal::new(false);
    let person_open = RwSignal::new(false);
    let person_edit = RwSignal::new(PersonEdit::default());
    let editor_revision = RwSignal::new(0_u64);
    let busy = RwSignal::new(false);
    let message = RwSignal::new(None::<String>);
    let query = use_query_map();
    Effect::new(move |_| {
        companies.set(context.page.with(|value| {
            value
                .as_ref()
                .map(|page| {
                    let mut items: Vec<_> =
                        page.choices.iter().map(|row| row.company.clone()).collect();
                    if let Some(active) = &page.active {
                        if !items.iter().any(|row| row.id == active.company.id) {
                            items.push(active.company.clone());
                        }
                    }
                    items
                })
                .unwrap_or_default()
        }));
    });
    let can_read_people = Memo::new(move |_| context.inspect(|page| page.people));
    let search_people = move || {
        let term = text.get_untracked();
        if can_read_people.get_untracked()
            && ((filter.get_untracked().is_none() && status.get_untracked().is_none())
                || IdentifierKind::Cpf.normalize(&term).is_some())
        {
            refresh_people(people, message, term);
        } else {
            people.set(Vec::new());
        }
    };
    let search = move || {
        refresh_workers(
            workers,
            message,
            text.get_untracked(),
            filter.get_untracked(),
            status.get_untracked(),
        );
        search_people();
    };
    let worker_query = Memo::new(move |_| {
        query.with(|query| {
            (
                query.get("empresa").and_then(|value| value.parse().ok()),
                query
                    .get("cpf")
                    .and_then(|value| IdentifierKind::Cpf.normalize(&value)),
            )
        })
    });
    Effect::new(move |_| {
        let (company_id, cpf) = worker_query.get();
        filter.set(company_id);
        text.set(
            cpf.map(|cpf| format_number(IdentifierKind::Cpf, &cpf))
                .unwrap_or_default(),
        );
        open.set(false);
        person_open.set(false);
        context.dirty.set(false);
        search();
    });
    Effect::new(move |_| {
        can_read_people.track();
        search_people();
    });
    let start_link = move |person: Option<Person>| {
        let context = filter.get_untracked().and_then(|id| {
            companies.with_untracked(|items| {
                items
                    .iter()
                    .find(|item| item.id == id)
                    .and_then(|item| item.employer.clone().map(|employer| (id, employer)))
            })
        });
        let mut record = WorkerInput::default();
        let company_id = context.map_or(0, |(id, employer)| {
            record.fields.insert(Field::EmployerKind, employer.kind);
            record.fields.insert(Field::EmployerNumber, employer.number);
            id
        });
        if let Some(person) = person {
            record.fields.insert(Field::Cpf, person.cpf);
            if let Some(name) = person.name {
                record.fields.insert(Field::Name, name);
            }
            if let Some(birth) = person.birth_date {
                record.fields.insert(Field::BirthDate, birth);
            }
        } else if let Some(cpf) = IdentifierKind::Cpf.normalize(&text.get_untracked()) {
            record.fields.insert(Field::Cpf, cpf);
        }
        edit.set(WorkerEdit {
            company_id,
            ..Default::default()
        });
        input.set(record);
        editor_revision.update(|revision| *revision += 1);
        person_open.set(false);
        open.set(true);
    };
    let save = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        browser_only! {
            let mut record=edit.get_untracked();
            record.input=match worker_payload(input.get_untracked()) {
                Ok(payload) => payload,
                Err(field) => {
                    message.set(Some(format!("Confira o campo {}.", field.label())));
                    return;
                }
            };
            busy.set(true);
            leptos::task::spawn_local(async move {
                let response=api::post::<WorkerRecord>("/api/registry/workers",&record).await;
                if busy.is_disposed() { return; }
                busy.set(false);
                match response {
                    Ok(saved)=>{
                        edit.set(WorkerEdit {relationship_id:Some(saved.id),company_id:saved.company_id,input:WorkerInput::default()});
                        input.set(saved.input);
                        context.dirty.set(false);
                        message.set(Some(if input.with_untracked(|data|data.get(Field::Matricula).is_empty()) {
                            "Vínculo salvo sem matrícula. Revise a identificação antes de associar eventos."
                        } else { "Vínculo salvo." }.into()));
                        search();
                    }
                    Err(error)=>message.set(Some(error)),
                }
            });
        }
    };
    view! {
        <section class="content registry-page">
            <h1>"Trabalhadores e vínculos"</h1>
            <p class="lead">"Uma pessoa pode ter mais de um vínculo de trabalho."</p>
            <div class="registry-layout">
                <section class="payroll-card">
                    <WorkerFilters text status search/>
                    <ul class="registry-list">
                        {move || workers.get().into_iter().map(|record| {
                            let name=record.person.name.clone().unwrap_or_else(||"Nome não informado".into());
                            let matricula=record.input.get(Field::Matricula);
                            let mut subtitle=format!("{} · {} · {}",record.company_name,
                                if matricula.is_empty() { "Matrícula não informada" } else { matricula },
                                record.input.status.unwrap_or_default().label());
                            let admission = record.input.get(Field::Admission);
                            if matricula.is_empty() && !admission.is_empty() {
                                subtitle.push_str(&format!(" · Admissão em {admission}"));
                            }
                            view! {<li><button type="button" class="registry-choice" on:click=move |_| {
                                edit.set(WorkerEdit {relationship_id:Some(record.id),company_id:record.company_id,input:WorkerInput::default()});
                                input.set(record.input.clone());
                                editor_revision.update(|revision| *revision += 1);
                                person_open.set(false);
                                open.set(true);
                            }><strong>{name}</strong><small>{subtitle}</small></button></li>}
                        }).collect_view()}
                    </ul>
                    <Show when=move || !people.with(Vec::is_empty)>
                        <h2>"Pessoas sem vínculo cadastrado"</h2>
                        <ul class="registry-list">
                            {move || people.get().into_iter().map(|person| {
                                let name=person.name.clone().unwrap_or_else(||"Nome não informado".into());
                                let shown_cpf=format_number(IdentifierKind::Cpf, &person.cpf);
                                let link_person=person.clone();
                                view! { <li>
                                    <button class="registry-choice" type="button" on:click=move |_| {
                                        person_edit.set(PersonEdit {id:Some(person.id),cpf:person.cpf.clone(),name:person.name.clone(),birth_date:person.birth_date.clone()});
                                        editor_revision.update(|revision| *revision += 1);
                                        open.set(false); person_open.set(true);
                                    }><strong>{name}</strong><small>{shown_cpf}</small></button>
                                    <button class="registry-secondary" type="button" on:click=move |_|start_link(Some(link_person.clone()))>"Cadastrar vínculo"</button>
                                </li> }
                            }).collect_view()}
                        </ul>
                    </Show>
                    <div class="payroll-actions">
                        <Show when=move || context.inspect(|page|
                            filter.get().map_or(!page.editable.is_empty(), |id|page.editable.contains(&id)))>
                            <button class="primary" type="button" on:click=move |_| start_link(None)>"Novo vínculo"</button>
                        </Show>
                        <Show when=move || context.inspect(|page|page.people)>
                        <button class="registry-secondary" type="button" on:click=move |_| {
                            person_edit.set(PersonEdit {
                                cpf:IdentifierKind::Cpf.normalize(&text.get_untracked()).unwrap_or_default(),
                                ..Default::default()
                            });
                            editor_revision.update(|revision| *revision += 1);
                            open.set(false); person_open.set(true);
                        }>"Cadastrar pessoa sem vínculo"</button>
                        </Show>
                    </div>
                    <Message message/>
                </section>
                <Show when=move || open.get()>
                    <WorkerEditor edit input companies busy save revision=Signal::derive(move || editor_revision.get())
                        writable=Signal::derive(move || context.inspect(|page| {
                            let id=edit.with(|edit|edit.company_id);
                            if id == 0 { !page.editable.is_empty() } else { page.editable.contains(&id) }
                        }))/>
                </Show>
                <Show when=move || person_open.get()>
                    <PersonEditor edit=person_edit busy message search revision=Signal::derive(move || editor_revision.get())/>
                </Show>
            </div>
        </section>
    }.into_any()
}

#[component]
fn WorkerFilters(
    text: RwSignal<String>,
    status: RwSignal<Option<Status>>,
    search: impl Fn() + Clone + Send + Sync + 'static,
) -> AnyView {
    view! {
        <form class="registry-toolbar" on:submit=move |event|{event.prevent_default();search();}>
            <label class="payroll-field">"Buscar trabalhador"
                <input placeholder="Nome, CPF ou matrícula" prop:value=move || text.get()
                    on:input=move |event|text.set(event_target_value(&event))/>
            </label>
            <label class="payroll-field">"Situação"
                <select on:change=move |event|status.set(Status::from_key(&event_target_value(&event)))>
                    <option value="">"Todas"</option>
                    {Status::ALL.iter().map(|status|view!{<option value=status.key()>{status.label()}</option>}).collect_view()}
                </select>
            </label>
            <button class="primary">"Buscar"</button>
        </form>
    }.into_any()
}

#[component]
#[cfg_attr(
    not(all(feature = "hydrate", target_arch = "wasm32")),
    allow(unused_variables)
)]
fn PersonEditor(
    edit: RwSignal<PersonEdit>,
    busy: RwSignal<bool>,
    message: RwSignal<Option<String>>,
    search: impl Fn() + Clone + 'static,
    revision: Signal<u64>,
) -> AnyView {
    view! {
        <form class="payroll-card" method="post" on:submit=move |event: leptos::ev::SubmitEvent| {
            event.prevent_default();
            browser_only! {
                let mut payload=edit.get_untracked();
                let Some(cpf)=IdentifierKind::Cpf.normalize(&payload.cpf) else {
                    message.set(Some("Informe um CPF válido.".into()));
                    return;
                };
                payload.cpf=cpf;
                let search=search.clone();
                busy.set(true);
                leptos::task::spawn_local(async move {
                    let result=api::post::<Person>("/api/registry/people", &payload).await;
                    if busy.is_disposed() {return;}
                    busy.set(false);
                    match result {
                        Ok(saved)=>{
                            edit.set(PersonEdit {id:Some(saved.id),cpf:saved.cpf,name:saved.name,birth_date:saved.birth_date});
                            message.set(Some("Pessoa salva.".into())); search();
                        }
                        Err(error)=>message.set(Some(error)),
                    }
                });
            }
        }>
            <h2>"Cadastro de pessoa"</h2>
            <p class="payroll-help">"O CPF é suficiente para registrar a pessoa. Cadastre o vínculo quando ele puder ser identificado."</p>
            <div class="payroll-fields">
                <label class="payroll-field">"CPF do Trabalhador"
                    <IdentifierInput kind=Signal::derive(||Some(IdentifierKind::Cpf))
                        value=Signal::derive(move ||edit.with(|person|person.cpf.clone()))
                        on_edit=Callback::new(move |cpf|edit.update(|person|person.cpf=cpf))
                        required=Signal::derive(||true) read_only=Signal::derive(move ||edit.with(|person|person.id.is_some())) revision/>
                </label>
                <label class="payroll-field">"Nome do Trabalhador"
                    <input maxlength="300" prop:value=move ||edit.with(|person|person.name.clone().unwrap_or_default())
                        on:input=move |event|edit.update(|person|person.name=Some(event_target_value(&event)))/>
                </label>
                <label class="payroll-field">"Data de Nascimento"
                    <input type="date" prop:value=move ||edit.with(|person|person.birth_date.clone().unwrap_or_default())
                        on:input=move |event|edit.update(|person|person.birth_date=Some(event_target_value(&event)))/>
                </label>
            </div>
            <button class="primary" disabled=move ||busy.get()>"Salvar pessoa"</button>
        </form>
    }.into_any()
}

fn company_options(companies: Vec<Company>, registered_only: bool) -> impl IntoView {
    companies
        .into_iter()
        .filter(|c| !registered_only || c.employer.is_some())
        .map(|company| {
            view! {<option value=company.id.to_string()>{company.legal_name}</option>}
        })
        .collect_view()
}

#[component]
fn WorkerEditor(
    edit: RwSignal<WorkerEdit>,
    input: RwSignal<WorkerInput>,
    companies: RwSignal<Vec<Company>>,
    busy: RwSignal<bool>,
    save: impl Fn(leptos::ev::SubmitEvent) + Clone + 'static,
    revision: Signal<u64>,
    writable: Signal<bool>,
) -> AnyView {
    let context = expect_context::<WorkingCompany>();
    let chosen = move || {
        companies.with(|companies| {
            companies
                .iter()
                .find(|company| company.id == edit.with(|edit| edit.company_id))
                .cloned()
        })
    };
    view! {
        <form class="payroll-card" method="post" on:submit=save
            on:input=move |_| if writable.get_untracked() { context.dirty.set(true); }>
            <h2>"Dados da pessoa e do vínculo"</h2>
            <fieldset class="context-fields" disabled=move || !writable.get()>
            <div class="payroll-fields">
                <label class="payroll-field">"Empresa"
                    <select required prop:value=move || edit.with(|e|if e.company_id==0 {String::new()} else {e.company_id.to_string()})
                        disabled=move || edit.with(|e|e.relationship_id.is_some())
                        on:change=move |event| {
                            let id=event_target_value(&event).parse().unwrap_or(0);
                            edit.update(|edit| edit.company_id=id);
                            input.update(|record| {
                                record.fields.remove(&Field::EmployerKind);
                                record.fields.remove(&Field::EmployerNumber);
                                record.fields.remove(&Field::EstablishmentKind);
                                record.fields.remove(&Field::EstablishmentNumber);
                                if let Some(employer)=chosen().and_then(|c|c.employer) {
                                    record.fields.insert(Field::EmployerKind,employer.kind);
                                    record.fields.insert(Field::EmployerNumber,employer.number);
                                }
                            });
                        }>
                        <option value="">"Selecione"</option>
                        {move || company_options(companies.get(),true)}
                    </select>
                </label>
                <label class="payroll-field">"Selecionar estabelecimento cadastrado"
                    <select on:change=move |event| {
                        let value=event_target_value(&event);
                        if let Some((kind,number))=value.split_once(':') {
                            input.update(|record| {
                                record.fields.insert(Field::EstablishmentKind,kind.into());
                                record.fields.insert(Field::EstablishmentNumber,number.into());
                            });
                        }
                    }>
                        <option value="">"Selecione ou informe abaixo"</option>
                        {move || chosen().into_iter().flat_map(|company|company.establishments).map(|site| {
                            let key=format!("{}:{}",site.registration.kind,site.registration.number);
                            let name=site.label.unwrap_or_else(||display_registration(&site.registration,false));
                            view!{<option value=key>{name}</option>}
                        }).collect_view()}
                    </select>
                </label>
            </div>
            <p class="payroll-help">"Preencha a matrícula quando o vínculo tiver uma. A identificação por CPF não associa vínculos automaticamente."</p>
            <WorkerFields input include_employer=false changed=RwSignal::new(false) revision/>
            <Show when=move || writable.get()>
                <button class="primary" disabled=move || busy.get()>"Salvar vínculo"</button>
            </Show>
            </fieldset>
        </form>
    }.into_any()
}

#[cfg_attr(
    not(all(feature = "hydrate", target_arch = "wasm32")),
    allow(unused_variables)
)]
fn refresh_workers(
    workers: RwSignal<Vec<WorkerRecord>>,
    message: RwSignal<Option<String>>,
    text: String,
    company_id: Option<i64>,
    status: Option<Status>,
) {
    browser_only! {
        leptos::task::spawn_local(async move {
            let response=api::post::<Vec<WorkerRecord>>("/api/registry/workers/search",&Search {text,company_id,status}).await;
            if !workers.is_disposed(){
                match response {Ok(new)=>workers.set(new),Err(error)=>message.set(Some(error))}
            }
        });
    }
}

#[cfg_attr(
    not(all(feature = "hydrate", target_arch = "wasm32")),
    allow(unused_variables)
)]
fn refresh_people(people: RwSignal<Vec<Person>>, message: RwSignal<Option<String>>, text: String) {
    browser_only! {
        leptos::task::spawn_local(async move {
            let response=api::post::<Vec<Person>>("/api/registry/people/search",
                &Search {text,company_id:None,status:None}).await;
            if !people.is_disposed() {
                match response {Ok(new)=>people.set(new),Err(error)=>message.set(Some(error))}
            }
        });
    }
}

#[component]
fn WorkerFields(
    input: RwSignal<WorkerInput>,
    include_employer: bool,
    changed: RwSignal<bool>,
    #[prop(optional)] revision: Signal<u64>,
) -> AnyView {
    view! {
        <div class="payroll-fields registry-fields">
            {Field::ALL.iter().copied().filter(move |field|include_employer || !matches!(field,Field::EmployerKind|Field::EmployerNumber)).map(|field| {
                let save = move |value| {
                    input.update(|record| {record.fields.insert(field, value);});
                    changed.set(true);
                };
                let current = Signal::derive(move || input.with(|record| record.get(field).to_owned()));
                if field.is_tax_identifier() {
                    view! {
                        <label class="payroll-field">{field.label()}
                            <IdentifierInput kind=Signal::derive(move || input.with(|record| worker_identifier_kind(record, field)))
                                value=current on_edit=Callback::new(save)
                                required=Signal::derive(move || field != Field::EstablishmentNumber ||
                                    input.with(|record| !record.get(Field::EstablishmentKind).is_empty())) revision/>
                        </label>
                    }.into_any()
                } else if matches!(field, Field::EmployerKind | Field::EstablishmentKind) {
                    view! {
                        <label class="payroll-field">{field.label()}
                            <select required=field==Field::EmployerKind prop:value=move || current.get()
                                on:change=move |event|{
                                    let kind=event_target_value(&event);
                                    if field==Field::EstablishmentKind && kind.is_empty() {
                                        input.update(|data| {data.fields.remove(&Field::EstablishmentNumber);});
                                    }
                                    save(kind);
                                }>
                                <option value="">{if field == Field::EmployerKind {"Selecione"} else {"Não informado"}}</option>
                                <option value="1">{if field == Field::EmployerKind { "Raiz do CNPJ" } else { "CNPJ completo" }}</option>
                                {if field == Field::EmployerKind {
                                    view!{<option value="2">"CPF"</option>}.into_any()
                                } else {
                                    view!{<option value="3">"CAEPF"</option><option value="4">"CNO"</option>}.into_any()
                                }}
                            </select>
                        </label>
                    }.into_any()
                } else {
                    view! {
                        <label class="payroll-field">{field.label()}
                            <input type="text" maxlength="300" placeholder=field.is_date().then_some("DD-MM-AAAA")
                                prop:value=move || current.get() on:input=move |event|save(event_target_value(&event))/>
                        </label>
                    }.into_any()
                }
            }).collect_view()}
            <label class="payroll-field">"Situação do vínculo"
                <select prop:value=move || input.with(|record|record.status.map(Status::key).unwrap_or_default())
                    on:change=move |event|{
                        input.update(|record|record.status=Status::from_key(&event_target_value(&event)));
                        changed.set(true);
                    }>
                    <option value="">"Manter situação ou usar Indefinido"</option>
                    {Status::ALL.iter().map(|status|view!{<option value=status.key()>{status.label()}</option>}).collect_view()}
                </select>
            </label>
        </div>
    }.into_any()
}

fn worker_identifier_kind(input: &WorkerInput, field: Field) -> Option<IdentifierKind> {
    match field {
        Field::Cpf => Some(IdentifierKind::Cpf),
        Field::EmployerNumber => IdentifierKind::employer(input.get(Field::EmployerKind)),
        Field::EstablishmentNumber => {
            IdentifierKind::establishment(input.get(Field::EstablishmentKind))
        }
        _ => None,
    }
}

#[cfg(any(test, all(feature = "hydrate", target_arch = "wasm32")))]
fn worker_payload(mut input: WorkerInput) -> Result<WorkerInput, Field> {
    for field in [
        Field::Cpf,
        Field::EmployerNumber,
        Field::EstablishmentNumber,
    ] {
        if field == Field::EstablishmentNumber
            && input.get(Field::EstablishmentKind).is_empty()
            && input.get(field).is_empty()
        {
            continue;
        }
        let normalized = worker_identifier_kind(&input, field)
            .and_then(|kind| kind.normalize(input.get(field)))
            .ok_or(field)?;
        input.fields.insert(field, normalized);
    }
    Ok(input)
}

#[component]
fn Message(message: RwSignal<Option<String>>) -> impl IntoView {
    view! {<div role="status" class="registry-message">{move || message.get()}</div>}
}

macro_rules! browser_only {
    ($($body:tt)*) => { #[cfg(all(feature="hydrate",target_arch="wasm32"))] { $($body)* } };
}
pub(crate) use browser_only;

#[cfg(all(feature = "hydrate", target_arch = "wasm32"))]
fn form_data(
    form: NodeRef<leptos::html::Form>,
    message: RwSignal<Option<String>>,
) -> Option<web_sys::FormData> {
    let result = form
        .get_untracked()
        .and_then(|form| web_sys::FormData::new_with_form(&form).ok());
    if result.is_none() {
        message.set(Some("Não foi possível ler o formulário.".into()));
    }
    result
}
#[cfg(all(feature = "hydrate", target_arch = "wasm32"))]
fn form_registration(data: &web_sys::FormData, employer: bool) -> Result<Option<Registration>, ()> {
    let (kind, number, format) = if employer {
        let kind = value(data, "employer_kind");
        let format = registration_input::registration_format(true, &kind);
        (kind, value(data, "employer_number"), format)
    } else {
        let kind = value(data, "establishment_kind");
        let format = IdentifierKind::establishment(&kind);
        (kind, value(data, "establishment_number"), format)
    };
    if number.is_empty() {
        return Ok(None);
    }
    let number = format
        .and_then(|format| format.normalize(&number))
        .ok_or(())?;
    let kind = if kind == "cnpj_root" {
        "1".into()
    } else {
        kind
    };
    Ok(Some(Registration { kind, number }))
}

#[cfg(any(
    all(test, feature = "ssr"),
    all(feature = "hydrate", target_arch = "wasm32")
))]
fn company_registrations(
    mut employer: Option<Registration>,
    mut establishment: Option<Registration>,
) -> Result<(Option<Registration>, Option<Registration>), ()> {
    if let Some(company) = employer
        .as_mut()
        .filter(|reg| reg.kind == "1" && reg.number.len() == IdentifierKind::Cnpj.width())
    {
        if establishment.as_ref().is_some_and(|site| site != company) {
            return Err(());
        }
        establishment = Some(company.clone());
        company.number.truncate(IdentifierKind::CnpjRoot.width());
    }
    Ok((employer, establishment))
}

#[cfg(all(feature = "hydrate", target_arch = "wasm32"))]
fn value(data: &web_sys::FormData, name: &str) -> String {
    data.get(name).as_string().unwrap_or_default()
}

#[cfg(all(feature = "hydrate", target_arch = "wasm32"))]
pub(crate) mod api {
    use gloo_net::http::{Request, RequestBuilder, Response};
    use serde::{de::DeserializeOwned, Serialize};
    const FAILURE: &str = "Não foi possível comunicar com o cadastro.";
    #[derive(serde::Deserialize)]
    struct Problem {
        message: String,
    }
    async fn check(response: Response) -> Result<Response, String> {
        if response.ok() {
            Ok(response)
        } else {
            Err(response
                .json::<Problem>()
                .await
                .map(|p| p.message)
                .unwrap_or_else(|_| FAILURE.into()))
        }
    }
    async fn json<T: DeserializeOwned>(response: Response) -> Result<T, String> {
        check(response)
            .await?
            .json()
            .await
            .map_err(|_| FAILURE.into())
    }
    fn session(request: RequestBuilder) -> RequestBuilder {
        crate::csrf_header(request.header("x-esocial-request", "1"))
    }
    pub async fn get<T: DeserializeOwned>(url: &str) -> Result<T, String> {
        json(
            session(Request::get(url))
                .send()
                .await
                .map_err(|_| FAILURE.to_owned())?,
        )
        .await
    }
    pub async fn post<T: DeserializeOwned>(url: &str, data: &impl Serialize) -> Result<T, String> {
        send(session(Request::post(url)), data).await
    }
    pub async fn download(url: &str, data: &impl Serialize) -> Result<(), String> {
        use wasm_bindgen::JsCast;
        let unavailable = || "Não foi possível baixar a planilha.".to_owned();
        let response = session(Request::post(url))
            .json(data)
            .map_err(|_| unavailable())?
            .send()
            .await
            .map_err(|_| unavailable())?;
        let response = check(response).await?;
        let filename = response
            .headers()
            .get("content-disposition")
            .and_then(|header| {
                header
                    .split_once("filename=")
                    .map(|(_, name)| name.trim_matches('"').to_owned())
            })
            .filter(|name| {
                name.ends_with(".xlsx")
                    && name
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
            })
            .unwrap_or_else(|| "horas-extras.xlsx".into());
        let bytes = response.binary().await.map_err(|_| unavailable())?;
        let buffer = leptos::web_sys::js_sys::Uint8Array::from(bytes.as_slice());
        let parts = leptos::web_sys::js_sys::Array::new();
        parts.push(&buffer);
        let blob = web_sys::Blob::new_with_u8_array_sequence(&parts).map_err(|_| unavailable())?;
        let document = leptos::prelude::document();
        let anchor = document
            .create_element("a")
            .map_err(|_| unavailable())?
            .dyn_into::<web_sys::HtmlAnchorElement>()
            .map_err(|_| unavailable())?;
        let body = document.body().ok_or_else(unavailable)?;
        let link = web_sys::Url::create_object_url_with_blob(&blob).map_err(|_| unavailable())?;
        anchor.set_href(&link);
        anchor.set_download(&filename);
        if body.append_child(&anchor).is_err() {
            let _ = web_sys::Url::revoke_object_url(&link);
            return Err(unavailable());
        }
        anchor.click();
        anchor.remove();
        leptos::prelude::set_timeout(
            move || {
                let _ = web_sys::Url::revoke_object_url(&link);
            },
            std::time::Duration::from_secs(30),
        );
        Ok(())
    }

    pub async fn put<T: DeserializeOwned>(url: &str, data: &impl Serialize) -> Result<T, String> {
        send(session(Request::put(url)), data).await
    }
    async fn send<T: DeserializeOwned>(
        request: RequestBuilder,
        data: &impl Serialize,
    ) -> Result<T, String> {
        let response = request
            .json(data)
            .map_err(|_| FAILURE.to_owned())?
            .send()
            .await
            .map_err(|_| FAILURE.to_owned())?;
        json(response).await
    }
    pub async fn multipart<T: DeserializeOwned>(
        url: &str,
        data: web_sys::FormData,
    ) -> Result<T, String> {
        let response = session(Request::post(url))
            .body(data)
            .map_err(|_| FAILURE.to_owned())?
            .send()
            .await
            .map_err(|_| FAILURE.to_owned())?;
        json(response).await
    }
    pub async fn delete(url: &str) -> Result<(), String> {
        check(
            session(Request::delete(url))
                .send()
                .await
                .map_err(|_| FAILURE.to_owned())?,
        )
        .await?;
        Ok(())
    }
}

#[cfg(all(test, feature = "ssr"))]
mod tests {
    use super::*;

    #[test]
    fn complete_company_cnpj_supplies_the_root_and_preserves_the_full_number() {
        let full = Registration {
            kind: "1".into(),
            number: "00A1B2C3D4E598".into(),
        };
        let (root, site) = company_registrations(Some(full.clone()), None).unwrap();
        assert_eq!(root.as_ref().unwrap().number, "00A1B2C3");
        assert_eq!(site.as_ref(), Some(&full));
        assert_eq!(
            company_registrations(root.clone(), site.clone()).unwrap(),
            (root, site)
        );
        let other = Registration {
            kind: "1".into(),
            number: "00A1B2C3000199".into(),
        };
        assert!(company_registrations(Some(full), Some(other)).is_err());
    }

    #[test]
    fn worker_json_uses_canonical_identifiers_and_preserves_matricula() {
        let mut input = WorkerInput {
            fields: [
                (Field::Cpf, "012.345.678-90"),
                (Field::EmployerKind, "1"),
                (Field::EmployerNumber, "00.a1b.2c3"),
                (Field::EstablishmentKind, "1"),
                (Field::EstablishmentNumber, "00.a1b.2c3/d4e5-98"),
                (Field::Matricula, "001-A/2"),
            ]
            .into_iter()
            .map(|(field, value)| (field, value.to_owned()))
            .collect(),
            ..Default::default()
        };
        let body = serde_json::to_value(worker_payload(input.clone()).unwrap()).unwrap();
        assert_eq!(body["fields"]["cpf"], "01234567890");
        assert_eq!(body["fields"]["employer_number"], "00A1B2C3");
        assert_eq!(body["fields"]["establishment_number"], "00A1B2C3D4E598");
        assert_eq!(body["fields"]["matricula"], "001-A/2");
        input.fields.insert(Field::Cpf, "012.345@678-90".into());
        assert_eq!(worker_payload(input).unwrap_err(), Field::Cpf);
    }
}
