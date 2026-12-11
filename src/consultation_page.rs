pub(crate) mod configuration;

use crate::payroll_workspace_page::PayrollWorkspace;
use crate::working_company::WorkingCompany;
use crate::{
    consultation_period::{period_problem, PeriodOptions},
    consultation_view::*,
    registry::{browser_only, registration_input::format_number},
};
use leptos::prelude::*;
use leptos_router::{
    components::A,
    hooks::{use_location, use_query_map},
};
use module_esocial::rubrics::Options;
use module_esocial::{consultation::*, registry::Status};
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
    applied: RwSignal<Option<ConsultationInput>>,
    result: RwSignal<Option<ReportView>>,
    context: WorkingCompany,
    period_options: RwSignal<PeriodOptions>,
    percentage: RwSignal<String>,
    error: RwSignal<Option<String>>,
    busy: RwSignal<bool>,
    export_busy: RwSignal<bool>,
    report_request: RwSignal<u64>,
    period_request: RwSignal<u64>,
    report_failed: RwSignal<bool>,
    period_busy: RwSignal<bool>,
    periods_loaded: RwSignal<bool>,
    tab: RwSignal<Tab>,
    rules_open: RwSignal<bool>,
    catalog_options: RwSignal<Options>,
    catalog_error: RwSignal<Option<String>>,
}

impl Screen {
    fn result_controls_disabled(self) -> bool {
        self.busy.get() || self.stale()
    }

    fn draft(self) -> ConsultationInput {
        let mut query = self.query.get();
        if query.reference_profile {
            query.catalog_id = None;
            query.profile_id = None;
        }
        query.page = 1;
        query.worker = None;
        ConsultationInput {
            query,
            percentage_input: Some(self.percentage.get()),
        }
    }

    fn stale(self) -> bool {
        self.applied.with(|applied| {
            applied.as_ref().is_some_and(|applied| {
                let mut filters = applied.clone();
                filters.query.page = 1;
                filters.query.worker = None;
                self.draft() != filters
            })
        })
    }

    fn export(self) {
        browser_only! {
            let Some(mut query)=self.applied.get_untracked() else {return;};
            if self.export_busy.get_untracked() {return;}
            query.query.page=1;
            query.query.worker=None;
            self.export_busy.set(true);
            self.error.set(None);
            leptos::task::spawn_local(async move {
                let result=api::download("/api/esocial/consulta/exportar/xlsx",&query).await;
                if self.export_busy.is_disposed() {return;}
                self.export_busy.set(false);
                if self.query.with_untracked(|draft|draft.company_id)==query.query.company_id {
                    if let Err(error)=result {self.error.set(Some(error));}
                }
            });
        }
    }

    fn consult(self) {
        let draft = untrack(|| self.draft());
        if let Some(problem) = period_problem(&draft.query.first, &draft.query.last) {
            self.error.set(Some(problem.into()));
            return;
        }
        self.load(draft);
    }

