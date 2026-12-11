use crate::{
    esocial::LocalFiles,
    registry::{browser_only, registration_input::format_number},
};
use leptos::prelude::*;
use leptos_router::components::A;
use module_esocial::import_model::{EmployerSummary, ImportSummary, Publication};
use platform_core::identifier::IdentifierKind;

const MAX_FILES: usize = 50;

#[derive(Clone, Default, serde::Deserialize)]
struct History {
    enabled: bool,
    issue: Option<String>,
    jobs: Vec<ImportSummary>,
}

#[derive(Clone, PartialEq)]
struct SelectedFile {
    id: String,
    name: String,
    bytes: Option<u64>,
}

#[derive(Clone)]
#[cfg_attr(
    not(all(feature = "hydrate", target_arch = "wasm32")),
    allow(dead_code)
)]
struct StagedBatch {
    id: String,
    count: usize,
}

#[derive(Clone, Copy)]
struct Intake {
    history: RwSignal<Option<History>>,
    files: RwSignal<LocalFiles>,
    message: RwSignal<Option<String>>,
    #[cfg(all(feature = "hydrate", target_arch = "wasm32"))]
    loading: RwSignal<bool>,
    local: RwSignal<bool>,
    busy: RwSignal<bool>,
    dragging: RwSignal<bool>,
    selected_uploads: RwSignal<Vec<SelectedFile>>,
    selected_local: RwSignal<Vec<SelectedFile>>,
    progress: RwSignal<Option<(usize, usize)>>,
    staged: RwSignal<Option<StagedBatch>>,
    current_batch: RwSignal<Option<String>>,
    form: NodeRef<leptos::html::Form>,
    #[cfg(all(feature = "hydrate", target_arch = "wasm32"))]
    browser_files: StoredValue<Vec<(String, web_sys::File)>, LocalStorage>,
    #[cfg(all(feature = "hydrate", target_arch = "wasm32"))]
    next_id: StoredValue<usize>,
}

impl Intake {
    fn new() -> Self {
        Self {
            history: RwSignal::new(None),
            files: RwSignal::new(LocalFiles::default()),
            message: RwSignal::new(None),
            #[cfg(all(feature = "hydrate", target_arch = "wasm32"))]
            loading: RwSignal::new(false),
            local: RwSignal::new(false),
            busy: RwSignal::new(false),
            dragging: RwSignal::new(false),
            selected_uploads: RwSignal::new(Vec::new()),
            selected_local: RwSignal::new(Vec::new()),
            progress: RwSignal::new(None),
            staged: RwSignal::new(None),
            current_batch: RwSignal::new(None),
            form: NodeRef::new(),
            #[cfg(all(feature = "hydrate", target_arch = "wasm32"))]
            browser_files: StoredValue::new_local(Vec::new()),
            #[cfg(all(feature = "hydrate", target_arch = "wasm32"))]
            next_id: StoredValue::new(0),
        }
    }

    fn selection(self) -> RwSignal<Vec<SelectedFile>> {
        if self.local.get() {
            self.selected_local
        } else {
            self.selected_uploads
        }
    }

    fn locked(self) -> bool {
        self.busy.get() || self.staged.with(Option::is_some)
    }

    fn remove(self, id: &str) {
        if self.locked() {
            return;
        }
        self.selection()
            .update(|files| files.retain(|file| file.id != id));
        browser_only! {
            if !self.local.get_untracked() {
                self.browser_files.update_value(|files| files.retain(|(key, _)| key != id));
            }
        }
    }

    #[cfg(all(feature = "hydrate", target_arch = "wasm32"))]
    fn add_files(self, list: web_sys::FileList) {
        if self.locked() {
            return;
        }
        let remaining = MAX_FILES.saturating_sub(self.selected_uploads.with_untracked(Vec::len));
        let mut added = Vec::new();
        let mut invalid = 0;
        let mut exceeded = false;
        for index in 0..list.length() {
            let Some(file) = list.get(index) else {
                continue;
            };
            let name = file.name();
            let allowed = name.len() <= 255
                && !name
                    .chars()
                    .any(|ch| ch.is_control() || matches!(ch, '/' | '\\'))
                && name.rsplit_once('.').is_some_and(|(base, extension)| {
                    !base.is_empty()
                        && (extension.eq_ignore_ascii_case("xml")
                            || extension.eq_ignore_ascii_case("zip"))
                });
            if !allowed || file.size() <= 0.0 {
                invalid += 1;
                continue;
            }
            if added.len() == remaining {
                exceeded = true;
                break;
            }
            let index = self.next_id.get_value();
            self.next_id.set_value(index + 1);
            let id = format!("arquivo-{index}");
            added.push(SelectedFile {
                id: id.clone(),
                name,
                bytes: Some(file.size() as u64),
            });
            self.browser_files
                .update_value(|files| files.push((id, file)));
        }
        self.selected_uploads.update(|files| files.extend(added));
        if exceeded {
            self.message
                .set(Some(format!("O lote comporta até {MAX_FILES} arquivos.")));
        } else if invalid > 0 {
            self.message.set(Some(
                "Selecione arquivos ZIP ou XML com conteúdo e nome válido.".into(),
            ));
        } else {
            self.message.set(None);
        }
    }

