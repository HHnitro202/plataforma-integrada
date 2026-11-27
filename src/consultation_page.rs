use crate::{
    esocial::{currency, number},
    registry::{browser_only, registration_input::format_number},
};
use leptos::prelude::*;
use leptos_router::components::A;
#[cfg(all(feature = "hydrate", target_arch = "wasm32"))]
use leptos_router::hooks::use_query_map;
use module_esocial::rubrics::Options;
use module_esocial::{consultation::*, model::Decimal, registry::Status};
use platform_core::identifier::IdentifierKind;

#[cfg(all(feature = "hydrate", target_arch = "wasm32"))]
use crate::registry::api;

#[derive(Clone, Copy, PartialEq)]
enum Tab {
    Monthly,
    Rubrics,
    Percentage,
}

#[derive(Clone, Copy)]
struct Screen {
    query: RwSignal<Query>,
    applied: RwSignal<Option<Query>>,
    result: RwSignal<Option<Report>>,
    companies: RwSignal<Vec<CompanyOption>>,
    competences: RwSignal<Vec<String>>,
    percentage: RwSignal<String>,
    error: RwSignal<Option<String>>,
    busy: RwSignal<bool>,
    period_busy: RwSignal<bool>,
    periods_loaded: RwSignal<bool>,
    tab: RwSignal<Tab>,
    rules_open: RwSignal<bool>,
    catalog_options: RwSignal<Options>,
}

impl Screen {
    fn consult(self) {
        let mut query = self.query.get_untracked();
        match parse_percentage(&self.percentage.get_untracked()) {
            Some(rate) => query.rate = rate,
            None => {
                self.error
                    .set(Some("Informe um percentual de zero a 100%.".into()));
                return;
            }
        }
        query.page = 1;
        query.worker = None;
        self.load(query);
    }

    #[cfg_attr(
        not(all(feature = "hydrate", target_arch = "wasm32")),
        allow(unused_variables)
    )]
    fn load(self, query: Query) {
        browser_only! {
            if self.busy.get_untracked() { return; }
            self.busy.set(true);
            self.error.set(None);
            leptos::task::spawn_local(async move {
                let result = api::post("/api/esocial/consulta", &query).await;
                if self.result.is_disposed() { return; }
                self.busy.set(false);
                // Selecting a different company invalidates any in-flight result.
                if query.company_id != self.query.with_untracked(|draft| draft.company_id) { return; }
                match result {
                    Ok(report) => {
                        self.applied.set(Some(query));
                        self.result.set(Some(report));
                    }
                    Err(error) => self.error.set(Some(error)),
                }
            });
        }
    }

    fn company(self, company_id: i64) {
        self.query.update(|query| {
            query.company_id = company_id;
            query.first.clear();
            query.last.clear();
            query.overrides.clear();
            query.reference_profile = false;
            query.catalog_id = None;
            query.profile_id = None;
        });
        self.applied.set(None);
        self.result.set(None);
        self.error.set(None);
        self.percentage.set(String::new());
        self.competences.set(Vec::new());
        self.period_busy.set(company_id > 0);
        self.periods_loaded.set(false);
        browser_only! {
            if company_id == 0 { return; }
            leptos::task::spawn_local(async move {
                let result = api::post::<Vec<String>>(
                    "/api/esocial/consulta/competencias",
                    &std::collections::BTreeMap::from([("company_id", company_id)]),
                ).await;
                if self.query.is_disposed() || self.query.with_untracked(|q| q.company_id) != company_id { return; }
                self.period_busy.set(false);
                match result {
                    Ok(periods) => {
                        self.query.update(|q| {
                            q.first = periods.first().cloned().unwrap_or_default();
                            q.last = periods.last().cloned().unwrap_or_default();
                        });
                        self.competences.set(periods);
                        self.periods_loaded.set(true);
                    }
                    Err(error) => self.error.set(Some(error)),
                }
            });
        }
    }

    fn change_filter(self, change: impl FnOnce(&mut Query)) {
        self.query.update(change);
        if self.applied.with_untracked(Option::is_some) {
            self.consult();
        }
    }

    fn page(self, page: usize) {
        if let Some(mut query) = self.applied.get_untracked() {
            query.page = page;
            query.worker = None;
            self.load(query);
        }
    }

    fn worker(self, key: WorkerKey) {
        if let Some(mut query) = self.applied.get_untracked() {
            query.worker = Some(key);
            query.page = self
                .result
                .with_untracked(|r| r.as_ref().map_or(1, |r| r.page));
            self.load(query);
        }
    }

    fn change_rule(self, rubric: Rubric, monetary: bool, checked: bool) {
        let Some(mut query) = self.applied.get_untracked() else {
            return;
        };
        let mut rule = query
            .overrides
            .iter()
            .find(|entry| entry.rubric == rubric.key)
            .cloned()
            .unwrap_or(Inclusion {
                rubric: rubric.key,
                include_value: None,
                count_hours: None,
            });
        if monetary {
            rule.include_value = Some(checked);
        } else {
            rule.count_hours = Some(checked);
        }
        query
            .overrides
            .retain(|current| current.rubric != rule.rubric);
        query.overrides.push(rule);
        self.query.update(|draft| {
            if draft.reference_profile == query.reference_profile
                && draft.catalog_id == query.catalog_id
                && draft.profile_id == query.profile_id
                && draft.company_id == query.company_id
            {
                draft.overrides.clone_from(&query.overrides);
            }
        });
        self.load(query);
    }
}