    #[cfg_attr(
        not(all(feature = "hydrate", target_arch = "wasm32")),
        allow(unused_variables)
    )]
    fn load(self, query: ConsultationInput) {
        browser_only! {
            let request = self.report_request.get_untracked().wrapping_add(1);
            batch(|| {
                self.report_request.set(request);
                self.busy.set(true);
                self.report_failed.set(false);
                self.error.set(None);
            });
            leptos::task::spawn_local(async move {
                let result = api::post("/api/esocial/consulta/tela", &query).await;
                if self.result.is_disposed() || self.report_request.get_untracked() != request {
                    return;
                }
                batch(|| {
                    self.busy.set(false);
                    match result {
                        Ok(report) => {
                            self.applied.set(Some(query));
                            self.result.set(Some(report));
                        }
                        Err(error) => {
                            self.report_failed.set(true);
                            self.error.set(Some(error));
                        }
                    }
                });
            });
        }
    }

    fn company(self, company_id: i64) {
        let request = self.period_request.get_untracked().wrapping_add(1);
        batch(|| {
            self.report_request
                .update(|request| *request = request.wrapping_add(1));
            self.period_request.set(request);
            self.busy.set(false);
            self.report_failed.set(false);
            self.query.update(|query| {
                query.company_id = company_id;
                query.catalog_id = None;
                query.profile_id = None;
                query.overrides.clear();
                query.worker = None;
                query.page = 1;
            });
            self.applied.set(None);
            self.result.set(None);
            self.error.set(None);
            self.percentage.set(String::new());
            self.period_options.set(PeriodOptions::default());
            self.period_busy.set(company_id > 0);
            self.periods_loaded.set(false);
            self.rules_open.set(false);
            self.tab.set(Tab::Monthly);
        });
        browser_only! {
            if company_id == 0 { return; }
            leptos::task::spawn_local(async move {
                let result = api::post::<PeriodOptions>(
                    "/api/esocial/consulta/periodos",
                    &std::collections::BTreeMap::from([("company_id", company_id)]),
                ).await;
                if self.query.is_disposed() || self.period_request.get_untracked() != request {
                    return;
                }
                batch(|| {
                    self.period_busy.set(false);
                    match result {
                        Ok(periods) => {
                            self.period_options.set(periods);
                            self.periods_loaded.set(true);
                        }
                        Err(error) => self.error.set(Some(error)),
                    }
                });
            });
        }
    }

    fn clear(self) {
        let refresh = self.applied.with_untracked(Option::is_some) || self.busy.get_untracked();
        batch(|| {
            self.query.update(|query| {
                *query = Query {
                    company_id: query.company_id,
                    first: std::mem::take(&mut query.first),
                    last: std::mem::take(&mut query.last),
                    ..Query::default()
                };
            });
            self.error.set(None);
            self.percentage.set(String::new());
            self.rules_open.set(false);
        });
        if refresh {
            self.consult();
        }
    }

    fn page(self, page: usize) {
        if let Some(mut query) = self.applied.get_untracked() {
            query.query.page = page;
            query.query.worker = None;
            self.load(query);
        }
    }

    fn worker(self, key: WorkerKey) {
        if let Some(mut query) = self.applied.get_untracked() {
            query.query.worker = Some(key);
            query.query.page = self
                .result
                .with_untracked(|r| r.as_ref().map_or(1, |r| r.page));
            self.load(query);
        }
    }

    fn change_rule(self, rubric: Rubric, monetary: Option<bool>, checked: bool) {
        if untrack(|| self.stale()) {
            return;
        }
        let Some(mut query) = self.applied.get_untracked() else {
            return;
        };
        let mut rule = query
            .query
            .overrides
            .iter()
            .find(|entry| entry.rubric == rubric.key)
            .cloned()
            .unwrap_or(Inclusion {
                rubric: rubric.key,
                include_value: None,
                count_hours: None,
            });
        match monetary {
            Some(true) => rule.include_value = Some(checked),
            Some(false) => rule.count_hours = Some(checked),
            None => {
                rule.include_value = Some(false);
                rule.count_hours = Some(false);
            }
        }
        query
            .query
            .overrides
            .retain(|current| current.rubric != rule.rubric);
        query.query.overrides.push(rule);
        self.query.update(|draft| {
            if draft.reference_profile == query.query.reference_profile
                && (draft.reference_profile
                    || (draft.catalog_id == query.query.catalog_id
                        && draft.profile_id == query.query.profile_id))
                && draft.company_id == query.query.company_id
            {
                draft.overrides.clone_from(&query.query.overrides);
            }
        });
        self.load(query);
    }
}

#[component]
pub(crate) fn ConsultationPage() -> AnyView {
    let pathname = use_location().pathname;
    let query = use_query_map();
    let conference = RwSignal::new(
        pathname.with_untracked(|path| path == "/esocial/medias")
            || query.with_untracked(|query| query.get("modo").as_deref() == Some("conferencia")),
    );
    let screen = Screen {
        query: RwSignal::new(Query::default()),
        applied: RwSignal::new(None),
        result: RwSignal::new(None),
        context: expect_context(),
        period_options: RwSignal::new(PeriodOptions::default()),
        percentage: RwSignal::new(String::new()),
        error: RwSignal::new(None),
        busy: RwSignal::new(false),
        export_busy: RwSignal::new(false),
        report_request: RwSignal::new(0),
        period_request: RwSignal::new(0),
        report_failed: RwSignal::new(false),
        period_busy: RwSignal::new(false),
        periods_loaded: RwSignal::new(false),
        tab: RwSignal::new(Tab::Monthly),
        rules_open: RwSignal::new(false),
        catalog_options: RwSignal::new(Options::default()),
        catalog_error: RwSignal::new(None),
    };
    Effect::new(move |_| {
        browser_only! {
            leptos::task::spawn_local(async move {
                let options = api::get("/api/esocial/rubricas").await;
                if screen.catalog_options.is_disposed() { return; }
                match options { Ok(options) => screen.catalog_options.set(options), Err(error) => screen.catalog_error.set(Some(error)) }
            });
        }
    });
    Effect::new(move |_| {
        let selected = screen.context.active().unwrap_or_default();
        if selected != screen.query.with_untracked(|query| query.company_id) {
            screen.company(selected);
        }
    });
    browser_only! {
        let listener = leptos::leptos_dom::helpers::window_event_listener_untyped(
            "beforeunload",
            move |event| {
                if screen.context.dirty.get_untracked() {
                    event.prevent_default();
                }
            },
        );
        on_cleanup(move || listener.remove());
    }
    let selection = Signal::derive(move || {
        screen.query.with(|query| RuleSelection {
            catalog_id: query.catalog_id,
            profile_id: query.profile_id,
        })
    });
    view! {
        <section class="content registry-page consultation-page">
            <div class="section-head"><h1>"Consulta"</h1>
                <Show when=move || screen.context.inspect(|page| page.rubrics)>
                    <A href=move || crate::working_company::scoped_path("/esocial/rubricas", screen.context.active())>"Gerenciar catálogos e perfis"</A>
                </Show>
            </div>
            <div class="payroll-actions consultation-modes" role="group" aria-label="Modo de consulta">
                <button type="button" class="registry-secondary" aria-pressed=move || (!conference.get()).to_string()
                    on:click=move |_| conference.set(false)>"Histórico de horas extras"</button>
                <button type="button" class="registry-secondary" aria-pressed=move || conference.get().to_string()
                    on:click=move |_| conference.set(true)>"Conferência por vínculo"</button>
            </div>
            <CatalogFields screen conference/>
            {move || screen.catalog_error.get().map(|error| view!{<p role="alert" class="notice">{error}</p>})}
            <div class="consultation-mode" hidden=move || conference.get()>
                <Filters screen/>
                {move || screen.error.get().map(|error| view!{<p role="alert" class="notice">{error}</p>})}
                <p role="status">{move || if screen.period_busy.get() {
                    Some("Carregando competências…")
                } else if screen.busy.get() {
                    Some("Consultando remuneração…")
                } else { None }}</p>
                {move || screen.result.get().map(|report| view!{<Results screen report/>})}
            </div>
            <div class="consultation-mode averages-page" hidden=move || !conference.get()>
                <PayrollWorkspace selection/>
            </div>
        </section>
    }.into_any()
}