    #[cfg(all(feature = "hydrate", target_arch = "wasm32"))]
    fn read_local(self, select: &web_sys::HtmlSelectElement) {
        let Some(form) = self.form.get_untracked() else {
            return;
        };
        let Ok(data) = web_sys::FormData::new_with_form(&form) else {
            return;
        };
        let ids: std::collections::HashSet<_> = data
            .get_all("local_file")
            .iter()
            .filter_map(|id| id.as_string())
            .collect();
        if ids.len() > MAX_FILES {
            select.set_selected_index(-1);
            self.selected_local.set(Vec::new());
            self.message
                .set(Some(format!("O lote comporta até {MAX_FILES} arquivos.")));
            return;
        }
        let selected = self.files.with_untracked(|files| {
            files
                .files
                .iter()
                .filter(|file| ids.contains(&file.id))
                .map(|file| SelectedFile {
                    id: file.id.clone(),
                    name: file.name.clone(),
                    bytes: file.size_bytes,
                })
                .collect()
        });
        self.message.set(None);
        self.selected_local.set(selected);
    }

    #[cfg(all(feature = "hydrate", target_arch = "wasm32"))]
    fn submit(self) {
        if self.busy.get_untracked() {
            return;
        }
        let local = self.local.get_untracked();
        let selection = self.selection().get_untracked();
        if selection.is_empty() {
            return;
        }
        let staged = self.staged.get_untracked();
        let sources = (!local && staged.is_none()).then(|| {
            self.browser_files.with_value(|files| {
                selection
                    .iter()
                    .filter_map(|entry| {
                        files
                            .iter()
                            .find(|(key, _)| *key == entry.id)
                            .map(|(_, file)| file.clone())
                    })
                    .collect::<Vec<_>>()
            })
        });
        if sources
            .as_ref()
            .is_some_and(|files| files.len() != selection.len())
        {
            self.message.set(Some(
                "Os arquivos da seleção precisam ser escolhidos novamente.".into(),
            ));
            return;
        }
        self.busy.set(true);
        self.message.set(None);
        if sources.is_some() {
            self.progress.set(Some((0, selection.len())));
        }
        leptos::task::spawn_local(async move {
            let result = if local {
                browser::queue_local(&selection).await
            } else {
                let uploaded = if let Some(batch) = staged {
                    Ok(batch)
                } else {
                    browser::stage(&selection, sources.unwrap_or_default(), |done, total| {
                        if !self.progress.is_disposed() {
                            self.progress.set(Some((done, total)));
                        }
                    })
                    .await
                };
                match uploaded {
                    Ok(batch) => {
                        if !self.staged.is_disposed() {
                            self.staged.set(Some(batch.clone()));
                        }
                        browser::submit(&batch.id).await.map(|()| batch)
                    }
                    Err(error) => Err(error),
                }
            };
            if self.busy.is_disposed() {
                return;
            }
            self.busy.set(false);
            self.progress.set(None);
            match result {
                Ok(batch) => {
                    self.staged.set(None);
                    self.current_batch.set(Some(batch.id));
                    self.message.set(Some(format!(
                        "Lote recebido. {} arquivo(s) na fila. Você já pode sair desta página.",
                        batch.count
                    )));
                    if local {
                        self.selected_local.set(Vec::new());
                    } else {
                        self.selected_uploads.set(Vec::new());
                        self.browser_files.set_value(Vec::new());
                    }
                    fetch_history(self.history, self.message, self.loading);
                }
                Err(error) if self.staged.with_untracked(Option::is_some) => {
                    self.message
                        .set(Some(format!("{error} Tente confirmar o mesmo lote.")));
                }
                Err(error) => self.message.set(Some(error)),
            }
        });
    }

    #[cfg(all(feature = "hydrate", target_arch = "wasm32"))]
    fn cancel(self) {
        let Some(batch) = self.staged.get_untracked() else {
            return;
        };
        if self.busy.get_untracked() {
            return;
        }
        self.busy.set(true);
        leptos::task::spawn_local(async move {
            let response = browser::cancel(&batch.id).await;
            if self.busy.is_disposed() {
                return;
            }
            self.busy.set(false);
            match response {
                Ok(()) => {
                    self.staged.set(None);
                    self.message.set(Some(
                        "Envio cancelado. Os arquivos permanecem na seleção.".into(),
                    ));
                }
                Err(error) => self.message.set(Some(error)),
            }
        });
    }
}

#[component]
pub(crate) fn ImportJobsPage() -> impl IntoView {
    view! { <ImportJobs show_form=true/> }
}

#[component]
pub(crate) fn ImportHistoryPage() -> impl IntoView {
    view! { <ImportJobs show_form=false/> }
}

