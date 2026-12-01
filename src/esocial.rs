use leptos::prelude::*;
use module_esocial::model::{
    Decimal, ErrorCode, PayrollPreview, RoundingStrategy, RubricBreakdown,
};
use serde::{Deserialize, Serialize};

pub(crate) const FILES_ENDPOINT: &str = "/api/esocial/files";
pub(crate) const PREVIEW_ENDPOINT: &str = "/api/esocial/preview";
pub(crate) const REQUEST_HEADER: &str = "x-esocial-request";

#[derive(Clone, Deserialize, Serialize)]
pub(crate) struct LocalFile {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub size_bytes: Option<u64>,
}

#[derive(Clone, Default, Deserialize, Serialize)]
pub(crate) struct LocalFiles {
    pub enabled: bool,
    pub files: Vec<LocalFile>,
}

#[derive(Deserialize, Serialize)]
pub(crate) struct ApiProblem {
    pub code: ErrorCode,
    pub message: String,
}

#[component]
pub(crate) fn ImportPage() -> AnyView {
    let form = NodeRef::<leptos::html::Form>::new();
    let ready = RwSignal::new(false);
    let local_checked = RwSignal::new(false);
    let local_files = RwSignal::new(LocalFiles::default());
    let local_problem = RwSignal::new(None::<String>);
    let server_source = RwSignal::new(false);
    let busy = RwSignal::new(false);
    let problem = RwSignal::new(None::<String>);
    let result = RwSignal::new(None::<PayrollPreview>);

    #[cfg(all(feature = "hydrate", target_arch = "wasm32"))]
    Effect::new(move |_| {
        ready.set(true);
        leptos::task::spawn_local(async move {
            let response = browser::files().await;
            if !local_files.is_disposed() {
                match response {
                    Ok(files) => local_files.set(files),
                    Err(message) => local_problem.set(Some(message)),
                }
                local_checked.set(true);
            }
        });
    });

    let submit = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        #[cfg(all(feature = "hydrate", target_arch = "wasm32"))]
        {
            if busy.get_untracked() {
                return;
            }
            let Some(form) = form.get_untracked() else {
                return;
            };
            result.set(None);
            problem.set(None);
            let Ok(data) = web_sys::FormData::new_with_form(&form) else {
                problem.set(Some("Não foi possível preparar o formulário.".into()));
                return;
            };
            busy.set(true);
            leptos::task::spawn_local(async move {
                let response = browser::preview(data).await;
                if !busy.is_disposed() {
                    busy.set(false);
                    match response {
                        Ok(preview) => result.set(Some(preview)),
                        Err(message) => problem.set(Some(message)),
                    }
                }
            });
        }
    };

    view! {
        <section class="content payroll-page">
            <h1>"Prévia de processamento do eSocial"</h1>
            <p class="lead">"Calcule horas extras de uma matrícula em uma competência. Esta prévia não cria uma importação nem publica remuneração."</p>

            <form class="payroll-card payroll-form" method="post" enctype="multipart/form-data"
                node_ref=form on:submit=submit aria-busy=move || busy.get().to_string()>
                <ImportFields busy server_source local_files/>

                {move || local_problem.get().map(|message| view! {
                    <p class="payroll-help" role="status">{message}</p>
                })}
                <Show when=move || local_checked.get() && !server_source.get() && !local_files.with(|list| list.enabled)
                    && local_problem.with(|message| message.is_none())>
                    <p class="payroll-help">"A pasta de importação do servidor está desativada."</p>
                </Show>
                <Show when=move || server_source.get() && local_files.with(|list| list.files.is_empty())>
                    <p class="payroll-help">"Nenhum arquivo ZIP ou XML está disponível na pasta do servidor."</p>
                </Show>
                <div class="payroll-actions">
                    <button class="primary" type="submit" disabled=move || !ready.get() || busy.get() ||
                        (server_source.get() && local_files.with(|list| list.files.is_empty()))>
                        "Processar arquivo"
                    </button>
                    <span role="status" class="payroll-progress">
                        {move || busy.get().then_some("Processando arquivo…")}
                    </span>
                </div>
            </form>

            {move || problem.get().map(|message| view! {
                <p class="payroll-error" role="alert">{message}</p>
            })}
            {move || result.get().map(|result| view! { <Results result/> })}
        </section>
    }
    .into_any()
}