#[component]
fn CatalogFields(screen: Screen, conference: RwSignal<bool>) -> impl IntoView {
    let query = screen.query;
    let reference = move || !conference.get() && query.with(|q| q.reference_profile);
    view! {
        <fieldset class="payroll-card consultation-criteria">
            <legend>"Configuração financeira"</legend>
            <div class="payroll-fields">
                <label class="payroll-field">"Catálogo de rubricas"
                    <select disabled=reference on:change=move |event| {
                        query.update(|q| {
                            q.catalog_id = event_target_value(&event).parse().ok();
                            q.overrides.clear();
                        });
                    }>
                        <option value="company" prop:selected=move ||reference() || query.with(|q|q.catalog_id.is_none())>"Catálogo associado à empresa"</option>
                        {move || screen.catalog_options.get().catalogs.into_iter().map(|item|view!{
                            <option value=item.id.to_string() prop:selected=move ||!reference() && query.with(|q|q.catalog_id==Some(item.id))>
                                {format!("{} · {}",item.name,item.source)}
                            </option>
                        }).collect_view()}
                    </select>
                </label>
                <label class="payroll-field">"Perfil de cálculo"
                    <select on:change=move |event| {
                        let value = event_target_value(&event);
                        query.update(|q| {
                            if !conference.get_untracked() { q.reference_profile = value == "reference"; }
                            if value != "reference" { q.profile_id = value.parse().ok(); }
                            q.overrides.clear();
                        });
                    }>
                        <option value="company" prop:selected=move ||!reference() && query.with(|q|q.profile_id.is_none())>"Perfil associado à empresa"</option>
                        {move || screen.catalog_options.get().profiles.into_iter().map(|item|view!{
                            <option value=item.id.to_string() prop:selected=move ||!reference() && query.with(|q|q.profile_id==Some(item.id))>{item.name}</option>
                        }).collect_view()}
                        <option value="reference" hidden=move || conference.get() disabled=move || conference.get()
                            prop:selected=reference>"Perfil da planilha de referência"</option>
                    </select>
                </label>
            </div>
        </fieldset>
    }
}

#[component]
fn Filters(screen: Screen) -> AnyView {
    let query = screen.query;
    view! {
        <form class="payroll-card" on:submit=move |event| {event.prevent_default(); screen.consult();}>
            <div class="payroll-fields">
                <PeriodPicker screen/>
                <label class="payroll-field">"Competência inicial"
                    <input type="month" required disabled=move ||screen.period_busy.get()
                        prop:value=move || query.with(|q|q.first.clone())
                        on:input=move |event| query.update(|q|q.first=event_target_value(&event))/>
                </label>
                <label class="payroll-field">"Competência final"
                    <input type="month" required disabled=move ||screen.period_busy.get()
                        prop:value=move || query.with(|q|q.last.clone())
                        on:input=move |event| query.update(|q|q.last=event_target_value(&event))/>
                </label>
            </div>
            <AdvancedFilters screen/>
            {move || {
                let count=screen.period_options.with(|options| options.competence_count);
                if count > 0 { Some(format!("{count} competências com remuneração efetiva.")) }
                else if screen.periods_loaded.get() {
                    Some("Nenhuma competência com remuneração efetiva. Você pode informar um intervalo para consultar pendências ou vínculos cadastrados.".into())
                } else { None }
            }.into_view()}
            <div class="payroll-actions">
                <button type="submit" class="primary" disabled=move || screen.period_busy.get() || query.with(|q|q.company_id == 0)>"Consultar"</button>
                <button type="button" class="registry-secondary" disabled=move || screen.period_busy.get()
                    title="Mantém a empresa e o período"
                    on:click=move |_|screen.clear()>"Limpar filtros"</button>
            </div>
        </form>
    }.into_any()
}