#[component]
fn ImportJobs(show_form: bool) -> AnyView {
    let intake = Intake::new();

    browser_only! {
        use std::time::Duration;
        Effect::new(move |_| {
            fetch_history(intake.history, intake.message, intake.loading);
            if show_form {
                leptos::task::spawn_local(async move {
                    match browser::get("/files").await {
                        Ok(list) if !intake.files.is_disposed() => intake.files.set(list),
                        _ => {}
                    }
                });
            }
            if let Ok(timer) = set_interval_with_handle(
                move || fetch_history(intake.history, intake.message, intake.loading),
                Duration::from_secs(3),
            ) {
                on_cleanup(move || timer.clear());
            }
        });
    }

    view! {
        <section class="content">
            <h1>{if show_form {"Importar eventos eSocial"} else {"Histórico de importações"}}</h1>
            <Show when=move || intake.history.with(Option::is_none) && intake.message.with(Option::is_none)>
                <p role="status">"Carregando importações…"</p>
            </Show>
            {move || intake.history.with(|history| history.as_ref()
                .and_then(|data| data.issue.as_deref()).map(|issue| view! {
                    <p class="notice" role="status">{error_label(issue)}</p>
                }))}
            {show_form.then(|| view! {
                <p class="lead">"Envie arquivos ZIP ou XML em um único lote. Empregadores e competências são identificados no conteúdo."</p>
                <Show when=move || intake.history.with(|h|h.as_ref().is_none_or(|data|data.enabled))>
                    <ImportForm intake/>
                </Show>
            })}
            <p role="status">{move || intake.message.get()}</p>
            <Show when=move || !show_form || intake.current_batch.with(Option::is_some)>
                <JobHistory history=intake.history message=intake.message
                    visible_batch=Signal::derive(move || if show_form { intake.current_batch.get() } else { None })/>
            </Show>
        </section>
    }.into_any()
}

#[component]
fn ImportForm(intake: Intake) -> AnyView {
    view! {
        <form class="payroll-card" method="post" enctype="multipart/form-data" node_ref=intake.form
            on:submit=move |event| { event.prevent_default(); browser_only! { intake.submit(); }}>
            <ImportSource intake/>
            <Show when=move || !intake.selection().with(Vec::is_empty)>
                <ul class="file-review" aria-label="Arquivos selecionados">
                    <For each=move || intake.selection().get() key=|file| file.id.clone()
                        children=move |file| {
                            let id = file.id.clone();
                            let label = format!("Remover {}", file.name);
                            view! {
                                <li>
                                    <span class="file-review-name">{file.name}</span>
                                    <span class="file-review-size">{format_size(file.bytes)}</span>
                                    <button type="button" class="registry-secondary" disabled=move || intake.locked()
                                        aria-label=label on:click=move |_| intake.remove(&id)>"Remover"</button>
                                </li>
                            }
                        }
                    />
                </ul>
            </Show>
            <div class="payroll-actions">
                <button type="submit" class="primary"
                    disabled=move || intake.busy.get() || intake.selection().with(Vec::is_empty)
                        || intake.history.with(|h| h.as_ref().is_none_or(|data| !data.enabled))>
                    {move || if intake.staged.with(Option::is_some) { "Confirmar lote" } else { "Enviar lote" }}
                </button>
                <Show when=move || intake.staged.with(Option::is_some) && !intake.busy.get()>
                    <button type="button" class="registry-secondary"
                        on:click=move |_| { browser_only! { intake.cancel(); } }>"Cancelar envio"</button>
                </Show>
            </div>
            {move || intake.progress.get().map(|(done, total)| view! {
                <div class="batch-progress" role="status">
                    <progress aria-label="Arquivos enviados" max=total value=done></progress>
                    <span>{if done == total { "Confirmando o lote…".into() } else { format!("Enviando arquivo {} de {total}…", done+1) }}</span>
                </div>
            })}
            <Show when=move || intake.busy.get() && intake.progress.with(Option::is_none)>
                <p role="status">"Aguardando confirmação do servidor…"</p>
            </Show>
        </form>
    }.into_any()
}

