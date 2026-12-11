use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct ImportSummary {
    pub id: String,
    pub source: String,
    pub state: String,
    pub source_bytes: Option<i64>,
    pub created_at: String,
    pub finished_at: Option<String>,
    pub next_attempt: Option<String>,
    pub attempts: i32,
    pub max_attempts: i32,
    pub error_code: Option<String>,
    pub entries: i64,
    pub xml_documents: i64,
    pub nested_archives: i64,
    pub remuneration_events: i64,
    pub new_event_documents: i64,
    pub expanded_bytes: i64,
    pub worker_ms: i64,
    pub db_ms: i64,
    pub can_retry: bool,
    pub reprocess_of: Option<String>,
    pub batch_id: Option<String>,
    pub file_name: Option<String>,
    pub retained: bool,
    pub publication: Option<Publication>,
    #[serde(default)]
    pub cadastral_only: bool,
    #[serde(default)]
    pub absence_backfill: bool,
    #[serde(default)]
    pub cadastral: Option<CadastralSummary>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct CadastralSummary {
    pub found: usize,
    pub new: u64,
    pub effective: usize,
    pub pending: usize,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct Publication {
    pub employers: Vec<EmployerSummary>,
    pub event_types: std::collections::BTreeMap<String, i64>,
    pub competences: Vec<String>,
    pub workers: i64,
    pub duplicates: i64,
    pub semantic_duplicates: i64,
    pub retifications: i64,
    pub exclusions: i64,
    pub persisted_events: i64,
    pub persisted_items: i64,
    pub effective_events: i64,
    pub effective_items: i64,
    pub consultable_items: i64,
    pub pending: i64,
    pub rejected: i64,
    pub unrecognized: i64,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct EmployerSummary {
    pub kind: String,
    pub number: String,
    pub company_id: Option<i64>,
    pub name: Option<String>,
}