#[component]
fn PeriodPicker(screen: Screen) -> impl IntoView {
    let query = screen.query;
    view! {
        <label class="payroll-field">"Período disponível"
            <select disabled=move || screen.period_options.with(|options| options.presets.is_empty())
                on:change=move |event| {
                    let value = event_target_value(&event);
                    if let Some((first, last)) = value.split_once('/') {
                        query.update(|query| {
                            query.first = first.to_owned();
                            query.last = last.to_owned();
                        });
                    }
                }>
                <option value="" disabled prop:selected=move || {
                    query.with(|query| screen.period_options.with(|options| {
                        !options.presets.iter().any(|preset| {
                            preset.first == query.first && preset.last == query.last
                        })
                    }))
                }>"Escolha um período ou informe as competências"</option>
                {move || screen.period_options.with(|options| {
                    options.presets.iter().map(|period| {
                        let first = period.first.clone();
                        let last = period.last.clone();
                        let value = format!("{first}/{last}");
                        let label = format!("{} · {first} a {last}", period.label);
                        view! {
                            <option value=value prop:selected=move || query.with(|query| query.first == first && query.last == last)>
                                {label}
                            </option>
                        }
                    }).collect_view()
                })}
            </select>
        </label>
    }
}

#[component]
fn AdvancedFilters(screen: Screen) -> impl IntoView {
    let query = screen.query;
    view! {
        <details class="consultation-filters">
            <summary>"Filtros avançados"</summary>
            <div class="payroll-fields">
                <label class="payroll-field">"Nome"
                    <input maxlength="300" prop:value=move ||query.with(|q|q.name.clone())
                        on:input=move |event|query.update(|q|q.name=event_target_value(&event))/>
                </label>
                <label class="payroll-field">"CPF"
                    <input inputmode="numeric" maxlength="14" prop:value=move ||query.with(|q|q.cpf.clone())
                        on:input=move |event| {
                            let value=event_target_value(&event);
                            query.update(|q|q.cpf=platform_core::identifier::identifier_search_key(&value)
                                .filter(|cpf| cpf.len() <= 11 && cpf.bytes().all(|byte|byte.is_ascii_digit())).unwrap_or(value));
                        }/>
                </label>
                <label class="payroll-field">"Matrícula"
                    <input maxlength="30" prop:value=move ||query.with(|q|q.matricula.clone())
                        on:input=move |event|query.update(|q|q.matricula=event_target_value(&event))/>
                </label>
                <label class="payroll-field">"Situação atual do vínculo"
                    <select aria-describedby="consultation-current-status"
                        prop:value=move ||query.with(|q|q.status.map(Status::key).unwrap_or_default())
                        on:change=move |event|query.update(|q|q.status=Status::from_key(&event_target_value(&event)))>
                        <option value="">"Todas, incluindo vínculos encerrados"</option>
                        {Status::ALL.iter().map(|status|view!{<option value=status.key()>{status.label()}</option>}).collect_view()}
                    </select>
                </label>
                <label class="payroll-field">"Agrupamento"
                    <select prop:value=move ||query.with(|q|if q.group==GroupBy::Relationship {"relationship"} else {"person"})
                        on:change=move |event|query.update(|q|q.group=if event_target_value(&event)=="relationship" {GroupBy::Relationship} else {GroupBy::Person})>
                        <option value="person">"Por CPF"</option>
                        <option value="relationship">"Por vínculo"</option>
                    </select>
                </label>
                <label class="payroll-field">"Cobertura da remuneração"
                    <select prop:value=move ||query.with(|q|match q.coverage {
                        CoverageFilter::All=>"all", CoverageFilter::WithoutRemuneration=>"missing", CoverageFilter::WithRemuneration=>"effective"
                    }) on:change=move |event|query.update(|q|q.coverage=match event_target_value(&event).as_str() {
                        "all"=>CoverageFilter::All, "missing"=>CoverageFilter::WithoutRemuneration, _=>CoverageFilter::WithRemuneration
                    })>
                        <option value="effective">"Com remuneração ou evento pendente"</option>
                        <option value="all">"Incluir cadastrados sem remuneração"</option>
                        <option value="missing">"Somente sem remuneração efetiva"</option>
                    </select>
                </label>
                <label class="payroll-field">"Horas extras consideradas"
                    <select prop:value=move ||query.with(|q|match q.overtime {
                        OvertimeFilter::All=>"", OvertimeFilter::WithOvertime=>"some", OvertimeFilter::Zero=>"zero"
                    }) on:change=move |event|query.update(|q|q.overtime=match event_target_value(&event).as_str() {
                        "some"=>OvertimeFilter::WithOvertime, "zero"=>OvertimeFilter::Zero, _=>OvertimeFilter::All
                    })>
                        <option value="">"Todos os resultados"</option>
                        <option value="some">"Com horas ou valores considerados"</option>
                        <option value="zero">"Com zero confirmado"</option>
                    </select>
                </label>
                <label class="payroll-field">"Ordenar por"
                    <select prop:value=move ||query.with(|q|match q.sort {Sort::Name=>"name",Sort::Value=>"value",Sort::Hours=>"hours"})
                        on:change=move |event|query.update(|q|q.sort=match event_target_value(&event).as_str() {
                            "value"=>Sort::Value, "hours"=>Sort::Hours, _=>Sort::Name
                        })>
                        <option value="name">"Nome"</option>
                        <option value="value">"Maior valor considerado"</option>
                        <option value="hours">"Maior quantidade de horas"</option>
                    </select>
                </label>
                <label class="payroll-field">"Divisor da média"
                    <select prop:value=move ||query.with(|q|if q.average_method==AverageMethod::Inclusive {"inclusive"} else {"elapsed"})
                        on:change=move |event|query.update(|q|q.average_method=if event_target_value(&event)=="inclusive" {
                            AverageMethod::Inclusive
                        } else {AverageMethod::Elapsed})>
                        <option value="inclusive">{AverageMethod::Inclusive.label()}</option>
                        <option value="elapsed">{AverageMethod::Elapsed.label()}</option>
                    </select>
                </label>
                <label class="payroll-field">"Percentual adicional (%)"
                    <input inputmode="decimal" maxlength="24"
                        prop:value=move || screen.percentage.get()
                        placeholder=move || if query.with(|q|q.reference_profile) {"4,5"} else {""}
                        on:input=move |event| screen.percentage.set(event_target_value(&event))/>
                </label>
            </div>
            <p id="consultation-current-status" class="payroll-help">
                "Filtrar pela situação atual pode excluir remunerações históricas e vínculos ainda não identificados."
            </p>
        </details>
    }
}