#[component]
fn ImportSource(intake: Intake) -> AnyView {
    view! {
        <div class="payroll-fields">
            <Show when=move || intake.files.with(|f| f.enabled)>
            <label class="payroll-field">"Origem dos arquivos"
                <select disabled=move || intake.locked() on:change=move |event|intake.local.set(event_target_value(&event)=="server")>
                    <option value="browser">"Meu computador"</option>
                    <option value="server">"Pasta do servidor"</option>
                </select>
            </label>
            </Show>
            <Show when=move ||intake.local.get() fallback=move ||view!{
                <div class="file-drop" class:is-dragging=move || intake.dragging.get()
                    on:dragover=move |event| {
                        event.prevent_default();
                        intake.dragging.set(!intake.locked());
                    }
                    on:dragleave=move |_| intake.dragging.set(false)
                    on:drop=move |event| {
                        event.prevent_default();
                        intake.dragging.set(false);
                        browser_only! {
                            if let Some(files) = event.data_transfer().and_then(|data| data.files()) {
                                intake.add_files(files);
                            }
                        }
                    }>
                    <label class="payroll-field">"Arquivos ZIP ou XML"
                        <input type="file" name="file" accept=".zip,.xml" multiple
                            disabled=move || intake.locked()
                            on:change=move |_event| {
                                browser_only! {
                                    let input=event_target::<web_sys::HtmlInputElement>(&_event);
                                    if let Some(files) = input.files() { intake.add_files(files); }
                                    input.set_value("");
                                }
                            }/>
                    </label>
                    <span class="payroll-help">"Arraste arquivos para esta área ou use o seletor."</span>
                </div>
            }>
                <label class="payroll-field">"Arquivos da pasta"
                    <select name="local_file" multiple disabled=move || intake.locked()
                        on:change=move |_event| {
                            browser_only! {
                                let select = event_target::<web_sys::HtmlSelectElement>(&_event);
                                intake.read_local(&select);
                            }
                        }>
                        {move || intake.files.with(|list|list.files.iter().cloned().map(|file| {
                            let id = file.id.clone();
                            view! {<option value=file.id prop:selected=move ||
                                intake.selected_local.with(|selected| selected.iter().any(|entry| entry.id == id))
                            >{file.name}</option>}
                        }).collect_view())}
                    </select>
                </label>
            </Show>
        </div>
        <p class="payroll-help">{format!("Até {MAX_FILES} arquivos por lote.")}</p>
    }.into_any()
}

fn format_size(size: Option<u64>) -> String {
    let Some(bytes) = size else {
        return "Tamanho indisponível".into();
    };
    for (base, unit) in [(1 << 30, "GiB"), (1 << 20, "MiB"), (1 << 10, "KiB")] {
        if bytes >= base {
            let fraction = (bytes % base) * 10 / base;
            return format!("{},{fraction} {unit}", bytes / base);
        }
    }
    format!("{bytes} B")
}

#[derive(Clone)]
enum HistoryRow {
    Batch {
        id: String,
        active: usize,
        finished: usize,
        failed: usize,
    },
    Job(ImportSummary),
}

impl HistoryRow {
    fn key(&self) -> String {
        match self {
            Self::Batch {
                id,
                active,
                finished,
                failed,
            } => format!("lote:{id}:{active}:{finished}:{failed}"),
            Self::Job(job) => format!(
                "arquivo:{}:{}:{}:{}:{:?}:{}:{}",
                job.id,
                job.state,
                job.xml_documents,
                job.attempts,
                job.error_code,
                job.retained,
                job.entries
            ),
        }
    }
}

fn history_rows(jobs: &[ImportSummary], visible_batch: Option<&str>) -> Vec<HistoryRow> {
    let mut rows = Vec::new();
    let mut batch_indexes = std::collections::HashMap::new();
    let mut groups = Vec::<Vec<HistoryRow>>::new();

    for job in jobs {
        if visible_batch.is_some_and(|batch| job.batch_id.as_deref() != Some(batch)) {
            continue;
        }
        let Some(batch_id) = job.batch_id.as_deref() else {
            groups.push(vec![HistoryRow::Job(job.clone())]);
            continue;
        };
        let index = *batch_indexes.entry(batch_id).or_insert_with(|| {
            groups.push(vec![HistoryRow::Batch {
                id: batch_id.to_owned(),
                active: 0,
                finished: 0,
                failed: 0,
            }]);
            groups.len() - 1
        });
        let group = &mut groups[index];
        if let HistoryRow::Batch {
            active,
            finished,
            failed,
            ..
        } = &mut group[0]
        {
            match job.state.as_str() {
                "completed" => *finished += 1,
                "failed" => *failed += 1,
                _ => *active += 1,
            }
        }
        group.push(HistoryRow::Job(job.clone()));
    }
    for group in groups {
        rows.extend(group);
    }
    rows
}