#[component]
fn ImportFields(
    busy: RwSignal<bool>,
    server_source: RwSignal<bool>,
    local_files: RwSignal<LocalFiles>,
) -> AnyView {
    view! {
        <fieldset disabled=move || busy.get()>
            <legend>"Arquivo e seleção"</legend>
            <div class="payroll-fields">
                <label class="payroll-field">
                    "Origem do arquivo"
                    <select on:change=move |event| {
                        server_source.set(event_target_value(&event) == "server");
                    }>
                        <option value="browser">"Meu computador"</option>
                        <option value="server" disabled=move || !local_files.with(|list| list.enabled)>
                            "Pasta do servidor"
                        </option>
                    </select>
                </label>
                <Show when=move || server_source.get() fallback=move || view! {
                    <label class="payroll-field">
                        "Arquivo ZIP ou XML"
                        <input type="file" name="file" accept=".zip,.xml,application/zip,application/xml,text/xml" required/>
                    </label>
                }>
                    <label class="payroll-field">
                        "Arquivo da pasta"
                        <select name="local_file" required>
                            <option value="">"Selecione um arquivo"</option>
                            {move || local_files.with(|list| list.files.iter().cloned().map(|file| view! {
                                <option value=file.id>{file.name}</option>
                            }).collect_view())}
                        </select>
                    </label>
                </Show>
                <label class="payroll-field">
                    "Competência"
                    <input name="competence" type="text" placeholder="AAAA-MM" pattern="[0-9]{4}-(0[1-9]|1[0-2])"
                        maxlength="7" required aria-describedby="payroll-competence-help"/>
                    <small id="payroll-competence-help">"Formato AAAA-MM"</small>
                </label>
                <label class="payroll-field">
                    "Matrícula"
                    <input name="matricula" type="text" maxlength="30" required/>
                </label>
                <label class="payroll-field">
                    "Percentual adicional (%)"
                    <input name="additional_percentage" type="text" inputmode="decimal" value="4,5"
                        maxlength="32" required/>
                </label>
            </div>
        </fieldset>
    }
    .into_any()
}

#[component]
fn Results(result: PayrollPreview) -> impl IntoView {
    let partial_hours = result
        .rubrics
        .iter()
        .any(|line| line.count_hours && line.missing_quantity);
    let hours_label = if partial_hours {
        "Horas consideradas (parcial)"
    } else {
        "Horas consideradas"
    };
    let additional_label = result
        .totals
        .additional_rate
        .checked_mul(Decimal::ONE_HUNDRED)
        .map(|percentage| format!("Adicional ({}%)", number(percentage, 2)))
        .unwrap_or_else(|| "Adicional".into());
    let has_warnings = !result.warnings.is_empty();
    view! {
        <section class="payroll-card payroll-result" aria-labelledby="payroll-result-title">
            <div class="payroll-result-heading" role="status">
                <h2 id="payroll-result-title">"Resultado do cálculo"</h2>
                <p>{format!("Competência {} · Matrícula {}", result.competence, result.matricula)}</p>
            </div>
            <dl class="payroll-totals">
                <div><dt>{hours_label}</dt><dd>{number(result.totals.hours, 2)}</dd></div>
                <div><dt>"Valor considerado"</dt><dd>{currency(result.totals.value)}</dd></div>
                <div><dt>{additional_label}</dt><dd>{currency(result.totals.additional_value)}</dd></div>
                <div class="payroll-final"><dt>"Total com adicional"</dt><dd>{currency(result.totals.value_with_additional)}</dd></div>
            </dl>
            <Show when=move || has_warnings>
                {let warnings = result.warnings.clone(); view! {
                    <ul class="payroll-warnings" aria-label="Avisos do cálculo">
                        {warnings.into_iter().map(|warning| view! { <li>{warning}</li> }).collect_view()}
                    </ul>
                }}
            </Show>
            <div class="payroll-table-wrap" tabindex="0" role="region" aria-label="Detalhamento por rubrica">
                <table class="payroll-table">
                    <thead>
                        <tr>
                            <th scope="col">"Rubrica"</th>
                            <th scope="col">"Quantidade bruta"</th>
                            <th scope="col">"Valor bruto"</th>
                            <th scope="col">"Incluir valor"</th>
                            <th scope="col">"Contar horas"</th>
                            <th scope="col">"Horas consideradas"</th>
                            <th scope="col">"Valor considerado"</th>
                        </tr>
                    </thead>
                    <tbody>{result.rubrics.into_iter().map(|line| view! { <RubricRow line/> }).collect_view()}</tbody>
                </table>
            </div>
        </section>
    }
}