fn parse_percentage(value: &str) -> Option<Option<Decimal>> {
    if value.trim().is_empty() {
        return Some(None);
    }
    let percentage = Decimal::from_str_exact(&value.trim().replace(',', "."))
        .ok()?
        .normalize();
    if percentage.is_sign_negative() || percentage > 100.into() {
        return None;
    }
    Decimal::try_from_i128_with_scale(percentage.mantissa(), percentage.scale() + 2)
        .ok()
        .map(Some)
}

#[component]
pub(crate) fn ConsultationPage() -> AnyView {
    let screen = Screen {
        query: RwSignal::new(Query::default()),
        applied: RwSignal::new(None),
        result: RwSignal::new(None),
        companies: RwSignal::new(Vec::new()),
        competences: RwSignal::new(Vec::new()),
        percentage: RwSignal::new(String::new()),
        error: RwSignal::new(None),
        busy: RwSignal::new(false),
        period_busy: RwSignal::new(false),
        periods_loaded: RwSignal::new(false),
        tab: RwSignal::new(Tab::Monthly),
        rules_open: RwSignal::new(false),
        catalog_options: RwSignal::new(Options::default()),
    };
    #[cfg(all(feature = "hydrate", target_arch = "wasm32"))]
    let route = use_query_map();
    Effect::new(move |_| {
        browser_only! {
            let requested = route.with_untracked(|params| params.get("empresa").and_then(|id| id.parse::<i64>().ok()));
            leptos::task::spawn_local(async move {
                let options = api::get("/api/esocial/rubricas").await;
                if screen.catalog_options.is_disposed() { return; }
                match options { Ok(options) => screen.catalog_options.set(options), Err(error) => screen.error.set(Some(error)) }
            });
            leptos::task::spawn_local(async move {
                let result = api::get::<Vec<CompanyOption>>("/api/esocial/consulta/empresas").await;
                if screen.companies.is_disposed() { return; }
                match result {
                    Ok(companies) => {
                        let initial = requested.filter(|id| companies.iter().any(|company| company.id == *id));
                        screen.companies.set(companies);
                        if let Some(id) = initial { screen.company(id); }
                    }
                    Err(error) => screen.error.set(Some(error)),
                }
            });
        }
    });
    view! {
        <section class="content registry-page consultation-page">
            <div class="section-head"><h1>"Consulta de horas extras"</h1>
                <A href=move || { let id=screen.query.with(|q|q.company_id); if id>0 {format!("/esocial/rubricas?empresa={id}")} else {"/esocial/rubricas".into()} }>"Gerenciar catálogos e perfis"</A>
            </div>
            <Filters screen/>
            {move || screen.error.get().map(|error| view!{<p role="alert" class="notice">{error}</p>})}
            <p role="status">{move || (screen.busy.get() || screen.period_busy.get()).then_some("Consultando remuneração…")}</p>
            {move || screen.result.get().map(|report| view!{<Results screen report/>})}
        </section>
    }.into_any()
}