fn formatted_cpf(key: &WorkerKey) -> String {
    format_number(IdentifierKind::Cpf, &key.cpf)
}

#[component]
fn Results(screen: Screen, report: ReportView) -> impl IntoView {
    let page = report.page;
    let page_count = report.page_count;
    let company = report.company.name.clone();
    let pending = report.pending_company;
    let company_id = report.company.id;
    let report = std::sync::Arc::new(report);
    view! {
        <section class="payroll-card registry-step">
            <div class="section-head">
                <h2>{company}</h2>
                <Show when=move || screen.context.inspect(|page|page.active.as_ref().is_some_and(|row|row.export))>
                <button type="button" class="registry-secondary" disabled=move ||screen.export_busy.get()
                    title="Exporta todos os resultados com os filtros aplicados"
                    on:click=move |_|screen.export()>
                    {move ||if screen.export_busy.get() {"Gerando XLSX…"} else {"Exportar XLSX"}}
                </button>
                </Show>
            </div>
            <div class="consultation-applied">
                <strong>"Filtros aplicados"</strong>
                <p>{report.applied_filters.clone()}</p>
                <p>{report.period_summary.clone()}</p>
                <p>{report.divisor_label.clone()}</p>
                {(!report.missing_periods.is_empty()).then(||view!{<p class="notice">
                    "Sem remuneração efetiva da empresa nas competências " {report.missing_periods.join(", ")} ". O divisor permanece o do período selecionado."
                </p>})}
                {report.status_restricted.then(||view!{
                    <p class="notice">"A situação atual do vínculo restringe este resultado e pode excluir remunerações históricas válidas."</p>
                })}
            </div>
            {move || {
                if screen.busy.get() {
                    Some("Consulta em andamento. Exibindo o resultado anterior enquanto o novo é carregado.")
                } else if screen.report_failed.get() {
                    Some("A nova consulta falhou. Exibindo o resultado anterior.")
                } else if screen.stale() {
                    Some("Filtros alterados. A tela e o XLSX usam a consulta exibida até você consultar novamente.")
                } else { None }
            }.map(|warning|view!{<p role="status" class="notice">{warning}</p>})}
            <p>{format!("{} resultados · {} com remuneração efetiva", report.worker_count, report.workers_with_remuneration)}</p>
            <configuration::AppliedConfiguration months=report.configuracao_aplicada.clone()/>
            {report.unclassified.then(||view!{<details class="consultation-rules notice">
                <summary>"Rubricas a revisar. Os resultados são parciais."</summary>
                <p><Show when=move || screen.context.inspect(|page|page.rubrics)>
                    <A href=format!("/esocial/rubricas?empresa={company_id}")>"Revisar catálogo e perfil"</A>
                    " ou "
                    </Show>"use as inclusões temporárias desta consulta."</p>
                <ul>{report.classification_issues.iter().map(|issue|view!{
                    <li>{rubric_label(&issue.key,issue.reason.label())} " · " {issue.periods.join(", ")}</li>
                }).collect_view()}</ul>
            </details>})}
            {report.average_warning.as_ref().map(|warning|view!{
                <p class="notice">{warning.clone()}</p>})}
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
                <button type="button" class="registry-secondary" disabled=move || { page <= 1 || screen.result_controls_disabled() }
                    on:click=move |_|screen.page(page.saturating_sub(1))>"Anterior"</button>
                <span>{format!("Página {page} de {page_count}")}</span>
                <button type="button" class="registry-secondary" disabled=move || { page >= page_count || screen.result_controls_disabled() }
                    on:click=move |_|screen.page(page+1)>"Próxima"</button>
            </div>
        </section>
    }
}