#[component]
fn JobHistory(
    history: RwSignal<Option<History>>,
    message: RwSignal<Option<String>>,
    visible_batch: Signal<Option<String>>,
) -> AnyView {
    let rows = Signal::derive(move || {
        history.with(|loaded| {
            loaded.as_ref().map_or_else(Vec::new, |loaded| {
                history_rows(&loaded.jobs, visible_batch.get().as_deref())
            })
        })
    });
    view! {
        <section class="payroll-result">
            <h2>{move || if visible_batch.with(Option::is_some) { "Acompanhamento do lote" } else { "Processamentos" }}</h2>
            <Show when=move ||history.with(Option::is_some) && rows.with(Vec::is_empty)>
                <p>{move || if visible_batch.with(Option::is_some) { "Aguardando a atualização deste lote…" } else { "Nenhuma importação registrada." }}</p>
            </Show>
            <Show when=move || !rows.with(Vec::is_empty)>
                <div class="payroll-table-wrap" tabindex="0" role="region" aria-label="Processamentos">
                    <table class="payroll-table">
                        <thead><tr><th scope="col">"Arquivos"</th><th scope="col">"Situação"</th>
                            <th scope="col">"ZIP internos"</th><th scope="col">"Entradas"</th><th scope="col">"XML lidos"</th><th scope="col">"S-1200"</th><th scope="col">"Tentativas"</th>
                            <th scope="col">"Resultado"</th></tr></thead>
                        <tbody><For
                            each=move || rows.get()
                            key=HistoryRow::key
                            children=move |row| match row {
                                HistoryRow::Batch { id, active, finished, failed } => {
                                    let label = id.get(..8).unwrap_or(&id).to_owned();
                                    view! {
                                        <tr class="batch-heading"><th colspan="8">
                                            <strong>{format!("Lote {label}")}</strong>
                                            {format!(" · {active} em andamento · {finished} concluído(s) · {failed} falha(s)")}
                                        </th></tr>
                                    }.into_any()
                                }
                                HistoryRow::Job(job) => view!{<JobRow job message/>}.into_any(),
                            }
                        /></tbody>
                    </table>
                </div>
            </Show>
        </section>
    }.into_any()
}

fn outcome(job: &ImportSummary) -> &'static str {
    match job.state.as_str() {
        "receiving" => "Recebendo arquivo",
        "queued" => "Na fila",
        "running" => "Processando",
        "failed" if job.error_code.as_deref() == Some("batch_cancelled") => "Cancelado",
        "failed" => "Falhou · sem publicação",
        "completed" if job.cadastral_only => match job.cadastral.as_ref() {
            Some(summary) if summary.pending > 0 => "Cadastro recuperado com pendências",
            Some(summary) if summary.found > 0 => "Recuperação cadastral concluída",
            _ => "Nenhum evento cadastral encontrado",
        },
        "completed" => match job.publication.as_ref() {
            None => "Conclusão anterior · verificar resultado",
            Some(p) if p.consultable_items > 0 && (p.pending + p.rejected + p.unrecognized) > 0 => {
                "Publicada com pendências"
            }
            Some(p) if p.consultable_items > 0 => "Publicada para consulta",
            Some(p) if p.effective_items > 0 => "Remuneração efetiva sem vínculo com a consulta",
            Some(p) if p.pending > 0 => "Aguardando resolução",
            Some(p) if p.persisted_events + p.rejected > 0 => "Concluída sem remuneração efetiva",
            Some(p) if p.unrecognized > 0 => "Eventos registrados com arquivos não reconhecidos",
            Some(_) => "Eventos registrados · sem remuneração nesta importação",
        },
        _ => "Situação indisponível",
    }
}