#[component]
fn Filters(screen: Screen) -> AnyView {
    let query = screen.query;
    view! {
        <form class="payroll-card" on:submit=move |event| {event.prevent_default(); screen.consult();}>
            <div class="payroll-fields">
                <label class="payroll-field">"Empresa"
                    <select required disabled=move || screen.busy.get()
                        prop:value=move || query.with(|q| if q.company_id > 0 { q.company_id.to_string() } else { String::new() })
                        on:change=move |event| screen.company(event_target_value(&event).parse().unwrap_or(0))>
                        <option value="">"Selecione"</option>
                        {move || screen.companies.get().into_iter().map(|company| view! {
                            <option value=company.id.to_string()>{company.name}</option>
                        }).collect_view()}
                    </select>
                </label>
                <label class="payroll-field">"Agrupamento"
                    <select on:change=move |event| query.update(|q| q.group = if event_target_value(&event) == "relationship" {GroupBy::Relationship} else {GroupBy::Person})>
                        <option value="person">"Por CPF"</option>
                        <option value="relationship">"Por vínculo"</option>
                    </select>
                </label>
                <label class="payroll-field">"Competência inicial"
                    <input type="month" required prop:value=move || query.with(|q|q.first.clone())
                        on:input=move |event| query.update(|q|q.first=event_target_value(&event))/>
                </label>
                <label class="payroll-field">"Competência final"
                    <input type="month" required prop:value=move || query.with(|q|q.last.clone())
                        on:input=move |event| query.update(|q|q.last=event_target_value(&event))/>
                </label>
                <label class="payroll-field">"Nome"
                    <input maxlength="300" on:input=move |event| query.update(|q|q.name=event_target_value(&event))/>
                </label>
                <label class="payroll-field">"CPF"
                    <input inputmode="numeric" maxlength="14" on:input=move |event| {
                        let value=event_target_value(&event);
                        query.update(|q|q.cpf=platform_core::identifier::identifier_search_key(&value)
                            .filter(|cpf| cpf.len() <= 11 && cpf.bytes().all(|byte|byte.is_ascii_digit())).unwrap_or(value));
                    }/>
                </label>
                <label class="payroll-field">"Matrícula"
                    <input maxlength="30" on:input=move |event| query.update(|q|q.matricula=event_target_value(&event))/>
                </label>
                <label class="payroll-field">"Situação atual do vínculo"
                    <select on:change=move |event| query.update(|q|q.status=Status::from_key(&event_target_value(&event)))>
                        <option value="">"Todas, incluindo vínculos encerrados"</option>
                        {Status::ALL.iter().map(|status| view!{<option value=status.key()>{status.label()}</option>}).collect_view()}
                    </select>
                </label>
                <label class="payroll-field">"Cobertura da remuneração"
                    <select on:change=move |event| query.update(|q|q.coverage=match event_target_value(&event).as_str() {
                        "all"=>CoverageFilter::All, "missing"=>CoverageFilter::WithoutRemuneration, _=>CoverageFilter::WithRemuneration
                    })>
                        <option value="effective">"Com remuneração ou evento pendente"</option>
                        <option value="all">"Incluir cadastrados sem remuneração"</option>
                        <option value="missing">"Somente sem remuneração efetiva"</option>
                    </select>
                </label>
                <label class="payroll-field">"Horas extras consideradas"
                    <select on:change=move |event| query.update(|q|q.overtime=match event_target_value(&event).as_str() {
                        "some"=>OvertimeFilter::WithOvertime, "zero"=>OvertimeFilter::Zero, _=>OvertimeFilter::All
                    })>
                        <option value="">"Todos os resultados"</option>
                        <option value="some">"Com horas ou valores considerados"</option>
                        <option value="zero">"Com zero confirmado"</option>
                    </select>
                </label>
                <label class="payroll-field">"Ordenar por"
                    <select on:change=move |event| query.update(|q|q.sort=match event_target_value(&event).as_str() {
                        "value"=>Sort::Value,"hours"=>Sort::Hours,_=>Sort::Name
                    })>
                        <option value="name">"Nome"</option>
                        <option value="value">"Maior valor considerado"</option>
                        <option value="hours">"Maior quantidade de horas"</option>
                    </select>
                </label>
                <label class="payroll-field">"Catálogo de rubricas"
                    <select disabled=move || screen.busy.get()
                        prop:value=move || query.with(|q| q.catalog_id.map_or_else(||"company".into(), |id|id.to_string()))
                        on:change=move |event| {
                            let value=event_target_value(&event);
                            screen.change_filter(|q| { q.catalog_id=value.parse().ok(); q.reference_profile=false; q.overrides.clear(); });
                        }>
                        <option value="company">"Catálogo associado à empresa"</option>
                        {move || screen.catalog_options.get().catalogs.into_iter().map(|item|view!{
                            <option value=item.id.to_string()>{format!("{} · {}",item.name,item.source)}</option>
                        }).collect_view()}
                    </select>
                </label>
                <label class="payroll-field">"Perfil de cálculo"
                    <select disabled=move || screen.busy.get()
                        prop:value=move || query.with(|q| if q.reference_profile {"reference".into()}
                           else { q.profile_id.map_or_else(||"company".into(), |id|id.to_string()) })
                        on:change=move |event| {
                            let value=event_target_value(&event);
                            screen.change_filter(|q| { q.reference_profile=value=="reference"; q.profile_id=value.parse().ok(); q.overrides.clear(); });
                        }>
                        <option value="company">"Perfil associado à empresa"</option>
                        {move || screen.catalog_options.get().profiles.into_iter().map(|item|view!{
                            <option value=item.id.to_string()>{item.name}</option>
                        }).collect_view()}
                        <option value="reference">"Perfil da planilha de referência"</option>
                    </select>
                </label>
                <label class="payroll-field">"Divisor da média"
                    <select disabled=move || screen.busy.get() on:change=move |event| {
                        let inclusive=event_target_value(&event)=="inclusive";
                        screen.change_filter(|q|q.average_method=if inclusive {AverageMethod::Inclusive} else {AverageMethod::Elapsed});
                    }>
                        <option value="elapsed">{AverageMethod::Elapsed.label()}</option>
                        <option value="inclusive">{AverageMethod::Inclusive.label()}</option>
                    </select>
                </label>
                <label class="payroll-field">"Percentual adicional (%)"
                    <input inputmode="decimal" maxlength="24"
                        prop:value=move || screen.percentage.get()
                        placeholder=move || if query.with(|q|q.reference_profile) {"4,5"} else {""}
                        on:input=move |event| screen.percentage.set(event_target_value(&event))/>
                </label>
            </div>
            {move || {
                let count=screen.competences.with(Vec::len);
                if count > 0 { Some(format!("{count} competências com remuneração efetiva.")) }
                else if screen.periods_loaded.get() {
                    Some("Nenhuma competência com remuneração efetiva. Você pode informar um intervalo para consultar pendências ou vínculos cadastrados.".into())
                } else { None }
            }.into_view()}
            <div class="payroll-actions">
                <button class="primary" disabled=move || screen.busy.get() || screen.period_busy.get()>"Consultar"</button>
            </div>
        </form>
    }.into_any()
}

