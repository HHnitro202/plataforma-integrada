use crate::{
    consultation_period::{period_problem, PeriodOptions},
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
use crate::{consultation_period::period_options, registry::api};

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
}

impl Screen {
    fn result_controls_disabled(self) -> bool {
        self.busy.get() || self.stale()
    }

    fn draft(self) -> Option<Query> {
        let mut query = self.query.get();
        query.rate = parse_percentage(&self.percentage.get())?;
        query.page = 1;
        query.worker = None;
        Some(query)
    }

    fn stale(self) -> bool {
        self.applied.with(|applied| {
            applied.as_ref().is_some_and(|applied| {
                let mut filters = applied.clone();
                filters.page = 1;
                filters.worker = None;
                self.draft().as_ref() != Some(&filters)
            })
        })
    }

    fn export(self) {
        browser_only! {
            let Some(mut query)=self.applied.get_untracked() else {return;};
            if self.export_busy.get_untracked() {return;}
            query.page=1;
            query.worker=None;
            self.export_busy.set(true);
            self.error.set(None);
            leptos::task::spawn_local(async move {
                let result=api::download("/api/esocial/consulta/exportar/xlsx",&query).await;
                if self.export_busy.is_disposed() {return;}
                self.export_busy.set(false);
                if self.query.with_untracked(|draft|draft.company_id)==query.company_id {
                    if let Err(error)=result {self.error.set(Some(error));}
                }
            });
        }
    }

    fn consult(self) {
        let Some(query) = untrack(|| self.draft()) else {
            self.error
                .set(Some("Informe um percentual de zero a 100%.".into()));
            return;
        };
        if let Some(problem) = period_problem(&query.first, &query.last) {
            self.error.set(Some(problem.into()));
            return;
        }
        self.load(query);
    }

