//! Wire contract for the browser. Financial figures are ready to display.
use module_esocial::consultation::{
    AppliedCatalog, AppliedMonth, ClassificationIssue, CompanyOption, Employment, Query, Rubric,
    RubricKey, Source, WorkerKey,
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub(crate) struct ConsultationInput {
    #[serde(flatten)]
    pub query: Query,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub percentage_input: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(crate) struct ReportView {
    pub company: CompanyOption,
    pub periods: Vec<String>,
    pub workers: Vec<WorkerView>,
    pub columns: Vec<Rubric>,
    pub monthly_totals: Vec<MonthView>,
    pub rubrics: Vec<RubricView>,
    pub totals: FiguresView,
    pub average: FiguresView,
    pub monthly_divisor: u32,
    pub divisor_label: String,
    pub percentage: PercentageView,
    pub has_percentage: bool,
    pub catalogs: Vec<AppliedCatalog>,
    #[serde(default)]
    pub configuracao_aplicada: Vec<AppliedMonth>,
    pub applied_filters: String,
    pub period_summary: String,
    pub missing_periods: Vec<String>,
    pub status_restricted: bool,
    pub unclassified: bool,
    pub classification_issues: Vec<ClassificationIssue>,
    pub average_warning: Option<String>,
    pub pending_company: bool,
    pub page: usize,
    pub page_count: usize,
    pub worker_count: usize,
    pub workers_with_remuneration: usize,
    pub detail: Option<DetailView>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(crate) struct FiguresView {
    pub value: String,
    pub hours: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(crate) struct PercentageView {
    pub base: String,
    pub additional: String,
    pub final_amount: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(crate) struct MonthView {
    pub figures: FiguresView,
    pub pending: bool,
    pub coverage: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(crate) struct RubricView {
    pub figures: String,
    pub average: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(crate) struct WorkerView {
    pub key: WorkerKey,
    pub name: String,
    pub matriculas: Vec<String>,
    pub months: Vec<MonthView>,
    pub coverage: String,
    pub totals: FiguresView,
    pub rubrics: Vec<RubricView>,
    pub average: FiguresView,
    pub percentage: PercentageView,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(crate) struct DetailView {
    pub worker: WorkerView,
    pub employments: Vec<Employment>,
    pub months: Vec<ProfileMonthView>,
    pub sources: Vec<Source>,
    pub more_sources: bool,
    pub original_items: Vec<OriginalItemView>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(crate) struct ProfileMonthView {
    pub period: String,
    pub coverage: String,
    pub figures: FiguresView,
    pub rubrics: Vec<ProfileLineView>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(crate) struct ProfileLineView {
    pub rubric: RubricKey,
    pub description: String,
    pub include_value: bool,
    pub count_hours: bool,
    pub coverage: String,
    pub figures: FiguresView,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(crate) struct OriginalItemView {
    pub period: String,
    #[serde(default)]
    pub competence: Option<String>,
    pub rubric: RubricKey,
    pub matricula: Option<String>,
    pub quantity: String,
    pub amount: String,
    pub factor: String,
    pub natures: Vec<String>,
}