fn worker_name(worker: &Worker) -> String {
    worker
        .name
        .clone()
        .unwrap_or_else(|| "Nome não cadastrado".into())
}

fn formatted_cpf(key: &WorkerKey) -> String {
    format_number(IdentifierKind::Cpf, &key.cpf)
}

fn coverage(worker: &Worker) -> String {
    let mut descriptions = Vec::new();
    if worker.totals.is_none() {
        descriptions.push("Sem remuneração efetiva");
    }
    if worker.unresolved_identity {
        descriptions.push("Identidade ou vínculo a resolver");
    }
    if worker.pending {
        descriptions.push("Eventos em reconciliação");
    }
    if worker.unclassified {
        descriptions.push("Rubricas sem classificação");
    }
    if worker
        .totals
        .as_ref()
        .is_some_and(|totals| totals.incomplete_hours)
    {
        descriptions.push("Horas parciais");
    }
    if descriptions.is_empty() {
        descriptions.push("Remuneração disponível");
    }
    descriptions.join(" · ")
}

fn amount(figures: Option<&Figures>) -> String {
    figures.map_or_else(|| "—".into(), |totals| currency(totals.value))
}

fn hours(figures: Option<&Figures>) -> String {
    figures.map_or_else(
        || "—".into(),
        |totals| {
            let value = number(totals.hours, 2);
            if totals.incomplete_hours {
                format!("{value} (parcial)")
            } else {
                value
            }
        },
    )
}