#[component]
#[cfg_attr(
    not(all(feature = "hydrate", target_arch = "wasm32")),
    allow(unused_variables)
)]
fn JobRow(job: ImportSummary, message: RwSignal<Option<String>>) -> AnyView {
    let report = RwSignal::new(None::<Publication>);
    let state = outcome(&job);
    let recover_id = job.id.clone();
    let cadastral_id = job.id.clone();
    let absence_id = job.id.clone();
    let session = expect_context::<Signal<crate::app_shell::ShellSession>>();
    let maintenance = move || session.with(|shell| shell.allows(crate::app_shell::Screen::Import));
    let retry_id = job.id.clone();
    let details_id = job.id.clone();
    let completed = job.state == "completed";
    let finished = completed || job.state == "failed";
    let source = if job.absence_backfill {
        "Recuperação de afastamentos"
    } else if job.cadastral_only {
        "Recuperação cadastral"
    } else if job.reprocess_of.is_some() {
        "Reprocessamento"
    } else if job.source == "local" {
        "Pasta do servidor"
    } else {
        "Envio pelo navegador"
    };
    let new = job.new_event_documents;
    let filename = job.file_name.clone().unwrap_or_else(|| source.to_owned());
    let size = job
        .source_bytes
        .and_then(|bytes| u64::try_from(bytes).ok())
        .map(|bytes| format_size(Some(bytes)));
    let status = match &job.publication {
        _ if completed
            && job
                .cadastral
                .as_ref()
                .is_some_and(|summary| summary.pending > 0) =>
        {
            "warning".into()
        }
        Some(result) if result.pending > 0 || result.rejected > 0 || result.unrecognized > 0 => {
            "warning".to_owned()
        }
        _ => job.state.clone(),
    };
    let row_id = format!("importacao-{}", job.id);
    let parent = job
        .reprocess_of
        .as_ref()
        .map(|id| format!("#importacao-{id}"));
    view!{
        <tr id=row_id>
            <th scope="row">{filename}<small class="payroll-partial">{display_time(&job.created_at)} {size}</small>
                {parent.map(|link| view! { <a href=link>"Origem"</a> })}
            </th>
            <td><span class="status-pill" data-status=status>{state}</span></td><td>{job.nested_archives}</td><td>{job.entries}</td><td>{job.xml_documents}</td><td>{job.remuneration_events}</td>
            <td>{format!("{} de {}",job.attempts,job.max_attempts)}</td>
            <td class="ingest-outcome">
                {job.error_code.as_deref().map(error_label)}
                {job.next_attempt.as_deref().map(|time|view!{<small class="payroll-partial">{format!("Nova tentativa a partir de {}",display_time(time))}</small>})}
                {job.cadastral.as_ref().filter(|summary|job.cadastral_only || summary.found>0)
                    .map(|summary|view!{<p class="payroll-help">
                        {format!("Cadastro eSocial · {} eventos encontrados · {} novos · {} efetivos · {} a revisar",
                            summary.found,summary.new,summary.effective,summary.pending)}
                    </p>})}
                {job.cadastral.as_ref().is_some_and(|summary| summary.pending > 0).then(|| view! {
                    <a href="/esocial/pendencias">"Revisar pendências cadastrais"</a>
                })}
                {(completed && !job.cadastral_only).then(|| view! {
                    <details on:toggle=move |_| {
                        browser_only! {
                            if report.with_untracked(Option::is_none) {
                                let id=details_id.clone();
                                leptos::task::spawn_local(async move {
                                    let response = browser::get(&format!("/{id}/publication")).await;
                                    if report.is_disposed() { return; }
                                    match response {
                                        Ok(result) => report.set(Some(result)),
                                        Err(error) => message.set(Some(error)),
                                    }
                                });
                            }
                        }
                    }>
                        <summary>"Ver resultado"</summary>
                        {move || report.get().map(|publication|view!{<PublicationDetails publication new legacy=job.publication.is_none()/>})}
                    </details>
                })}
                {(maintenance() && job.retained && !job.cadastral_only).then(|| view! {
                    <button type="button" class="registry-secondary" on:click=move |_| {
                        browser_only! { run_action(&recover_id,"reprocess",message); }
                    }>"Reprocessar importação"</button>
                })}
                {(maintenance() && job.retained && !job.cadastral_only).then(||view!{
                    <button type="button" class="registry-secondary" on:click=move |_| {
                        browser_only! { run_action(&cadastral_id,"cadastral-backfill",message); }
                    }>"Recuperar cadastro do eSocial"</button>
                })}
                {(maintenance() && job.retained && !job.cadastral_only).then(||view!{
                    <button type="button" class="registry-secondary" on:click=move |_| {
                        browser_only! { run_action(&absence_id,"absence-backfill",message); }
                    }>"Recuperar afastamentos"</button>
                })}
                {(maintenance() && job.can_retry && !job.retained && job.source_bytes.is_none()).then(||view!{
                    <button type="button" class="registry-secondary" on:click=move |_| {
                        browser_only! { run_action(&retry_id,"retry",message); }
                    }>"Tentar novamente"</button>
                })}
                {(finished && !job.retained).then_some("Cópia gerenciada indisponível. Envie o original para reprocessar.")}
            </td>
        </tr>
    }.into_any()
}

#[component]
fn PublicationDetails(publication: Publication, new: i64, legacy: bool) -> impl IntoView {
    let consultable = publication.consultable_items > 0;
    let company_ids: std::collections::BTreeSet<_> = publication
        .employers
        .iter()
        .filter_map(|employer| employer.company_id)
        .collect();
    let consultation = if company_ids.len() == 1 {
        format!(
            "/esocial/horas-extras/consulta?empresa={}",
            company_ids.first().unwrap()
        )
    } else {
        "/esocial/horas-extras/consulta".into()
    };
    view! {
        <dl>
            <dt>"Empregadores identificados"</dt>
            <dd>{publication.employers.iter().map(employer_label).collect::<Vec<_>>().join(", ")}</dd>
            <dt>"Competências mensais encontradas"</dt><dd>{publication.competences.join(", ")}</dd>
            <dt>"Eventos por tipo"</dt><dd>{publication.event_types.iter().map(|(name,count)|format!("{name}: {count}")).collect::<Vec<_>>().join(" · ")}</dd>
            <dt>"Trabalhadores identificados"</dt><dd>{publication.workers}</dd>
            <dt>"Novos documentos de evento"</dt><dd>{new}</dd>
            <dt>"Documentos idênticos já conhecidos ou repetidos"</dt><dd>{publication.duplicates}</dd>
            <dt>"Variantes duplicadas por identidade de evento"</dt><dd>{publication.semantic_duplicates}</dd>
            <dt>"Retificações / exclusões reconciliadas nesta origem"</dt><dd>{format!("{} / {}",publication.retifications,publication.exclusions)}</dd>
            <dt>"Eventos / itens de remuneração persistidos"</dt><dd>{format!("{} / {}",publication.persisted_events,publication.persisted_items)}</dd>
            <dt>"Eventos / itens de remuneração efetivos"</dt><dd>{format!("{} / {}",publication.effective_events,publication.effective_items)}</dd>
            <dt>"Itens mensais disponíveis para consulta"</dt><dd>{publication.consultable_items}</dd>
            <dt>"Eventos com pendências"</dt><dd>{publication.pending}</dd>
            <dt>"Eventos rejeitados / XML não reconhecidos"</dt><dd>{format!("{} / {}",publication.rejected,publication.unrecognized)}</dd>
        </dl>
        {legacy.then_some("Resultado reconstruído a partir dos registros atuais.")}
        {consultable.then(|| view!{
            <A href=consultation>"Consultar remuneração publicada"</A>
        })}
    }
}

