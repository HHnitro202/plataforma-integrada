//! Documentary review of payroll periods, independent of payment calculation.
mod eligibility;
mod periods;

pub use eligibility::{CompetenceReview, Eligibility, ReviewPolicy};
pub use periods::{CalculationWindow, CalendarMonth, DateRange, EndSource, VacationSuggestion};

use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PayrollEvidence {
    RemuneracaoExistente,
    ValorZeroExplicito,
    SemRemuneracaoPublicadaDoVinculo,
    SemInformacaoDaCompetencia,
    EvidenciaInsuficienteOuConflitante,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct AbsenceEvidence {
    pub inicio: NaiveDate,
    pub termino: Option<NaiveDate>,
    pub documento_inicio: String,
    pub documento_termino: Option<String>,
    pub evidencia: AbsenceDetails,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct AbsenceDetails {
    pub reason: Option<String>,
    pub entitlement_start: Option<NaiveDate>,
    pub entitlement_end: Option<NaiveDate>,
}

impl AbsenceEvidence {
    fn is_vacation(&self) -> bool {
        self.evidencia.reason.as_deref() == Some("15")
    }
}

#[derive(Debug, Deserialize, Serialize)]
pub struct MonthEvidence {
    pub competencia: String,
    pub remuneracao: PayrollEvidence,
    pub afastamentos: Vec<AbsenceEvidence>,
    pub afastamento_a_revisar: bool,
}

#[derive(Clone, Copy, Debug, Serialize)]
pub struct Employment {
    pub admissao: Option<NaiveDate>,
    pub desligamento: Option<NaiveDate>,
    pub desligamento_sem_data: bool,
}

#[derive(Debug, Serialize)]
pub struct Assessment {
    pub finalidade: &'static str,
    pub referencia: NaiveDate,
    pub politica: ReviewPolicy,
    pub periodo_calculo: DateRange,
    pub vigencia: Employment,
    pub sugestao_ferias: VacationSuggestion,
    pub competencias: Vec<CompetenceReview>,
}

pub fn assess(
    window: CalculationWindow,
    reference: NaiveDate,
    employment: Employment,
    policy: ReviewPolicy,
    evidence: &[MonthEvidence],
) -> Assessment {
    let by_month: BTreeMap<_, _> = evidence
        .iter()
        .map(|month| (month.competencia.as_str(), month))
        .collect();
    let reference_month = CalendarMonth::containing(reference).competence();
    let suggestion =
        periods::suggest_vacation(reference, by_month.get(reference_month.as_str()).copied());
    let competencies = window
        .months()
        .into_iter()
        .map(|month| {
            let label = month.competence();
            eligibility::review(
                month
                    .dates()
                    .intersection(window.dates())
                    .expect("month intersects calculation window"),
                by_month.get(label.as_str()).copied(),
                label,
                employment,
                policy,
            )
        })
        .collect();

    Assessment {
        finalidade: "ferias",
        referencia: reference,
        politica: policy,
        periodo_calculo: window.dates(),
        vigencia: employment,
        sugestao_ferias: suggestion,
        competencias: competencies,
    }
}

#[cfg(test)]
mod tests;