#[component]
fn Results(screen: Screen, report: Report) -> impl IntoView {
    let page = report.page;
    let page_count = report.page_count;
    let company = report.company.name.clone();
    let pending = report.pending_company;
    let report = std::sync::Arc::new(report);
    view! {
        <section class="payroll-card registry-step">
            <h2>{company}</h2>
            <p>{format!("{} resultados · {} com remuneração efetiva", report.worker_count, report.workers_with_remuneration)}</p>
            <p>{format!("{} · Divisor mensal: {}",report.average_method.label(),report.monthly_divisor)}</p>
            {report.catalogs.iter().map(|entry|view!{<p>{format!("{} · {} · {} · {} a {}",entry.catalog,entry.source,
                entry.profile.as_deref().unwrap_or("Perfil não definido"),entry.first,entry.last)}</p>}).collect_view()}
            {report.unclassified.then(||view!{<p class="notice">"Há rubricas sem classificação. Os resultados são parciais. "
                <A href=format!("/esocial/rubricas?empresa={}",report.company.id)>"Associe um catálogo e configure o perfil"</A>
                " ou ajuste as inclusões desta consulta."</p>})}
            {report.average.as_ref().is_some_and(|average|average.provisional).then(||view!{
                <p class="notice">"Médias parciais. A cobertura, as classificações ou as quantidades disponíveis estão incompletas."</p>})}
            {pending.then(||view!{<p class="notice">"A empresa tem eventos pendentes ou conflitantes neste intervalo. Os totais usam os eventos efetivos disponíveis."</p>})}
            <details class="consultation-rules" open=move || screen.rules_open.get()
              on:toggle=move |event| {
                  let element = event_target::<leptos::web_sys::Element>(&event);
                  screen.rules_open.set(element.has_attribute("open"));
              }>
                <summary>"Ajustar inclusões para esta consulta"</summary>
                <Rules screen columns=report.columns.clone()/>
            </details>
            {report.detail.clone().map(|detail| view!{<WorkerDetail screen detail divisor=report.monthly_divisor/>})}
            <div class="payroll-actions" aria-label="Visualização">
                <button type="button" class="registry-secondary" aria-pressed=move || (screen.tab.get()==Tab::Monthly).to_string() on:click=move |_|screen.tab.set(Tab::Monthly)>"Totais mensais"</button>
                <button type="button" class="registry-secondary" aria-pressed=move || (screen.tab.get()==Tab::Rubrics).to_string() on:click=move |_|screen.tab.set(Tab::Rubrics)>"Totais por rubrica"</button>
                <button type="button" class="registry-secondary" aria-pressed=move || (screen.tab.get()==Tab::Percentage).to_string() on:click=move |_|screen.tab.set(Tab::Percentage)>"Percentual"</button>
            </div>
            {move || match screen.tab.get() {
                Tab::Monthly => view!{<MonthlyTable report=report.clone() screen/>}.into_any(),
                Tab::Rubrics => view!{<RubricTable report=report.clone() screen/>}.into_any(),
                Tab::Percentage => view!{<PercentageTable report=report.clone() screen/>}.into_any(),
            }}
            <div class="payroll-actions">
                <button type="button" class="registry-secondary" disabled=move || page <= 1 || screen.busy.get()
                    on:click=move |_|screen.page(page.saturating_sub(1))>"Anterior"</button>
                <span>{format!("Página {page} de {page_count}")}</span>
                <button type="button" class="registry-secondary" disabled=move || page >= page_count || screen.busy.get()
                    on:click=move |_|screen.page(page+1)>"Próxima"</button>
            </div>
        </section>
    }
}

