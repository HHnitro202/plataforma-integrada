//! Payroll averages review contract, shared by the engine and its interface.
use crate::{
    consultation::{AppliedMonth, RubricKey, RubricReview, RuleProvenance, RuleSelection},
    model::Decimal,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[cfg(feature = "processing")]
mod calculate;
#[cfg(feature = "processing")]
pub use calculate::{review, DocumentedMonth, PayrollLine};

pub const POLICY: &str = "conferencia_documental_v1";
pub const MAX_LINKS: usize = 60;
pub const PAGE_SIZE: usize = 25;

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Purpose {
    #[default]
    Personalizada,
    ConferenciaFerias,
}

impl Purpose {
    pub fn key(self) -> &'static str {
        match self {
            Self::Personalizada => "personalizada",
            Self::ConferenciaFerias => "conferencia_ferias",
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Window {
    pub empresa: i64,
    pub finalidade: Purpose,
    pub referencia: String,
    pub inicio_calculo: String,
    pub fim_calculo: String,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "metodo", content = "valor", rename_all = "snake_case")]
pub enum Divisor {
    #[default]
    Elegiveis,
    Ocorrencias,
    Fixo(Decimal),
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Decision {
    Incluir,
    Excluir,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Draft {
    pub divisor: Divisor,
    pub competencias: BTreeMap<String, Decision>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Confirmation {
    pub regras: String,
    pub evidencias: String,
    pub conferencia: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct CalculationBasis {
    pub versao: u16,
    pub selecao: RuleSelection,
    pub aplicada: Vec<AppliedMonth>,
    pub assinaturas: Confirmation,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Versioned {
    pub versao: i64,
    pub estado: Draft,
    pub justificativa: Option<String>,
    pub alterada_em: Option<String>,
    #[serde(default)]
    pub base: Option<CalculationBasis>,
}

impl Default for Versioned {
    fn default() -> Self {
        Self {
            versao: 0,
            estado: Draft::default(),
            justificativa: None,
            alterada_em: None,
            base: None,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct LinkChoice {
    pub vinculo: i64,
    pub nome: String,
    pub matricula: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Choices {
    pub vinculos: Vec<LinkChoice>,
    pub mais: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Selection {
    pub vinculo: i64,
    pub rascunho: Option<Draft>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Consult {
    pub janela: Window,
    #[serde(default)]
    pub configuracao: RuleSelection,
    pub vinculos: Vec<Selection>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Save {
    pub janela: Window,
    #[serde(default)]
    pub configuracao: RuleSelection,
    #[serde(default)]
    pub confirmacao: Option<Confirmation>,
    pub vinculo: i64,
    pub versao: i64,
    pub estado: Draft,
    pub justificativa: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Batch {
    pub pode_salvar: bool,
    #[serde(default)]
    pub configuracao_aplicada: Vec<AppliedMonth>,
    pub vinculos: Vec<LinkReview>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct LinkReview {
    pub vinculo: LinkChoice,
    pub revisao: Versioned,
    pub usado: Draft,
    pub confirmacao: Confirmation,
    pub periodos: Periods,
    pub calculo: Calculation,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Periods {
    pub aquisitivo: Option<Period>,
    pub gozo: Option<Period>,
    pub explicacao: String,
    pub afastamentos: Vec<AbsencePeriod>,
    #[serde(default)]
    pub afastamentos_na_janela: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct AbsencePeriod {
    pub inicio: String,
    pub fim: Option<String>,
    pub motivo: Option<String>,
    pub documento_inicio: String,
    pub documento_fim: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Period {
    pub inicio: String,
    pub fim: Option<String>,
    pub fim_sugerido: bool,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FinancialState {
    Conhecido,
    ZeroConfirmado,
    Parcial,
    Indisponivel,
    SemParcelasAplicaveis,
    SemRemuneracaoPublicada,
    SemEvidencia,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct RubricLine {
    pub rubrica: RubricKey,
    pub regra: RubricKey,
    pub descricao: String,
    pub valor_publicado: Decimal,
    pub quantidade_publicada: Option<Decimal>,
    pub valor_conhecido: Option<Decimal>,
    pub horas_conhecidas: Option<Decimal>,
    pub quantidade_incompleta: bool,
    pub excecao_empresarial: bool,
    pub vigencia: Option<RuleProvenance>,
    pub pendencia: Option<RubricReview>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Month {
    pub competencia: String,
    pub dias_na_janela: u32,
    pub dias_ferias: u32,
    pub dias_outros_afastamentos: u32,
    pub dias_afastamento_indeterminado: u32,
    pub candidata: bool,
    pub fora_da_vigencia: bool,
    pub cobertura: String,
    pub explicacao: String,
    pub decisao: Option<Decision>,
    pub valor: Option<Decimal>,
    pub horas: Option<Decimal>,
    pub estado_valor: FinancialState,
    pub estado_horas: FinancialState,
    pub ocorrencia: String,
    pub rubricas_pendentes: Vec<String>,
    #[serde(default)]
    pub rubricas: Vec<RubricLine>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Calculation {
    pub competencias: Vec<Month>,
    pub incluidas: usize,
    pub divisor: Decimal,
    pub numerador_valor: Decimal,
    pub numerador_horas: Decimal,
    pub media_valor: Option<Decimal>,
    pub media_horas: Option<Decimal>,
    pub aviso: Option<String>,
    pub aviso_horas: Option<String>,
    #[serde(default)]
    pub aviso_valor: Option<String>,
}