#[component]
fn Rules(screen: Screen, columns: Vec<Rubric>) -> impl IntoView {
    view! {<div class="payroll-table-wrap" tabindex="0" role="region" aria-label="Regras da consulta"><table class="payroll-table">
        <thead><tr><th scope="col">"Rubrica"</th><th scope="col">"Incluir valor"</th><th scope="col">"Contar horas"</th>
            <th scope="col">"Classificação"</th></tr></thead>
        <tbody>{columns.into_iter().map(|rubric| {
            let value_rule=rubric.clone();
            let hours_rule=rubric.clone();
            let label=rubric_label(&rubric.key, &rubric.description);
            let value_label=format!("Incluir valor de {label}");
            let hours_label=format!("Contar horas de {label}");
            let scope = rubric.scope;
            view! {<tr><th scope="row">{label}{rubric.mixed.then_some(" (varia por competência)")}</th>
                <td><input type="checkbox" aria-label=value_label checked=rubric.include_value disabled=move || screen.result_controls_disabled()
                    on:change=move |event|screen.change_rule(value_rule.clone(),Some(true),event_target_checked(&event))/></td>
                <td><input type="checkbox" aria-label=hours_label checked=rubric.count_hours disabled=move || screen.result_controls_disabled()
                    on:change=move |event|screen.change_rule(hours_rule.clone(),Some(false),event_target_checked(&event))/></td>
                <td>{scope_label(scope)}
                    {(scope == RubricScope::NeedsReview).then(||view!{
                        <button type="button" class="registry-secondary" disabled=move ||screen.result_controls_disabled()
                            on:click=move |_|screen.change_rule(rubric.clone(),None,false)>"Excluir desta consulta"</button>
                    })}
                </td>
            </tr>}
        }).collect_view()}</tbody>
    </table></div>}
}

fn scope_label(scope: RubricScope) -> &'static str {
    match scope {
        RubricScope::Included => "Incluída",
        RubricScope::Excluded => "Excluída por regra",
        RubricScope::OutsideScope => "Fora do escopo",
        RubricScope::NeedsReview => "Revisar",
    }
}

fn rubric_label(key: &RubricKey, description: &str) -> String {
    key.table.as_ref().map_or_else(
        || format!("{} · {description}", key.code),
        |table| format!("{} / {table} · {description}", key.code),
    )
}

#[component]
fn WorkerButton(screen: Screen, worker: WorkerKey, name: String) -> impl IntoView {
    view! {<button type="button" class="registry-choice" disabled=move ||screen.result_controls_disabled()
    on:click=move |_|screen.worker(worker.clone())>{name}</button>}
}

#[component]
fn MonthlyTable(report: std::sync::Arc<ReportView>, screen: Screen) -> impl IntoView {
    view! {
        <h3 id="consulta-valores-mensais" class="consultation-monthly-heading">"Valores considerados por competência"</h3>
        <div class="payroll-table-wrap" tabindex="0" role="region" aria-labelledby="consulta-valores-mensais">
        <table class="payroll-table consultation-worker-table consultation-monthly-table" aria-labelledby="consulta-valores-mensais">
        <thead><tr><th scope="col">"Trabalhador"</th><th scope="col">"CPF"</th><th scope="col">"Matrículas"</th>
            {report.periods.iter().map(|period|view!{<th scope="col">{period.clone()}</th>}).collect_view()}
            <th scope="col">"Valor total"</th><th scope="col">"Horas totais"</th><th scope="col">"Divisor mensal"</th><th scope="col">"Média mensal do valor"</th><th scope="col">"Média mensal de horas"</th><th scope="col">"Cobertura"</th>
        </tr></thead>
        <tbody>{report.workers.iter().map(|worker|view!{<tr>
            <th scope="row"><WorkerButton screen worker=worker.key.clone() name=worker.name.clone()/></th>
            <td>{formatted_cpf(&worker.key)}</td><td>{worker.matriculas.join(", ")}</td>
            {worker.months.iter().map(|month|view!{<td title=month.coverage.clone()>{month.figures.value.clone()}
                {month.pending.then_some(" · pendente")}</td>}).collect_view()}
            <td>{worker.totals.value.clone()}</td><td>{worker.totals.hours.clone()}</td>{average_cells(&worker.average, report.monthly_divisor)}<td class="payroll-text">{worker.coverage.clone()}</td>
        </tr>}).collect_view()}</tbody>
        <tfoot><tr><th scope="row">"Total da consulta"</th><td colspan="2"></td>
            {report.monthly_totals.iter().map(|month|view!{<td>{month.figures.value.clone()}<br/>{month.figures.hours.clone()} " h"</td>}).collect_view()}
            <td>{report.totals.value.clone()}</td><td>{report.totals.hours.clone()}</td>{average_cells(&report.average, report.monthly_divisor)}<td></td>
        </tr></tfoot>
    </table></div><p class="payroll-help">"Abra os detalhes do trabalhador para conferir o motivo de uma competência sem remuneração."</p>}
}