fn employer_label(employer: &EmployerSummary) -> String {
    let number = match employer.kind.as_str() {
        "1" if employer.number.len() == 8 => {
            format_number(IdentifierKind::CnpjRoot, &employer.number)
        }
        "1" => format_number(IdentifierKind::Cnpj, &employer.number),
        "2" => format!(
            "CPF com final {}",
            employer.number.chars().skip(7).collect::<String>()
        ),
        _ => "Inscrição desconhecida".into(),
    };
    match &employer.name {
        Some(name) => format!("{name} · {number}"),
        None => format!("{number} · Empresa a vincular"),
    }
}

fn display_time(value: &str) -> String {
    if let Some((date, time)) = value.split_once('T') {
        if let (Some((year, rest)), Some(clock)) = (date.split_once('-'), time.get(..5)) {
            if let Some((month, day)) = rest.split_once('-') {
                return format!("{day}/{month}/{year} {clock}");
            }
        }
    }
    value.into()
}

pub(crate) fn error_label(code: &str) -> &'static str {
    match code {
        "source_limit" => "O arquivo excede o limite de tamanho ou está vazio.",
        "archive_limit" => "A estrutura ou expansão do ZIP excede os limites.",
        "source_changed" => "O tamanho ou conteúdo do arquivo mudou durante o envio ou a leitura.",
        "source_unavailable" => "O arquivo de origem está indisponível.",
        "source_not_retained" => {
            "A cópia gerenciada está indisponível. Envie o original para reprocessar."
        }
        "invalid_archive" => "O formato do arquivo ou do ZIP é inválido.",
        "invalid_xml" => "O arquivo contém XML inválido ou nenhum evento do eSocial.",
        "invalid_request" => "Selecione arquivos ZIP ou XML.",
        "storage_quota" => "A cota de armazenamento foi atingida.",
        "storage_unavailable" => "O armazenamento de importações está indisponível. Avise o suporte antes de enviar arquivos.",
        "storage_or_read_error" => "Não foi possível ler ou gravar o arquivo. Tente novamente ou avise o suporte.",
        "processor_unavailable" => "O processador de importações está offline. Os lotes continuam na fila até ele voltar. Peça à administração para verificar a saúde do sistema.",
        "busy" => "Há envios em andamento. Tente novamente em instantes.",
        "upload_timeout" | "upload_interrupted" => "O envio foi interrompido.",
        "interrupted" => "O processamento foi interrompido.",
        "write_conflict" => "Outro processamento bloqueou a alteração. Revise os dados e tente novamente.",
        "write_unconfirmed" => "Não foi possível confirmar a alteração. Confira o histórico antes de tentar novamente.",
        "database_unavailable" => {
            "Não foi possível acessar os dados. Tente novamente ou avise o suporte."
        }
        "cannot_retry" => "Este processamento não pode ser reenfileirado.",
        "cadastral_reconciliation_limit" => "O conjunto cadastral excede o limite de reconciliação.",
        "cannot_reprocess" => "Já existe um reprocessamento em andamento para esta origem.",
        "publication_unavailable" => "O resultado estará disponível após a conclusão.",
        "waiting_authorization" => "Aguardando revisão e autorização da origem.",
        "batch_unavailable" => "O lote não está mais disponível para alterações.",
        "batch_incomplete" => "O lote ainda não está pronto para ser confirmado.",
        "batch_cancelled" => "O envio deste lote foi cancelado.",
        _ => "Não foi possível concluir a operação.",
    }
}

#[cfg(all(feature = "hydrate", target_arch = "wasm32"))]
fn run_action(id: &str, action: &'static str, message: RwSignal<Option<String>>) {
    let path = format!("/{id}/{action}");
    leptos::task::spawn_local(async move {
        let result = browser::action(&path).await;
        if !message.is_disposed() {
            message.set(Some(
                result
                    .err()
                    .unwrap_or_else(|| "Processamento agendado.".into()),
            ));
        }
    });
}

#[cfg(all(feature = "hydrate", target_arch = "wasm32"))]
fn fetch_history(
    history: RwSignal<Option<History>>,
    message: RwSignal<Option<String>>,
    loading: RwSignal<bool>,
) {
    if loading.is_disposed() || loading.get_untracked() {
        return;
    }
    loading.set(true);
    leptos::task::spawn_local(async move {
        let result = browser::get("").await;
        if loading.is_disposed() {
            return;
        }
        loading.set(false);
        match result {
            Ok(data) => history.set(Some(data)),
            Err(error) if history.with_untracked(Option::is_none) => message.set(Some(error)),
            Err(_) => {}
        }
    });
}

