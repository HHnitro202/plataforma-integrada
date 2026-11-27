use platform_core::registry::{Company, Person, Registration};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

macro_rules! fields {
    ($($field:ident => $header:literal),* $(,)?) => {
        #[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
        #[serde(rename_all = "snake_case")]
        pub enum Field { $($field),* }
        impl Field {
            pub const ALL: &[Self] = &[$(Self::$field),*];
            pub fn label(self) -> &'static str {
                match self { $(Self::$field => $header),* }
            }
            pub fn key(self) -> &'static str {
                match self { $(Self::$field => stringify!($field)),* }
            }
        }
    };
}

fields! {
    EmployerKind => "Tipo de Inscrição do Empregador",
    EmployerNumber => "Número de Inscrição do Empregador",
    Name => "Nome do Trabalhador",
    Cpf => "CPF do Trabalhador",
    Matricula => "Matrícula",
    Admission => "Data de Admissão",
    Termination => "Data de Desligamento",
    TerminationReason => "Código do Desligamento",
    Reinstatement => "Data do Efetivo Retorno da Reintegração",
    Category => "Código da Categoria",
    Job => "Cargo",
    Occupation => "CBO do Cargo",
    EstablishmentKind => "Tipo de Inscrição do Estabelecimento",
    EstablishmentNumber => "Número de Inscrição do Estabelecimento",
    WeeklyHours => "Quantidade média de horas semanais",
    Salary => "Salário Base",
    PaymentCode => "Código da Unidade de Pagamento",
    PaymentUnit => "Unidade de Pagamento",
    ContractDate => "Data da Última Alteração Contratual",
    EffectiveDate => "Data dos Efeitos Remuneratorios da Última Alteracao Contratual",
    TransferDate => "Data de Transferência",
    BirthDate => "Data de Nascimento",
    RegistrationDate => "Data da Última Alteração Cadastral",
}

impl Field {
    pub const REQUIRED_HEADERS: &[Self] = &[Self::EmployerKind, Self::EmployerNumber, Self::Cpf];

    pub fn is_date(self) -> bool {
        matches!(
            self,
            Self::Admission
                | Self::Termination
                | Self::Reinstatement
                | Self::ContractDate
                | Self::EffectiveDate
                | Self::TransferDate
                | Self::BirthDate
                | Self::RegistrationDate
        )
    }

    pub fn is_identifier(self) -> bool {
        matches!(
            self,
            Self::EmployerKind
                | Self::EmployerNumber
                | Self::Cpf
                | Self::Matricula
                | Self::Occupation
                | Self::EstablishmentKind
                | Self::EstablishmentNumber
                | Self::Category
                | Self::TerminationReason
                | Self::PaymentCode
        )
    }

    pub fn is_tax_identifier(self) -> bool {
        matches!(
            self,
            Self::Cpf | Self::EmployerNumber | Self::EstablishmentNumber
        )
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Active,
    Terminated,
    OnLeave,
    Suspended,
    #[default]
    Undefined,
}

impl Status {
    pub const ALL: &[Self] = &[
        Self::Active,
        Self::Terminated,
        Self::OnLeave,
        Self::Suspended,
        Self::Undefined,
    ];
    pub fn key(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Terminated => "terminated",
            Self::OnLeave => "on_leave",
            Self::Suspended => "suspended",
            Self::Undefined => "undefined",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Active => "Ativo",
            Self::Terminated => "Desligado",
            Self::OnLeave => "Afastado",
            Self::Suspended => "Suspenso",
            Self::Undefined => "Indefinido",
        }
    }
    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|status| status.key() == key)
    }
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct WorkerInput {
    pub fields: BTreeMap<Field, String>,
    pub status: Option<Status>,
    pub replace_confirmed: bool,
}
impl WorkerInput {
    pub fn get(&self, field: Field) -> &str {
        let value = self.fields.get(&field).map_or("", String::as_str);
        if field.is_tax_identifier() {
            value
        } else {
            value.trim()
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Issue {
    pub field: Field,
    pub message: String,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Disposition {
    #[default]
    New,
    Unchanged,
    Updated,
    Conflicting,
}

impl Disposition {
    pub fn label(self) -> &'static str {
        match self {
            Self::New => "Novo",
            Self::Unchanged => "Sem alteração",
            Self::Updated => "Atualizado",
            Self::Conflicting => "Conflito",
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct Counts {
    pub new: usize,
    pub unchanged: usize,
    pub updated: usize,
    pub conflicting: usize,
}
impl Counts {
    pub fn record(&mut self, disposition: Disposition) {
        match disposition {
            Disposition::New => self.new += 1,
            Disposition::Unchanged => self.unchanged += 1,
            Disposition::Updated => self.updated += 1,
            Disposition::Conflicting => self.conflicting += 1,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct PreviewRow {
    pub row: usize,
    pub input: WorkerInput,
    pub issues: Vec<Issue>,
    pub suggested: Status,
    pub disposition: Disposition,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct Review {
    pub employer: Option<Registration>,
    pub establishments: Vec<Registration>,
    pub company_id: Option<i64>,
    pub legal_name: String,
    pub candidates: Vec<Company>,
    pub rows: Vec<PreviewRow>,
    pub counts: Counts,
    pub problems: Vec<String>,
    pub ready: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct PendingReview {
    pub revision: u64,
    pub id: String,
    pub review: Review,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct ReviewEdit {
    pub revision: u64,
    pub company_id: Option<i64>,
    pub legal_name: String,
    pub rows: Vec<(usize, WorkerInput)>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct WorkerRecord {
    pub id: i64,
    pub company_id: i64,
    pub company_name: String,
    pub person: Person,
    pub input: WorkerInput,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct WorkerEdit {
    pub relationship_id: Option<i64>,
    pub company_id: i64,
    pub input: WorkerInput,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct PersonEdit {
    pub id: Option<i64>,
    pub cpf: String,
    pub name: Option<String>,
    pub birth_date: Option<String>,
}