#[component]
fn Rules(screen: Screen, columns: Vec<Rubric>) -> impl IntoView {
    view! {<div class="payroll-table-wrap"><table class="payroll-table">
        <thead><tr><th scope="col">"Rubrica"</th><th scope="col">"Incluir valor"</th><th scope="col">"Contar horas"</th></tr></thead>
        <tbody>{columns.into_iter().map(|rubric| {
            let value_rule=rubric.clone();
            let hours_rule=rubric.clone();
            let label=rubric_label(&rubric.key, &rubric.description);
            let value_label=format!("Incluir valor de {label}");
            let hours_label=format!("Contar horas de {label}");
            view! {<tr><th scope="row">{label}{rubric.mixed.then_some(" (varia por competência)")}</th>
                <td><input type="checkbox" aria-label=value_label checked=rubric.include_value disabled=move || screen.busy.get()
                    on:change=move |event|screen.change_rule(value_rule.clone(),true,event_target_checked(&event))/></td>
                <td><input type="checkbox" aria-label=hours_label checked=rubric.count_hours disabled=move || screen.busy.get()
                    on:change=move |event|screen.change_rule(hours_rule.clone(),false,event_target_checked(&event))/></td>
            </tr>}
        }).collect_view()}</tbody>
    </table></div>}
}

fn rubric_label(key: &RubricKey, description: &str) -> String {
    key.table.as_ref().map_or_else(
        || format!("{} · {description}", key.code),
        |table| format!("{} / {table} · {description}", key.code),
    )
}

#[component]
fn WorkerButton(screen: Screen, worker: Worker) -> impl IntoView {
    let name = worker_name(&worker);
    view! {<button type="button" class="registry-choice" disabled=move ||screen.busy.get()
    on:click=move |_|screen.worker(worker.key.clone())>{name}</button>}
}

#[component]
fn MonthlyTable(report: std::sync::Arc<Report>, screen: Screen) -> impl IntoView {
    view! {<div class="payroll-table-wrap"><table class="payroll-table">
        <caption>"Valores considerados por competência"</caption>
        <thead><tr><th scope="col">"Trabalhador"</th><th scope="col">"CPF"</th><th scope="col">"Matrículas"</th>
            {report.periods.iter().map(|period|view!{<th scope="col">{period.clone()}</th>}).collect_view()}
            <th scope="col">"Valor total"</th><th scope="col">"Horas totais"</th><th scope="col">"Divisor mensal"</th><th scope="col">"Média mensal do valor"</th><th scope="col">"Média mensal de horas"</th><th scope="col">"Cobertura"</th>
        </tr></thead>
        <tbody>{report.workers.iter().map(|worker|view!{<tr>
            <th scope="row"><WorkerButton screen worker=worker.clone()/></th>
            <td>{formatted_cpf(&worker.key)}</td><td>{worker.matriculas.join(", ")}</td>
            {worker.months.iter().map(|month|view!{<td>{amount(month.figures.as_ref())}
                {month.pending.then_some(" · pendente")}</td>}).collect_view()}
            <td>{amount(worker.totals.as_ref())}</td><td>{hours(worker.totals.as_ref())}</td>{average_cells(worker.average.as_ref(), report.monthly_divisor)}<td>{coverage(worker)}</td>
        </tr>}).collect_view()}</tbody>
        <tfoot><tr><th scope="row" colspan="3">"Total da consulta"</th>
            {report.monthly_totals.iter().map(|month|view!{<td>{amount(month.figures.as_ref())}<br/>{hours(month.figures.as_ref())} " h"</td>}).collect_view()}
            <td>{amount(report.totals.as_ref())}</td><td>{hours(report.totals.as_ref())}</td>{average_cells(report.average.as_ref(), report.monthly_divisor)}<td></td>
        </tr></tfoot>
    </table><p class="payroll-help">"— indica ausência de remuneração efetiva."</p></div>}
}

fn average_value(average: Option<&MonthlyAverage>, monetary: bool) -> String {
    average.map_or_else(
        || "—".into(),
        |average| {
            let value = if monetary {
                currency(average.value)
            } else {
                number(average.hours, 2)
            };
            if average.provisional {
                format!("{value} (parcial)")
            } else {
                value
            }
        },
    )
}