fn average_cells(average: &FiguresView, divisor: u32) -> impl IntoView {
    view! { <td>{divisor}</td><td>{average.value.clone()}</td><td>{average.hours.clone()}</td> }
}

fn rubric_cell(rubric: &RubricView) -> impl IntoView {
    view! {<td>{rubric.figures.clone()}{rubric.average.as_ref().map(|average| {
        view! {<small class="payroll-partial">{average.clone()}</small>}
    })}</td>}
}

#[component]
fn RubricTable(report: std::sync::Arc<ReportView>, screen: Screen) -> impl IntoView {
    view! {<div class="payroll-table-wrap" tabindex="0" role="region" aria-label="Valor e horas considerados por rubrica"><table class="payroll-table consultation-worker-table">
        <caption>"Valor e horas considerados por rubrica"</caption>
        <thead><tr><th scope="col">"Trabalhador"</th><th scope="col">"CPF"</th>
            {report.columns.iter().map(|rubric|view!{<th scope="col">{rubric_label(&rubric.key,&rubric.description)}</th>}).collect_view()}
            <th scope="col">"Valor total"</th><th scope="col">"Horas totais"</th>
        </tr></thead>
        <tbody>{report.workers.iter().map(|worker|view!{<tr>
            <th scope="row"><WorkerButton screen worker=worker.key.clone() name=worker.name.clone()/></th><td>{formatted_cpf(&worker.key)}</td>
            {worker.rubrics.iter().map(rubric_cell).collect_view()}
            <td>{worker.totals.value.clone()}</td><td>{worker.totals.hours.clone()}</td>
        </tr>}).collect_view()}</tbody>
        <tfoot><tr><th scope="row" colspan="2">"Total da consulta"</th>
            {report.rubrics.iter().map(rubric_cell).collect_view()}
            <td>{report.totals.value.clone()}</td><td>{report.totals.hours.clone()}</td>
        </tr></tfoot>
    </table></div>}
}

fn percent_cells(percentage: &PercentageView) -> impl IntoView {
    view! {<td>{percentage.base.clone()}</td><td>{percentage.additional.clone()}</td><td>{percentage.final_amount.clone()}</td>}
}

#[component]
fn PercentageTable(report: std::sync::Arc<ReportView>, screen: Screen) -> impl IntoView {
    view! {<div class="payroll-table-wrap" tabindex="0" role="region" aria-label="Percentual sobre o valor considerado"><table class="payroll-table consultation-worker-table">
        <caption>"Percentual sobre o valor considerado"</caption>
        <thead><tr><th scope="col">"Trabalhador"</th><th scope="col">"CPF"</th><th scope="col">"Base"</th><th scope="col">"Adicional"</th><th scope="col">"Valor final"</th></tr></thead>
        <tbody>{report.workers.iter().map(|worker|view!{<tr>
            <th scope="row"><WorkerButton screen worker=worker.key.clone() name=worker.name.clone()/></th><td>{formatted_cpf(&worker.key)}</td>
            {percent_cells(&worker.percentage)}
        </tr>}).collect_view()}</tbody>
        <tfoot><tr><th scope="row" colspan="2">"Total da consulta"</th>{percent_cells(&report.percentage)}</tr></tfoot>
    </table>{(!report.has_percentage).then_some("Informe um percentual nos filtros para calcular o adicional.")}</div>}
}

fn yes_no(value: bool) -> &'static str {
    if value {
        "Sim"
    } else {
        "Não"
    }
}

