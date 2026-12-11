#[cfg(all(feature = "hydrate", target_arch = "wasm32"))]
use crate::registry::api;
use crate::registry::{browser_only, registration_input::format_number};
use leptos::prelude::*;
use leptos_router::components::A;
use platform_core::identifier::IdentifierKind;
use serde::Deserialize;

#[derive(Clone, Default, Deserialize)]
struct Queue {
    items: Vec<Pending>,
    more: bool,
}

#[derive(Clone, Deserialize)]
struct Pending {
    hash: String,
    group: Option<i32>,
    company_id: Option<i64>,
    company: Option<String>,
    cpf: Option<String>,
    worker: Option<String>,
    competence: Option<String>,
    matricula: Option<String>,
    category: Option<String>,
    demonstrative: Option<String>,
    issue: String,
    effective: bool,
    event_type: Option<String>,
    event_date: Option<String>,
    evidence_name: Option<String>,
    evidence_birth: Option<String>,
    import_id: Option<String>,
}

#[cfg(all(feature = "hydrate", target_arch = "wasm32"))]
#[derive(Deserialize)]
struct Relationship {
    id: i64,
    matricula: Option<String>,
    admission: Option<String>,
    termination: Option<String>,
    status: Option<String>,
}

#[derive(Clone, Copy)]
struct Screen {
    offset: RwSignal<i64>,
    refresh: RwSignal<usize>,
    update: RwSignal<Option<String>>,
}

#[component]
pub(crate) fn PendingPage() -> AnyView {
    #[cfg(all(feature = "hydrate", target_arch = "wasm32"))]
    let context = expect_context::<crate::working_company::WorkingCompany>();
    let queue = RwSignal::new(None::<Queue>);
    let error = RwSignal::new(None::<String>);
    let loading = RwSignal::new(false);
    let screen = Screen {
        offset: RwSignal::new(0),
        refresh: RwSignal::new(0),
        update: RwSignal::new(None),
    };
    browser_only! {
        Effect::watch(move || context.active(), move |_,_,_| {
            queue.set(None);
            screen.offset.set(0);
            screen.refresh.update(|n|*n+=1);
        }, false);
        Effect::new(move |_| {
            let company = context.active();
            let update = screen.refresh.get();
            let offset = screen.offset.get();
            loading.set(true);
            error.set(None);
            leptos::task::spawn_local(async move {
                let company = company.map(|id| format!("&empresa={id}")).unwrap_or_default();
                let result = api::get(&format!("/api/esocial/pendencias?offset={offset}{company}")).await;
                if queue.is_disposed() || offset != screen.offset.get_untracked()
                    || update != screen.refresh.get_untracked() { return; }
                loading.set(false);
                match result {
                    Ok(page) => queue.set(Some(page)),
                    Err(problem) => {
                        queue.set(None);
                        error.set(Some(problem));
                    }
                }
            });
        });
    }
    view! {
        <section class="content">
            <h1>"Pendências do eSocial"</h1>
            <p class="lead">"Revise vínculos sem associação e eventos que aguardam validação ou reconciliação."</p>
            <div class="payroll-actions">
                <button class="registry-secondary" type="button" disabled=move || loading.get()
                    on:click=move |_| screen.refresh.update(|value| *value+=1)>"Atualizar pendências"</button>
            </div>
            <p role="status">{move || if loading.get() {Some("Consultando pendências…".into())} else {screen.update.get()}}</p>
            {move || error.get().map(|message|view!{<p role="alert" class="notice">{message}</p>})}
            {move || queue.get().map(|page|view!{
                {page.items.is_empty().then_some("Nenhuma pendência encontrada nesta página.")}
                <div class="payroll-table-wrap" tabindex="0" role="region" aria-label="Pendências de vínculo"><table class="payroll-table">
                    <thead><tr><th scope="col">"Empresa / trabalhador"</th><th scope="col">"Competência / data"</th>
                        <th scope="col">"Origem"</th><th scope="col">"Situação"</th><th scope="col">"Ações"</th></tr></thead>
                    <tbody>{page.items.into_iter().map(|item|view!{<PendingRow item screen/>}).collect_view()}</tbody>
                </table></div>
                <div class="payroll-actions">
                    <button type="button" class="registry-secondary" disabled=move || loading.get() || screen.offset.get()==0
                        on:click=move |_|screen.offset.update(|offset|*offset=(*offset-50).max(0))>"Anterior"</button>
                    <span>{move ||format!("Página {}",screen.offset.get()/50+1)}</span>
                    <button type="button" class="registry-secondary" disabled=move || loading.get() || !page.more
                        on:click=move |_|screen.offset.update(|offset|*offset+=50)>"Próxima"</button>
                </div>
            })}
        </section>
    }.into_any()
}