fn average_cells(average: Option<&MonthlyAverage>, divisor: u32) -> impl IntoView {
    view! { <td>{divisor}</td><td>{average_value(average,true)}</td><td>{average_value(average,false)}</td> }
}

fn rubric_average(average: Option<&MonthlyAverage>) -> impl IntoView {
    average.map(|average| {
        view! {<small class="payroll-partial">{format!("Média: {} · {} h",
        average_value(Some(average), true), average_value(Some(average), false))}</small>}
    })
}

fn rubric_figures(summary: Option<&Figures>, line: Option<&Figures>) -> String {
    let zero = Figures::default();
    let values = summary.map(|_| line.unwrap_or(&zero));
    format!("{} · {} h", amount(values), hours(values))
}

#[component]
fn RubricTable(report: std::sync::Arc<Report>, screen: Screen) -> impl IntoView {
    view! {<div class="payroll-table-wrap"><table class="payroll-table">
        <caption>"Valor e horas considerados por rubrica"</caption>
        <thead><tr><th scope="col">"Trabalhador"</th><th scope="col">"CPF"</th>
            {report.columns.iter().map(|rubric|view!{<th scope="col">{rubric_label(&rubric.key,&rubric.description)}</th>}).collect_view()}
            <th scope="col">"Valor total"</th><th scope="col">"Horas totais"</th>
        </tr></thead>
        <tbody>{report.workers.iter().map(|worker|view!{<tr>
            <th scope="row"><WorkerButton screen worker=worker.clone()/></th><td>{formatted_cpf(&worker.key)}</td>
            {(0..report.columns.len()).map(|i|view!{<td>{rubric_figures(worker.totals.as_ref(),worker.rubrics.get(&i))}{rubric_average(worker.rubric_averages.get(&i))}</td>}).collect_view()}
            <td>{amount(worker.totals.as_ref())}</td><td>{hours(worker.totals.as_ref())}</td>
        </tr>}).collect_view()}</tbody>
        <tfoot><tr><th scope="row" colspan="2">"Total da consulta"</th>
            {(0..report.columns.len()).map(|i|view!{<td>{rubric_figures(report.totals.as_ref(),report.rubric_totals.get(&i))}{rubric_average(report.rubric_averages.get(&i))}</td>}).collect_view()}
            <td>{amount(report.totals.as_ref())}</td><td>{hours(report.totals.as_ref())}</td>
        </tr></tfoot>
    </table></div>}
}

fn percent_cells(percentage: Option<&Percentage>) -> impl IntoView {
    let format = |field: fn(&Percentage) -> Decimal| {
        percentage.map_or_else(|| "—".into(), |p| currency(field(p)))
    };
    view! {<td>{format(|p|p.base)}</td><td>{format(|p|p.additional)}</td><td>{format(|p|p.final_amount)}</td>}
}

#[component]
fn PercentageTable(report: std::sync::Arc<Report>, screen: Screen) -> impl IntoView {
    view! {<div class="payroll-table-wrap"><table class="payroll-table">
        <caption>"Percentual sobre o valor considerado"</caption>
        <thead><tr><th scope="col">"Trabalhador"</th><th scope="col">"CPF"</th><th scope="col">"Base"</th><th scope="col">"Adicional"</th><th scope="col">"Valor final"</th></tr></thead>
        <tbody>{report.workers.iter().map(|worker|view!{<tr>
            <th scope="row"><WorkerButton screen worker=worker.clone()/></th><td>{formatted_cpf(&worker.key)}</td>
            {percent_cells(worker.percentage.as_ref())}
        </tr>}).collect_view()}</tbody>
        <tfoot><tr><th scope="row" colspan="2">"Total da consulta"</th>{percent_cells(report.percentage.as_ref())}</tr></tfoot>
    </table>{report.percentage.is_none().then_some("Informe um percentual nos filtros para calcular o adicional.")}</div>}
}

fn yes_no(value: bool) -> &'static str {
    if value {
        "Sim"
    } else {
        "Não"
    }
}