#[component]
fn RubricRow(line: RubricBreakdown) -> impl IntoView {
    let raw_quantity = line.raw_quantity.map(|quantity| number(quantity, 2));
    let no_hours = line.count_hours && line.missing_quantity && raw_quantity.is_none();
    let partial = line.count_hours && line.missing_quantity && !no_hours;
    view! {
        <tr>
            <th scope="row"><span class="payroll-code">{line.code}</span>{line.description}</th>
            <td>{raw_quantity.unwrap_or_else(|| "Não informada".into())}</td>
            <td>{currency(line.raw_value)}</td>
            <td><span class:included=line.include_value class="payroll-switch">{if line.include_value { "Sim" } else { "Não" }}</span></td>
            <td><span class:included=line.count_hours class="payroll-switch">{if line.count_hours { "Sim" } else { "Não" }}</span></td>
            <td>
                {if no_hours { "Não informadas".into() } else { number(line.considered_hours, 2) }}
                {partial.then(|| view! { <small class="payroll-partial">"Parcial"</small> })}
            </td>
            <td>{currency(line.considered_value)}</td>
        </tr>
    }
}

pub(crate) fn currency(value: Decimal) -> String {
    format!("R$\u{a0}{}", number(value, 2))
}

pub(crate) fn number(value: Decimal, digits: u32) -> String {
    let value = value.round_dp_with_strategy(digits, RoundingStrategy::MidpointAwayFromZero);
    let digits = digits as usize;
    let formatted = format!("{value:.digits$}");
    let (whole, fraction) = formatted.split_once('.').unwrap_or((&formatted, ""));
    let (sign, whole) = whole
        .strip_prefix('-')
        .map_or(("", whole), |whole| ("-", whole));
    let mut result = String::from(sign);
    for (index, character) in whole.chars().enumerate() {
        if index > 0 && (whole.len() - index) % 3 == 0 {
            result.push('.');
        }
        result.push(character);
    }
    if !fraction.is_empty() {
        result.push(',');
        result.push_str(fraction);
    }
    result
}

#[cfg(all(feature = "hydrate", target_arch = "wasm32"))]
mod browser {
    use super::*;
    use gloo_net::http::{Request, Response};
    use serde::de::DeserializeOwned;

    const CONNECTION_ERROR: &str = "Não foi possível comunicar com a plataforma.";

    pub(super) async fn files() -> Result<LocalFiles, String> {
        let response = Request::get(FILES_ENDPOINT)
            .header(REQUEST_HEADER, "1")
            .send()
            .await
            .map_err(|_| CONNECTION_ERROR.to_owned())?;
        read(response).await
    }

    pub(super) async fn preview(data: web_sys::FormData) -> Result<PayrollPreview, String> {
        let request =
            crate::csrf_header(Request::post(PREVIEW_ENDPOINT).header(REQUEST_HEADER, "1"))
                .body(data)
                .map_err(|_| CONNECTION_ERROR.to_owned())?;
        let response = request
            .send()
            .await
            .map_err(|_| CONNECTION_ERROR.to_owned())?;
        read(response).await
    }

    async fn read<T: DeserializeOwned>(response: Response) -> Result<T, String> {
        if response.ok() {
            response
                .json()
                .await
                .map_err(|_| "A plataforma retornou uma resposta inválida.".into())
        } else {
            Err(response
                .json::<ApiProblem>()
                .await
                .map(|error| error.message)
                .unwrap_or_else(|_| CONNECTION_ERROR.into()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_brazilian_currency_with_exact_display_rounding() {
        let total = Decimal::from_str_exact("1945.22570").unwrap();
        assert_eq!(currency(total), "R$\u{a0}1.945,23");
        let quantity = Decimal::from_str_exact("-1234567.005").unwrap();
        assert_eq!(number(quantity, 2), "-1.234.567,01");
    }
}
