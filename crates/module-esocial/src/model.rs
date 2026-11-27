use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

pub use rust_decimal::{Decimal, RoundingStrategy};

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct ProcessingRequest {
    pub competence: String,
    pub matricula: String,
    pub additional_rate: Decimal,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct PayrollPreview {
    pub competence: String,
    pub matricula: String,
    pub rubrics: Vec<RubricBreakdown>,
    pub totals: Totals,
    pub warnings: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct RubricBreakdown {
    pub code: String,
    pub description: String,
    pub raw_quantity: Option<Decimal>,
    pub raw_value: Decimal,
    pub include_value: bool,
    pub count_hours: bool,
    pub missing_quantity: bool,
    pub considered_hours: Decimal,
    pub considered_value: Decimal,
    pub tables: Vec<RubricTable>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct RubricTable {
    pub table: String,
    pub natures: BTreeSet<String>,
    pub factors: BTreeSet<Decimal>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct Totals {
    pub hours: Decimal,
    pub value: Decimal,
    pub additional_rate: Decimal,
    pub additional_value: Decimal,
    pub value_with_additional: Decimal,
    pub value_with_additional_display: String,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    InvalidArchive,
    InvalidXml,
    UnsupportedFormat,
    MissingCompetence,
    InvalidCompetence,
    MissingEmployee,
    AmbiguousSelection,
    ConflictingEvents,
    UnsupportedRetification,
    RelevantExclusion,
    InvalidRemuneration,
    InvalidRate,
    ArchiveLimit,
    UploadLimit,
    InvalidRequest,
    LocalDisabled,
    LocalUnavailable,
    LocalFileUnavailable,
    Busy,
    Timeout,
    RequestOrigin,
    Internal,
}