fn label(issue: &str) -> &'static str {
    match issue {
        "absence_end_without_start" => "Término de afastamento sem início confirmado",
        "absence_ambiguous_boundaries" => "Datas de afastamento conflitantes",
        "absence_unresolved_link" | "absence_missing_relationship_identity" => {
            "Vínculo do afastamento a identificar"
        }
        "absence_invalid_evidence" => "Evidência de afastamento incompleta ou inválida",
        "matricula_missing" => "Remuneração sem matrícula",
        "person_unresolved" => "Pessoa a cadastrar",
        "company_unresolved" => "Empresa a vincular",
        "relationship_unresolved" => "Vínculo a identificar",
        "invalid_remuneration_items" => "Dados de remuneração inválidos",
        "invalid_accepted_document" => "Evento aceito com dados inválidos",
        "invalid_scope" => "Identificação do evento inválida",
        "missing_reference" | "missing_target" => "Evento relacionado ausente",
        "missing_target_receipt" => {
            "Recibo do evento original ausente. Confira os arquivos anteriores."
        }
        "missing_reference_receipt" | "invalid_receipt_reference" => {
            "Referência ao recibo ausente ou inválida"
        }
        "unverified_receipt" => "Recebimento pelo eSocial sem comprovação",
        "invalid_employer_or_environment"
        | "receipt_employer_mismatch"
        | "receipt_environment_mismatch"
        | "receipt_event_mismatch" => "Empregador ou ambiente diverge no evento ou no recibo",
        "invalid_worker_cpf" | "invalid_matricula" => "CPF ou matrícula do evento inválido",
        "invalid_effective_date" | "event_outside_relationship" => {
            "Data do evento inválida ou fora da vigência do vínculo"
        }
        "invalid_contract_amount" => "Salário ou jornada do evento inválido",
        "person_missing_name" => "O evento não identifica o nome do trabalhador",
        "person_conflicting_names" | "person_registry_name_conflict" => {
            "Nome do trabalhador divergente. Revise o cadastro."
        }
        "person_conflicting_birth_dates" | "person_registry_birth_conflict" => {
            "Data de nascimento divergente. Revise o cadastro."
        }
        "relationship_missing" => "Vínculo sem admissão identificada",
        "relationship_conflict" | "relationship_ambiguous" => {
            "Matrícula com vínculos conflitantes. Revise o cadastro."
        }
        "relationship_admission_conflict" => "Admissão do evento diverge do cadastro",
        "relationship_termination_conflict" | "relationship_competing_terminations" => {
            "Datas de desligamento divergentes"
        }
        "contract_registry_conflict" => "Dados contratuais divergem do cadastro confirmado",
        "incompatible_receipt_scope" => "Recibo referenciado pertence a outro escopo",
        _ => "Reconciliação a revisar",
    }
}

#[component]
#[cfg_attr(
    not(all(feature = "hydrate", target_arch = "wasm32")),
    allow(unused_variables)
)]
fn PendingRow(item: Pending, screen: Screen) -> AnyView {
    let cpf = item
        .cpf
        .as_deref()
        .map(|cpf| format_number(IdentifierKind::Cpf, cpf));
    let registry = item
        .company_id
        .zip(item.cpf.as_ref())
        .map(|(company, cpf)| {
            format!("/departamento-pessoal/trabalhadores?empresa={company}&cpf={cpf}")
        });
    let attach = item.effective
        && item.company_id.is_some()
        && item.group.is_some()
        && matches!(
            item.issue.as_str(),
            "matricula_missing" | "relationship_unresolved"
        );
    let source = item.group.map(|group| (item.hash, group));
    let info = [
        item.event_type,
        item.matricula.map(|value| format!("Matrícula {value}")),
        item.category.map(|value| format!("Categoria {value}")),
        item.demonstrative
            .map(|value| format!("Demonstrativo {value}")),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" · ");
    view! {
        <tr>
            <th scope="row">{item.company.unwrap_or_else(||"Empresa a vincular".into())}
                <small class="payroll-partial">{item.worker} {cpf}</small>
                {item.evidence_name.map(|name| view! { <small class="payroll-partial">{format!("Nome no evento: {name}")}</small> })}
                {item.evidence_birth.map(|date| view! { <small class="payroll-partial">{format!("Nascimento no evento: {date}")}</small> })}
            </th>
            <td>{item.competence.or(item.event_date)}</td><td>{info}</td><td>{label(&item.issue)}</td>
            <td class="ingest-outcome">
                {registry.map(|href|view!{<A href=href>"Revisar cadastro"</A>})}
                {(item.company_id.is_none() && item.issue == "company_unresolved").then(||view!{<A href="/empresas">"Revisar empresas"</A>})}
                {(!item.effective).then(||view!{<A href=item.import_id.map(|id| format!("/esocial/importacoes#importacao-{id}")).unwrap_or_else(|| "/esocial/importacoes".into())>"Conferir importações"</A>})}
                {source.filter(|_|attach).map(|(hash,group)|view!{<LinkRelationship hash group screen/>})}
            </td>
        </tr>
    }.into_any()
}

