//! Transport-independent overtime consultation contract.
use crate::model::Decimal;
use serde::{Deserialize, Serialize};

#[cfg(feature = "processing")]
mod calculate;
#[cfg(feature = "processing")]
pub use calculate::*;

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum GroupBy {
    #[default]
    Person,
    Relationship,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CoverageFilter {
    #[default]
    WithRemuneration,
    All,
    WithoutRemuneration,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum OvertimeFilter {
    #[default]
    All,
    WithOvertime,
    Zero,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Sort {
    #[default]
    Name,
    Value,
    Hours,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AverageMethod {
    #[default]
    Elapsed,
    Inclusive,
}

impl AverageMethod {
    pub fn label(self) -> &'static str {
        match self {
            Self::Elapsed => "Meses decorridos",
            Self::Inclusive => "Meses do calendário, inclusive",
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub struct WorkerKey {
    pub cpf: String,
    pub contract: Option<ContractKey>,
}

#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ContractKey {
    Registered(i64),
    Unregistered(Option<String>),
    SourceGroup(String),
}

#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub struct RubricKey {
    pub code: String,
    pub table: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Inclusion {
    pub rubric: RubricKey,
    pub include_value: Option<bool>,
    pub count_hours: Option<bool>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct Query {
    pub company_id: i64,
    pub first: String,
    pub last: String,
    pub name: String,
    pub cpf: String,
    pub matricula: String,
    pub status: Option<crate::registry::Status>,
    pub group: GroupBy,
    pub coverage: CoverageFilter,
    pub overtime: OvertimeFilter,
    pub sort: Sort,
    pub reference_profile: bool,
    pub catalog_id: Option<i64>,
    pub profile_id: Option<i64>,
    pub average_method: AverageMethod,
    /// An exact fraction. An omitted rate disables the additional amount.
    pub rate: Option<Decimal>,
    pub overrides: Vec<Inclusion>,
    pub page: usize,
    pub worker: Option<WorkerKey>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct CompanyOption {
    pub id: i64,
    pub name: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Employment {
    pub id: i64,
    pub matricula: Option<String>,
    pub admission: Option<String>,
    pub termination: Option<String>,
    pub status: crate::registry::Status,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
pub struct Figures {
    pub value: Decimal,
    pub hours: Decimal,
    /// Some selected items have absent quantity. Hours reflect known quantities.
    pub incomplete_hours: bool,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct MonthlyAverage {
    pub value: Decimal,
    pub hours: Decimal,
    pub provisional: bool,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct AppliedCatalog {
    pub catalog_id: i64,
    pub catalog: String,
    pub source: String,
    pub profile_id: Option<i64>,
    pub profile: Option<String>,
    pub first: String,
    pub last: String,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct Month {
    pub period: String,
    /// None denotes no effective source for this month.
    pub figures: Option<Figures>,
    pub pending: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Rubric {
    pub key: RubricKey,
    pub description: String,
    pub include_value: bool,
    pub count_hours: bool,
    pub mixed: bool,
    pub unclassified: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Percentage {
    pub base: Decimal,
    pub additional: Decimal,
    pub final_amount: Decimal,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Worker {
    pub key: WorkerKey,
    pub name: Option<String>,
    pub matriculas: Vec<String>,
    pub employments: Vec<Employment>,
    pub months: Vec<Month>,
    pub rubrics: std::collections::BTreeMap<usize, Figures>,
    pub totals: Option<Figures>,
    pub average: Option<MonthlyAverage>,
    pub rubric_averages: std::collections::BTreeMap<usize, MonthlyAverage>,
    pub percentage: Option<Percentage>,
    pub unresolved_identity: bool,
    pub pending: bool,
    pub unclassified: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct DetailLine {
    pub period: String,
    pub rubric: RubricKey,
    pub description: String,
    pub raw_quantity: Option<Decimal>,
    pub raw_value: Decimal,
    pub missing_quantity: bool,
    pub include_value: bool,
    pub count_hours: bool,
    pub unclassified: bool,
    pub figures: Figures,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Source {
    pub event_id: Option<String>,
    pub receipt: Option<String>,
    pub period: String,
    pub import_id: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Detail {
    pub worker: Worker,
    pub lines: Vec<DetailLine>,
    pub sources: Vec<Source>,
    pub more_sources: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Report {
    pub company: CompanyOption,
    pub periods: Vec<String>,
    pub workers: Vec<Worker>,
    pub columns: Vec<Rubric>,
    pub monthly_totals: Vec<Month>,
    pub rubric_totals: std::collections::BTreeMap<usize, Figures>,
    pub totals: Option<Figures>,
    pub average_method: AverageMethod,
    pub monthly_divisor: u32,
    pub average: Option<MonthlyAverage>,
    pub rubric_averages: std::collections::BTreeMap<usize, MonthlyAverage>,
    pub catalogs: Vec<AppliedCatalog>,
    pub unclassified: bool,
    pub percentage: Option<Percentage>,
    pub worker_count: usize,
    pub page: usize,
    pub page_count: usize,
    pub workers_with_remuneration: usize,
    pub workers_with_value: usize,
    pub pending_company: bool,
    pub detail: Option<Detail>,
}
