use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct Registration {
    pub kind: String,
    pub number: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Company {
    pub id: i64,
    pub legal_name: String,
    pub employer: Option<Registration>,
    pub establishments: Vec<Establishment>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Establishment {
    pub registration: Registration,
    pub label: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize, Default)]
pub struct CompanyEdit {
    pub id: Option<i64>,
    pub legal_name: String,
    pub employer: Option<Registration>,
    pub establishment: Option<Establishment>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Person {
    pub id: i64,
    pub cpf: String,
    pub name: Option<String>,
    pub birth_date: Option<String>,
}
