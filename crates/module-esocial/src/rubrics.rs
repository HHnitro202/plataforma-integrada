//! Shared catalog and employer-assignment contracts.
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Definition {
    pub id: Option<i64>,
    pub revision: Option<i32>,
    pub code: String,
    pub table: String,
    pub description: String,
    pub nature: Option<String>,
    pub kind: Option<String>,
    pub first: String,
    pub last: Option<String>,
    pub active: bool,
    pub provenance: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Switches {
    pub include_value: bool,
    pub count_hours: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Catalog {
    pub id: i64,
    pub name: String,
    pub source: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Profile {
    pub id: i64,
    pub name: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Options {
    pub catalogs: Vec<Catalog>,
    pub profiles: Vec<Profile>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Assignment {
    pub company_id: i64,
    pub catalog_id: i64,
    pub profile_id: i64,
    pub first: String,
    pub last: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Exception {
    pub company_id: i64,
    pub definition: Definition,
    pub switches: Option<Switches>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalogRow {
    pub definition: Definition,
    pub switches: Option<Switches>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct PreviewRow {
    pub row: usize,
    pub definition: Definition,
    pub switches: Option<Switches>,
    pub issues: Vec<String>,
    pub unchanged: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Observation {
    pub code: String,
    pub table: String,
    pub description: Option<String>,
    pub nature: Option<String>,
    pub kind: Option<String>,
    pub first: Option<String>,
    pub last: Option<String>,
    pub source: String,
    pub hash: String,
    pub conflict: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Preview {
    pub id: String,
    pub revision: u64,
    pub rows: Vec<PreviewRow>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct CompanyRules {
    pub assignments: Vec<Assignment>,
    pub exceptions: Vec<Exception>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct CatalogLinks {
    pub assignments: Vec<Assignment>,
    pub profile_ids: Vec<i64>,
}