#[component]
fn WorkerDetail(screen: Screen, detail: DetailView, divisor: u32) -> impl IntoView {
    let worker = &detail.worker;
    let period = detail
        .months
        .first()
        .zip(detail.months.last())
        .map(|(first, last)| format!("Período: {} a {}", first.period, last.period));
    view! {<article class="registry-step consultation-detail" aria-label="Detalhes do trabalhador">
        <div class="section-head">
            <h3>{worker.name.clone()} " · " {formatted_cpf(&worker.key)}</h3>
            <button type="button" class="registry-secondary"
                on:click=move |_| {
                    screen.applied.update(|query| if let Some(query) = query { query.query.worker = None; });
                    screen.result.update(|report| if let Some(report) = report { report.detail = None; });
                }>"Fechar detalhes"</button>
        </div>
        <p>{format!("Matrículas: {} · {} · {} h",worker.matriculas.join(", "),worker.totals.value.clone(),worker.totals.hours.clone())}</p>
        <p>{period}</p>
        <details class="consultation-rules">
            <summary>"Critérios da memória histórica"</summary>
            <p>"O histórico agrupa pelo período da parcela, com a apuração dentro da janela. Confira as duas datas nos itens originais. A conferência por vínculo usa parcelas mensais cuja apuração coincide com o período da parcela e vínculos identificados. O histórico aplica os filtros, o agrupamento e o escopo de classificação selecionados."</p>
        </details>
        <p>{format!("Divisor mensal: {divisor} · Média mensal: {} · {} h",
            worker.average.value,worker.average.hours)}</p>
        <p>{worker.coverage.clone()}</p>
        <ul>{detail.employments.iter().map(|job|view!{<li>{format!("{} · Admissão: {} · Desligamento: {} · Situação atual: {}",
            job.matricula.as_deref().unwrap_or("Sem matrícula"),job.admission.as_deref().unwrap_or("—"),
            job.termination.as_deref().unwrap_or("—"),job.status.label())}</li>}).collect_view()}</ul>
        <div class="payroll-table-wrap" tabindex="0" role="region" aria-label="Rubricas do perfil por competência"><table class="payroll-table">
            <caption>"Rubricas do perfil por competência"</caption>
            <thead><tr><th scope="col">"Competência"</th><th scope="col">"Código / tabela"</th><th scope="col">"Descrição"</th>
                <th scope="col">"Incluir valor"</th><th scope="col">"Contar horas"</th><th scope="col">"Disponibilidade"</th>
                <th scope="col">"Valor considerado"</th><th scope="col">"Horas consideradas"</th></tr></thead>
            <tbody>{detail.months.iter().map(|month| {
                let rows = month.rubrics.iter().map(|line| {
                    view!{<tr><td>{month.period.clone()}</td>
                        <td>{line.rubric.table.as_ref().map_or_else(||line.rubric.code.clone(),|table|format!("{} / {table}",line.rubric.code))}</td>
                        <td>{line.description.clone()}</td>
                        <td>{yes_no(line.include_value)}</td><td>{yes_no(line.count_hours)}</td><td>{line.coverage.clone()}</td>
                        <td>{line.figures.value.clone()}</td><td>{line.figures.hours.clone()}</td></tr>}
                }).collect_view();
                let no_profile = month.rubrics.is_empty().then_some(" · Sem rubricas de perfil configuradas");
                view!{{rows}<tr class="consultation-subtotal"><th scope="row" colspan="6">
                    {format!("Subtotal {} · {}",month.period,month.coverage)} {no_profile}
                </th><td>{month.figures.value.clone()}</td><td>{month.figures.hours.clone()}</td></tr>}
            }).collect_view()}</tbody>
            <tfoot><tr><th scope="row" colspan="6">"Total do período"</th><td>{worker.totals.value.clone()}</td><td>{worker.totals.hours.clone()}</td></tr></tfoot>
        </table></div>
        <OriginalItems items=detail.original_items/>
        {(!detail.sources.is_empty()).then(||view!{<details><summary>"Eventos efetivos de origem"</summary>
            <ul>{detail.sources.into_iter().map(|source|view!{<li>{format!("{} · Evento {} · Recibo {} · Importação {}",
                source.period,source.event_id.as_deref().unwrap_or("—"),source.receipt.as_deref().unwrap_or("—"),
                source.import_id.as_deref().unwrap_or("—"))}</li>}).collect_view()}</ul>
            {detail.more_sources.then_some("Exibindo os primeiros 100 eventos.")}
        </details>})}
    </article>}
}

#[component]
fn OriginalItems(items: Vec<OriginalItemView>) -> impl IntoView {
    let opened = RwSignal::new(false);
    let items = std::sync::Arc::new(items);
    view! {
        <details class="consultation-rules" on:toggle=move |event| {
            let element = event_target::<leptos::web_sys::Element>(&event);
            opened.set(element.has_attribute("open"));
        }>
            <summary>"Ver todos os itens originais"</summary>
            {move ||opened.get().then(||{
                let items = items.clone();
                if items.is_empty() {
                    return view!{<p>"Nenhum item de remuneração efetiva neste período."</p>}.into_any();
                }
                view!{<div class="payroll-table-wrap" tabindex="0" role="region" aria-label="Itens originais de remuneração"><table class="payroll-table">
                    <thead><tr><th scope="col">"Período da parcela"</th><th scope="col">"Apuração"</th><th scope="col">"Matrícula"</th><th scope="col">"Código"</th>
                        <th scope="col">"Tabela"</th><th scope="col">"Quantidade original"</th><th scope="col">"Valor original"</th>
                        <th scope="col">"Fator"</th><th scope="col">"Natureza no recibo"</th></tr></thead>
                    <tbody>{items.iter().map(|item|view!{<tr>
                        <td>{item.period.clone()}</td><td>{item.competence.clone().unwrap_or_else(|| "—".into())}</td><td>{item.matricula.clone().unwrap_or_else(||"—".into())}</td>
                        <td>{item.rubric.code.clone()}</td><td>{item.rubric.table.clone().unwrap_or_else(||"—".into())}</td>
                        <td>{item.quantity.clone()}</td><td>{item.amount.clone()}</td>
                        <td>{item.factor.clone()}</td><td>{item.natures.join(", ")}</td>
                    </tr>}).collect_view()}</tbody>
                </table></div>}.into_any()
            })}
        </details>
    }
}