    #[cfg_attr(
        not(all(feature = "hydrate", target_arch = "wasm32")),
        allow(unused_variables)
    )]
    fn load(self, query: Query) {
        browser_only! {
            let request = self.report_request.get_untracked().wrapping_add(1);
            batch(|| {
                self.report_request.set(request);
                self.busy.set(true);
                self.report_failed.set(false);
                self.error.set(None);
            });
            leptos::task::spawn_local(async move {
                let result = api::post("/api/esocial/consulta", &query).await;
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
            self.query.set(Query {
                company_id,
                ..Query::default()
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
                let result = api::post::<Vec<String>>(
                    "/api/esocial/consulta/competencias",
                    &std::collections::BTreeMap::from([("company_id", company_id)]),
                ).await;
                if self.query.is_disposed() || self.period_request.get_untracked() != request {
                    return;
                }
                batch(|| {
                    self.period_busy.set(false);
                    match result {
                        Ok(periods) => {
                            self.period_options.set(period_options(&periods));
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

    fn change_rule(self, rubric: Rubric, monetary: Option<bool>, checked: bool) {
        if untrack(|| self.stale()) {
            return;
        }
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
        match monetary {
            Some(true) => rule.include_value = Some(checked),
            Some(false) => rule.count_hours = Some(checked),
            None => {
                rule.include_value = Some(false);
                rule.count_hours = Some(false);
            }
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
            <p role="status">{move || if screen.period_busy.get() {
                Some("Carregando competências…")
            } else if screen.busy.get() {
                Some("Consultando remuneração…")
            } else { None }}</p>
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
                    <select required
                        prop:value=move || query.with(|q| if q.company_id > 0 { q.company_id.to_string() } else { String::new() })
                        on:change=move |event| screen.company(event_target_value(&event).parse().unwrap_or(0))>
                        <option value="" prop:selected=move ||query.with(|q|q.company_id==0)>"Selecione"</option>
                        {move || screen.companies.get().into_iter().map(|company| view! {
                            <option value=company.id.to_string() prop:selected=move ||query.with(|q|q.company_id==company.id)>{company.name}</option>
                        }).collect_view()}
                    </select>
                </label>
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
                <label class="payroll-field">"Catálogo de rubricas"
                    <select disabled=move ||query.with(|q|q.reference_profile)
                        on:change=move |event| {
                            let value=event_target_value(&event);
                            query.update(|q| { q.catalog_id=value.parse().ok(); q.overrides.clear(); });
                        }>
                        <option value="company" prop:selected=move ||query.with(|q|q.catalog_id.is_none())>"Catálogo associado à empresa"</option>
                        {move || screen.catalog_options.get().catalogs.into_iter().map(|item|view!{
                            <option value=item.id.to_string() prop:selected=move ||query.with(|q|q.catalog_id==Some(item.id))>
                                {format!("{} · {}",item.name,item.source)}
                            </option>
                        }).collect_view()}
                    </select>
                </label>
                <label class="payroll-field">"Perfil de cálculo"
                    <select on:change=move |event| {
                            let value=event_target_value(&event);
                            query.update(|q| {
                                q.reference_profile=value=="reference";
                                q.profile_id=value.parse().ok();
                                if q.reference_profile { q.catalog_id=None; }
                                q.overrides.clear();
                            });
                        }>
                        <option value="company" prop:selected=move ||query.with(|q|!q.reference_profile && q.profile_id.is_none())>"Perfil associado à empresa"</option>
                        {move || screen.catalog_options.get().profiles.into_iter().map(|item|view!{
                            <option value=item.id.to_string() prop:selected=move ||query.with(|q|q.profile_id==Some(item.id))>{item.name}</option>
                        }).collect_view()}
                        <option value="reference" prop:selected=move ||query.with(|q|q.reference_profile)>"Perfil da planilha de referência"</option>
                    </select>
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
                <button type="submit" class="primary" disabled=move || screen.period_busy.get()>"Consultar"</button>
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
    if worker
        .months
        .iter()
        .any(|month| month.coverage == MonthCoverage::ExpectedMissing && !month.pending)
    {
        descriptions.push("Remuneração esperada ausente");
    }
    if worker
        .months
        .iter()
        .any(|month| month.coverage == MonthCoverage::Unknown && !month.pending)
    {
        descriptions.push("Cobertura do vínculo desconhecida");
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

fn month_coverage(month: &Month) -> &'static str {
    if month.pending {
        return "Eventos pendentes de reconciliação";
    }
    match month.coverage {
        MonthCoverage::Effective => "Remuneração efetiva disponível",
        MonthCoverage::BeforeAdmission => "Antes da admissão",
        MonthCoverage::AfterTermination => "Após o desligamento",
        MonthCoverage::BetweenRelationships => "Entre vínculos",
        MonthCoverage::ExpectedMissing => "Remuneração esperada ausente",
        MonthCoverage::Unknown => "Cobertura do vínculo desconhecida",
    }
}

fn applied_filters(query: &Query) -> String {
    let group = if query.group == GroupBy::Person {
        "Por CPF"
    } else {
        "Por vínculo"
    };
    let coverage = match query.coverage {
        CoverageFilter::WithRemuneration => "Com remuneração ou evento pendente",
        CoverageFilter::All => "Inclui cadastrados sem remuneração",
        CoverageFilter::WithoutRemuneration => "Somente sem remuneração efetiva",
    };
    let overtime = match query.overtime {
        OvertimeFilter::All => "Todos os resultados",
        OvertimeFilter::WithOvertime => "Com horas ou valores considerados",
        OvertimeFilter::Zero => "Com zero confirmado",
    };
    let sort = match query.sort {
        Sort::Name => "Nome",
        Sort::Value => "Maior valor",
        Sort::Hours => "Maior quantidade de horas",
    };
    let mut filters = vec![
        format!("{} a {}", query.first, query.last),
        query
            .status
            .map(|status| format!("Situação atual · {}", status.label()))
            .unwrap_or_else(|| "Todas as situações atuais".into()),
        group.into(),
        coverage.into(),
        overtime.into(),
        format!("Ordem · {sort}"),
    ];
    if query.reference_profile {
        filters.push("Perfil da planilha de referência".into());
    } else {
        if query.catalog_id.is_none() {
            filters.push("Catálogo associado à empresa".into());
        }
        if query.profile_id.is_none() {
            filters.push("Perfil associado à empresa".into());
        }
    }
    for (label, term) in [
        ("Nome", &query.name),
        ("CPF", &query.cpf),
        ("Matrícula", &query.matricula),
    ] {
        if !term.trim().is_empty() {
            filters.push(format!("{label} · {}", term.trim()));
        }
    }
    if let Some(rate) = query
        .rate
        .or_else(|| query.reference_profile.then(|| Decimal::new(45, 3)))
    {
        let percentage = (rate * Decimal::from(100)).normalize();
        filters.push(format!(
            "Percentual · {}%",
            number(percentage, percentage.scale())
        ));
    }
    if !query.overrides.is_empty() {
        filters.push(format!("Ajustes temporários · {}", query.overrides.len()));
    }
    filters.join(" · ")
}

fn average_reasons(report: &Report) -> String {
    let mut reasons = Vec::new();
    if report.unclassified {
        reasons.push("rubricas a revisar".into());
    }
    if report.coverage.expected_missing > 0 {
        reasons.push(format!(
            "remuneração esperada ausente em {} trabalhador-mês",
            report.coverage.expected_missing
        ));
    }
    if report.coverage.unknown > 0 {
        reasons.push(format!(
            "cobertura do vínculo desconhecida em {} trabalhador-mês",
            report.coverage.unknown
        ));
    }
    if report.pending_company {
        reasons.push("eventos pendentes".into());
    }
    if report.coverage.missing_quantities {
        reasons.push("quantidades de horas ausentes".into());
    }
    format!("Médias parciais. {}.", reasons.join(" · "))
}

#[component]
fn Results(screen: Screen, report: Report) -> impl IntoView {
    let page = report.page;
    let page_count = report.page_count;
    let company = report.company.name.clone();
    let pending = report.pending_company;
    let applied = screen.applied.get_untracked();
    let missing_periods = report
        .periods
        .iter()
        .filter(|period| !report.company_periods.contains(period))
        .cloned()
        .collect::<Vec<_>>();
    let period_summary = format!("{} competências selecionadas · {} com remuneração efetiva da empresa · {} sem remuneração efetiva da empresa",
        report.periods.len(), report.company_periods.len(), missing_periods.len());
    let report = std::sync::Arc::new(report);
    view! {
        <section class="payroll-card registry-step">
            <div class="section-head">
                <h2>{company}</h2>
                <button type="button" class="registry-secondary" disabled=move ||screen.export_busy.get()
                    title="Exporta todos os resultados com os filtros aplicados"
                    on:click=move |_|screen.export()>
                    {move ||if screen.export_busy.get() {"Gerando XLSX…"} else {"Exportar XLSX"}}
                </button>
            </div>
            <div class="consultation-applied">
                <strong>"Filtros aplicados"</strong>
                {applied.as_ref().map(|query|view!{<p>{applied_filters(query)}</p>})}
                <p>{period_summary}</p>
                <p>{format!("{} · Divisor mensal: {}",report.average_method.label(),report.monthly_divisor)}</p>
                {(!missing_periods.is_empty()).then(||view!{<p class="notice">
                    "Sem remuneração efetiva da empresa nas competências " {missing_periods.join(", ")} ". O divisor permanece o do período selecionado."
                </p>})}
                {applied.as_ref().is_some_and(|query|query.status.is_some()).then(||view!{
                    <p class="notice">"A situação atual do vínculo restringe este resultado e pode excluir remunerações históricas válidas."</p>
                })}
            </div>
            {move || {
                if screen.busy.get() {
                    Some("Consulta em andamento. Exibindo o resultado anterior enquanto o novo é carregado.")
                } else if screen.report_failed.get() {
                    Some("A nova consulta falhou. Exibindo o resultado anterior.")
                } else if screen.stale() {
                    Some("Filtros alterados. Exibindo o resultado anterior até você consultar novamente.")
                } else { None }
            }.map(|warning|view!{<p role="status" class="notice">{warning}</p>})}
            <p>{format!("{} resultados · {} com remuneração efetiva", report.worker_count, report.workers_with_remuneration)}</p>
            {report.catalogs.iter().map(|entry|view!{<p>{format!("{} · {} · {} · {} a {}",entry.catalog,entry.source,
                entry.profile.as_deref().unwrap_or("Perfil não definido"),entry.first,entry.last)}</p>}).collect_view()}
            {report.unclassified.then(||view!{<details class="consultation-rules notice">
                <summary>"Rubricas a revisar. Os resultados são parciais."</summary>
                <p><A href=format!("/esocial/rubricas?empresa={}",report.company.id)>"Revisar catálogo e perfil"</A>
                    " ou use as inclusões temporárias desta consulta."</p>
                <ul>{report.classification_issues.iter().map(|issue|view!{
                    <li>{rubric_label(&issue.key,issue.reason.label())} " · " {issue.periods.join(", ")}</li>
                }).collect_view()}</ul>
            </details>})}
            {report.average.as_ref().is_some_and(|average|average.provisional).then(||view!{
                <p class="notice">{average_reasons(&report)}</p>})}
            {pending.then(||view!{<p class="notice">"A empresa tem eventos pendentes ou conflitantes neste intervalo. Os totais usam os eventos efetivos disponíveis."</p>})}
            <details class="consultation-rules" open=move || screen.rules_open.get()
              on:toggle=move |event| {
                  let element = event_target::<leptos::web_sys::Element>(&event);
                  screen.rules_open.set(element.has_attribute("open"));
              }>
                <summary>"Ajustar inclusões para esta consulta"</summary>
                <Rules screen columns=report.columns.clone()/>
            </details>
            {report.detail.clone().map(|detail| view!{<WorkerDetail screen detail divisor=report.monthly_divisor company_periods=report.company_periods.clone()/>})}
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
fn WorkerButton(screen: Screen, worker: Worker) -> impl IntoView {
    let name = worker_name(&worker);
    view! {<button type="button" class="registry-choice" disabled=move ||screen.result_controls_disabled()
    on:click=move |_|screen.worker(worker.key.clone())>{name}</button>}
}

#[component]
fn MonthlyTable(report: std::sync::Arc<Report>, screen: Screen) -> impl IntoView {
    view! {
        <h3 id="consulta-valores-mensais" class="consultation-monthly-heading">"Valores considerados por competência"</h3>
        <div class="payroll-table-wrap" tabindex="0" role="region" aria-labelledby="consulta-valores-mensais">
        <table class="payroll-table consultation-worker-table consultation-monthly-table" aria-labelledby="consulta-valores-mensais">
        <thead><tr><th scope="col">"Trabalhador"</th><th scope="col">"CPF"</th><th scope="col">"Matrículas"</th>
            {report.periods.iter().map(|period|view!{<th scope="col">{period.clone()}</th>}).collect_view()}
            <th scope="col">"Valor total"</th><th scope="col">"Horas totais"</th><th scope="col">"Divisor mensal"</th><th scope="col">"Média mensal do valor"</th><th scope="col">"Média mensal de horas"</th><th scope="col">"Cobertura"</th>
        </tr></thead>
        <tbody>{report.workers.iter().map(|worker|view!{<tr>
            <th scope="row"><WorkerButton screen worker=worker.clone()/></th>
            <td>{formatted_cpf(&worker.key)}</td><td>{worker.matriculas.join(", ")}</td>
            {worker.months.iter().map(|month|view!{<td title=month_coverage(month)>{amount(month.figures.as_ref())}
                {month.pending.then_some(" · pendente")}</td>}).collect_view()}
            <td>{amount(worker.totals.as_ref())}</td><td>{hours(worker.totals.as_ref())}</td>{average_cells(worker.average.as_ref(), report.monthly_divisor)}<td class="payroll-text">{coverage(worker)}</td>
        </tr>}).collect_view()}</tbody>
        <tfoot><tr><th scope="row">"Total da consulta"</th><td colspan="2"></td>
            {report.monthly_totals.iter().map(|month|view!{<td>{amount(month.figures.as_ref())}<br/>{hours(month.figures.as_ref())} " h"</td>}).collect_view()}
            <td>{amount(report.totals.as_ref())}</td><td>{hours(report.totals.as_ref())}</td>{average_cells(report.average.as_ref(), report.monthly_divisor)}<td></td>
        </tr></tfoot>
    </table></div><p class="payroll-help">"Abra os detalhes do trabalhador para conferir o motivo de uma competência sem remuneração."</p>}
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
    view! {<div class="payroll-table-wrap" tabindex="0" role="region" aria-label="Valor e horas considerados por rubrica"><table class="payroll-table consultation-worker-table">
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
        <tfoot><tr><th scope="row">"Total da consulta"</th><td></td>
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
    view! {<div class="payroll-table-wrap" tabindex="0" role="region" aria-label="Percentual sobre o valor considerado"><table class="payroll-table consultation-worker-table">
        <caption>"Percentual sobre o valor considerado"</caption>
        <thead><tr><th scope="col">"Trabalhador"</th><th scope="col">"CPF"</th><th scope="col">"Base"</th><th scope="col">"Adicional"</th><th scope="col">"Valor final"</th></tr></thead>
        <tbody>{report.workers.iter().map(|worker|view!{<tr>
            <th scope="row"><WorkerButton screen worker=worker.clone()/></th><td>{formatted_cpf(&worker.key)}</td>
            {percent_cells(worker.percentage.as_ref())}
        </tr>}).collect_view()}</tbody>
        <tfoot><tr><th scope="row">"Total da consulta"</th><td></td>{percent_cells(report.percentage.as_ref())}</tr></tfoot>
    </table></div>{report.percentage.is_none().then(|| view! {<p class="payroll-help">"Informe um percentual nos filtros para calcular o adicional."</p>})}}
}

fn yes_no(value: bool) -> &'static str {
    if value {
        "Sim"
    } else {
        "Não"
    }
}

#[component]
fn WorkerDetail(
    screen: Screen,
    detail: Detail,
    divisor: u32,
    company_periods: Vec<String>,
) -> impl IntoView {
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
        <div class="payroll-table-wrap" tabindex="0" role="region" aria-label="Rubricas do perfil por competência"><table class="payroll-table">
            <caption>"Rubricas do perfil por competência"</caption>
            <thead><tr><th scope="col">"Competência"</th><th scope="col">"Código / tabela"</th><th scope="col">"Descrição"</th>
                <th scope="col">"Incluir valor"</th><th scope="col">"Contar horas"</th><th scope="col">"Disponibilidade"</th>
                <th scope="col">"Valor considerado"</th><th scope="col">"Horas consideradas"</th></tr></thead>
            <tbody>{worker.months.iter().zip(&detail.profile_months).map(|(month, profile)| {
                let availability = if !company_periods.contains(&month.period) { "Sem remuneração efetiva da empresa" } else { month_coverage(month) };
                let rows = profile.rubrics.iter().map(|line| {
                    let status = if line.present { "Consta no evento" }
                        else if line.figures.is_some() { "Rubrica ausente no evento" }
                        else { availability };
                    view!{<tr><td>{month.period.clone()}</td>
                        <td>{line.rubric.table.as_ref().map_or_else(||line.rubric.code.clone(),|table|format!("{} / {table}",line.rubric.code))}</td>
                        <td class="payroll-text">{line.description.clone()}</td>
                        <td>{yes_no(line.include_value)}</td><td>{yes_no(line.count_hours)}</td><td>{status}</td>
                        <td>{amount(line.figures.as_ref())}</td><td>{hours(line.figures.as_ref())}</td></tr>}
                }).collect_view();
                let no_profile = profile.rubrics.is_empty().then_some(" · Sem rubricas de perfil configuradas");
                view!{{rows}<tr class="consultation-subtotal"><th scope="row" colspan="6">
                    {format!("Subtotal {} · {}",month.period,availability)} {no_profile}
                </th><td>{amount(month.figures.as_ref())}</td><td>{hours(month.figures.as_ref())}</td></tr>}
            }).collect_view()}</tbody>
            <tfoot><tr><th scope="row" colspan="6">"Total do período"</th><td>{amount(worker.totals.as_ref())}</td><td>{hours(worker.totals.as_ref())}</td></tr></tfoot>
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
fn OriginalItems(items: Vec<OriginalItem>) -> impl IntoView {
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
                    <thead><tr><th scope="col">"Competência"</th><th scope="col">"Matrícula"</th><th scope="col">"Código"</th>
                        <th scope="col">"Tabela"</th><th scope="col">"Quantidade original"</th><th scope="col">"Valor original"</th>
                        <th scope="col">"Fator"</th><th scope="col">"Natureza no recibo"</th></tr></thead>
                    <tbody>{items.iter().map(|item|view!{<tr>
                        <td>{item.period.clone()}</td><td>{item.matricula.clone().unwrap_or_else(||"—".into())}</td>
                        <td>{item.rubric.code.clone()}</td><td>{item.rubric.table.clone().unwrap_or_else(||"—".into())}</td>
                        <td>{original_quantity(item.quantity)}</td><td>{currency(item.amount)}</td>
                        <td>{original_quantity(item.factor)}</td><td>{item.natures.join(", ")}</td>
                    </tr>}).collect_view()}</tbody>
                </table></div>}.into_any()
            })}
        </details>
    }
}

fn original_quantity(value: Option<Decimal>) -> String {
    value.map_or_else(
        || "—".into(),
        |value| number(value, value.normalize().scale().max(2)),
    )
}