#[component]
fn WorkerDetail(screen: Screen, detail: Detail, divisor: u32) -> impl IntoView {
    let worker = &detail.worker;
    let period = worker
        .months
        .first()
        .zip(worker.months.last())
        .map(|(first, last)| format!("Período: {} a {}", first.period, last.period));
    view! {<article class="registry-step consultation-detail" aria-label="Detalhes do trabalhador">
        <div class="section-head">
            <h3>{worker_name(worker)} " · " {formatted_cpf(&worker.key)}</h3>
            <button type="button" class="registry-secondary"
                on:click=move |_| {
                    screen.applied.update(|query| if let Some(query) = query { query.worker = None; });
                    screen.result.update(|report| if let Some(report) = report { report.detail = None; });
                }>"Fechar detalhes"</button>
        </div>
        <p>{format!("Matrículas: {} · {} · {} h",worker.matriculas.join(", "),amount(worker.totals.as_ref()),hours(worker.totals.as_ref()))}</p>
        <p>{period}</p>
        <p>{format!("Divisor mensal: {divisor} · Média mensal: {} · {} h",
            average_value(worker.average.as_ref(),true),average_value(worker.average.as_ref(),false))}</p>
        <p>{coverage(worker)}</p>
        <ul>{worker.employments.iter().map(|job|view!{<li>{format!("{} · Admissão: {} · Desligamento: {} · Situação atual: {}",
            job.matricula.as_deref().unwrap_or("Sem matrícula"),job.admission.as_deref().unwrap_or("—"),
            job.termination.as_deref().unwrap_or("—"),job.status.label())}</li>}).collect_view()}</ul>
        <div class="payroll-table-wrap"><table class="payroll-table">
            <caption>"Remuneração por competência e rubrica"</caption>
            <thead><tr><th scope="col">"Competência"</th><th scope="col">"Código / tabela"</th><th scope="col">"Descrição"</th>
                <th scope="col">"Quantidade original"</th><th scope="col">"Valor original"</th><th scope="col">"Incluir valor"</th>
                <th scope="col">"Contar horas"</th><th scope="col">"Valor considerado"</th><th scope="col">"Horas consideradas"</th>
            </tr></thead>
            <tbody>{worker.months.iter().map(|month| {
                let rows=detail.lines.iter().filter(|line|line.period==month.period).map(|line| {
                    let quantity=line.raw_quantity.map_or_else(||"Ausente".into(),|quantity| {
                        let value=number(quantity, quantity.normalize().scale().max(2));
                        if line.missing_quantity {format!("{value} (parcial)")} else {value}
                    });
                    view!{<tr><td>{line.period.clone()}</td>
                        <td>{line.rubric.table.as_ref().map_or_else(||line.rubric.code.clone(),|table|format!("{} / {table}",line.rubric.code))}</td>
                        <td>{line.description.clone()}</td><td>{quantity}</td><td>{currency(line.raw_value)}</td><td>{yes_no(line.include_value)}</td>
                        <td>{yes_no(line.count_hours)}</td><td>{amount(Some(&line.figures))}</td><td>{hours(Some(&line.figures))}</td></tr>}
                }).collect_view();
                view!{{rows}<tr><th scope="row" colspan="7">{format!("Subtotal {}{}",month.period,if month.pending {" · eventos pendentes"}else if month.figures.is_none() {" · sem remuneração efetiva"}else{""})}</th>
                    <td>{amount(month.figures.as_ref())}</td><td>{hours(month.figures.as_ref())}</td></tr>}
            }).collect_view()}</tbody>
            <tfoot><tr><th scope="row" colspan="7">"Total do período"</th><td>{amount(worker.totals.as_ref())}</td><td>{hours(worker.totals.as_ref())}</td></tr></tfoot>
        </table></div>
        {(!detail.sources.is_empty()).then(||view!{<details><summary>"Eventos efetivos de origem"</summary>
            <ul>{detail.sources.into_iter().map(|source|view!{<li>{format!("{} · Evento {} · Recibo {} · Importação {}",
                source.period,source.event_id.as_deref().unwrap_or("—"),source.receipt.as_deref().unwrap_or("—"),
                source.import_id.as_deref().unwrap_or("—"))}</li>}).collect_view()}</ul>
            {detail.more_sources.then_some("Exibindo os primeiros 100 eventos.")}
        </details>})}
    </article>}
}