#[cfg(all(feature = "hydrate", target_arch = "wasm32"))]
mod browser {
    use super::error_label;
    use super::{SelectedFile, StagedBatch};
    use gloo_net::http::{Request, RequestBuilder, Response};
    use serde::{de::DeserializeOwned, Deserialize};

    const ROOT: &str = "/api/esocial/import-jobs";
    const OFFLINE: &str = "Não foi possível comunicar com o servidor.";
    #[derive(Deserialize)]
    struct Problem {
        code: String,
    }

    fn guard(request: RequestBuilder) -> RequestBuilder {
        crate::csrf_header(request.header("x-esocial-request", "1"))
    }

    async fn check(response: Response) -> Result<Response, String> {
        if response.ok() {
            Ok(response)
        } else {
            Err(response
                .json::<Problem>()
                .await
                .map(|problem| error_label(&problem.code).into())
                .unwrap_or_else(|_| OFFLINE.into()))
        }
    }

    pub async fn get<T: DeserializeOwned>(path: &str) -> Result<T, String> {
        let response = guard(Request::get(&format!("{ROOT}{path}")))
            .send()
            .await
            .map_err(|_| OFFLINE.to_owned())?;
        check(response)
            .await?
            .json()
            .await
            .map_err(|_| OFFLINE.into())
    }

    #[derive(Deserialize)]
    struct Batch {
        id: String,
        jobs: Vec<String>,
    }

    #[derive(serde::Serialize)]
    struct BrowserSource<'a> {
        name: &'a str,
        bytes: u64,
    }

    #[derive(serde::Serialize)]
    struct BrowserSelection<'a> {
        files: Vec<BrowserSource<'a>>,
    }

    async fn batch<T: serde::Serialize>(path: &str, payload: &T) -> Result<Batch, String> {
        let response = guard(Request::post(&format!("{ROOT}/batches{path}")))
            .json(payload)
            .map_err(|_| OFFLINE.to_owned())?
            .send()
            .await
            .map_err(|_| OFFLINE.to_owned())?;
        check(response)
            .await?
            .json()
            .await
            .map_err(|_| OFFLINE.into())
    }

    pub async fn queue_local(selection: &[SelectedFile]) -> Result<StagedBatch, String> {
        let ids: Vec<_> = selection.iter().map(|file| file.id.as_str()).collect();
        let batch = batch("/local", &std::collections::BTreeMap::from([("ids", ids)])).await?;
        Ok(StagedBatch {
            id: batch.id,
            count: batch.jobs.len(),
        })
    }

    pub async fn stage(
        selection: &[SelectedFile],
        files: Vec<web_sys::File>,
        progress: impl Fn(usize, usize),
    ) -> Result<StagedBatch, String> {
        let details = BrowserSelection {
            files: selection
                .iter()
                .map(|file| BrowserSource {
                    name: &file.name,
                    bytes: file.bytes.unwrap_or(0),
                })
                .collect(),
        };
        let batch = batch("", &details).await?;
        let total = files.len();
        if batch.jobs.len() != total {
            let _ = cancel(&batch.id).await;
            return Err("O servidor não reservou a seleção completa.".into());
        }
        for (index, (file, id)) in files.into_iter().zip(batch.jobs).enumerate() {
            if let Err(error) = upload(&file, &id).await {
                let _ = cancel(&batch.id).await;
                return Err(format!("Arquivo {}: {error}", index + 1));
            }
            progress(index + 1, total);
        }
        Ok(StagedBatch {
            id: batch.id,
            count: total,
        })
    }

    async fn upload(file: &web_sys::File, id: &str) -> Result<(), String> {
        let data = web_sys::FormData::new().map_err(|_| OFFLINE.to_owned())?;
        data.append_with_blob_and_filename("file", file, "source")
            .map_err(|_| OFFLINE.to_owned())?;
        let result = guard(Request::post(&format!("{ROOT}/upload")))
            .header("x-esocial-upload-id", id)
            .body(data)
            .map_err(|_| OFFLINE.to_owned())?
            .send()
            .await
            .map_err(|_| OFFLINE.to_owned())?;
        check(result).await?;
        Ok(())
    }

    pub async fn submit(id: &str) -> Result<(), String> {
        action(&format!("/batches/{id}/submit")).await
    }

    pub async fn cancel(id: &str) -> Result<(), String> {
        action(&format!("/batches/{id}/cancel")).await
    }

    pub async fn action(path: &str) -> Result<(), String> {
        check(
            guard(Request::post(&format!("{ROOT}{path}")))
                .send()
                .await
                .map_err(|_| OFFLINE.to_owned())?,
        )
        .await?;
        Ok(())
    }
}