#[component]
#[cfg_attr(
    not(all(feature = "hydrate", target_arch = "wasm32")),
    allow(unused_variables)
)]
fn LinkRelationship(hash: String, group: i32, screen: Screen) -> impl IntoView {
    let choices = RwSignal::new(None::<Vec<(i64, String)>>);
    let working = RwSignal::new(false);
    let selected = RwSignal::new(0_i64);
    let problem = RwSignal::new(None::<String>);
    let lookup_hash = hash.clone();
    let lookup = move |_| {
        browser_only! {
            working.set(true);
            problem.set(None);
            let path = format!("/api/esocial/pendencias/vinculos?hash={lookup_hash}&group={group}");
            leptos::task::spawn_local(async move {
                let result = api::get::<Vec<Relationship>>(&path).await;
                if working.is_disposed() {return;}
                working.set(false);
                match result {
                    Ok(rows) => choices.set(Some(rows.into_iter().map(|row| {
                        let status = row.status.as_deref().and_then(module_esocial::registry::Status::from_key)
                            .unwrap_or_default().label();
                        (row.id,format!("{} · {} a {} · {} · Vínculo {}",
                            row.matricula.as_deref().unwrap_or("Sem matrícula"),row.admission.as_deref().unwrap_or("—"),
                            row.termination.as_deref().unwrap_or("—"),status,row.id))
                    }).collect())),
                    Err(error) => problem.set(Some(error)),
                }
            });
        }
    };
    let save = move |_| {
        browser_only! {
            let target = selected.get_untracked();
            if target <= 0 || working.get_untracked() {return;}
            working.set(true);
            problem.set(None);
            let payload = (hash.clone(),group,target);
            leptos::task::spawn_local(async move {
                #[derive(serde::Serialize)]
                struct Resolution { hash:String, group:i32, relationship_id:i64 }
                let result = api::post::<()>("/api/esocial/pendencias/vincular", &Resolution{
                    hash:payload.0,group:payload.1,relationship_id:payload.2
                }).await;
                if working.is_disposed(){return;}
                working.set(false);
                match result {
                    Ok(())=>{
                        screen.update.set(Some("Remuneração vinculada.".into()));
                        screen.refresh.update(|value|*value+=1);
                    }
                    Err(error)=>problem.set(Some(error)),
                }
            });
        }
    };
    view! {
        <div>
            <button type="button" class="registry-secondary" disabled=move ||working.get() on:click=lookup>"Selecionar vínculo"</button>
            {move || choices.get().map(|rows| if rows.is_empty() {
                view! {<p>"Cadastre ou corrija o vínculo da pessoa antes de associar a remuneração."</p>}.into_any()
            } else {
                let save=save.clone();
                view! {
                    <label class="payroll-field">"Vínculo confirmado"
                        <select on:change=move |event|selected.set(event_target_value(&event).parse().unwrap_or(0))>
                            <option value="">"Selecione"</option>
                            {rows.into_iter().map(|(id,label)|view!{<option value=id.to_string()>{label}</option>}).collect_view()}
                        </select>
                    </label>
                    <button type="button" class="primary" disabled=move ||working.get()||selected.get()==0 on:click=save>"Vincular remuneração"</button>
                }.into_any()
            })}
            {move || problem.get().map(|message|view!{<p role="alert">{message}</p>})}
        </div>
    }
}
