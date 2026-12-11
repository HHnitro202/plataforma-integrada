use super::{DateRange, Employment, MonthEvidence, PayrollEvidence};
use chrono::NaiveDate;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewPolicy {
    RevisaoDocumentalV1,
}

#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Eligibility {
    Candidata,
    EmRevisao,
    ForaDaVigencia,
}

#[derive(Debug, Default, Serialize)]
pub struct Days {
    pub dias_na_janela: u32,
    pub dias_na_vigencia_cadastrada: u32,
    pub dias_fora_da_vigencia: u32,
    pub dias_com_vigencia_indeterminada: u32,
    pub dias_de_ferias_documentadas: u32,
    pub dias_de_outros_afastamentos_documentados: u32,
    pub dias_com_afastamento_indeterminado: u32,
}

#[derive(Debug, Serialize)]
pub struct CompetenceReview {
    pub competencia: String,
    pub intersecao_com_calculo: DateRange,
    #[serde(flatten)]
    pub dias: Days,
    pub remuneracao: PayrollEvidence,
    pub afastamento_a_revisar: bool,
    pub elegibilidade_preliminar: Eligibility,
    pub explicacao: &'static str,
}

pub(super) fn review(
    intersection: DateRange,
    evidence: Option<&MonthEvidence>,
    month: String,
    employment: Employment,
    policy: ReviewPolicy,
) -> CompetenceReview {
    let mut days = Days::default();
    for day in intersection
        .inicio
        .iter_days()
        .take_while(|day| *day <= intersection.fim)
    {
        days.dias_na_janela += 1;
        if employment.admissao.is_some_and(|start| day < start)
            || employment.desligamento.is_some_and(|end| day > end)
        {
            days.dias_fora_da_vigencia += 1;
        } else if employment.admissao.is_none() || employment.desligamento_sem_data {
            days.dias_com_vigencia_indeterminada += 1;
        } else {
            days.dias_na_vigencia_cadastrada += 1;
            count_absences(&mut days, day, evidence);
        }
    }
    let payroll = evidence.map_or(PayrollEvidence::SemInformacaoDaCompetencia, |month| {
        month.remuneracao
    });
    let pending_absence = evidence.is_some_and(|month| month.afastamento_a_revisar)
        || days.dias_com_afastamento_indeterminado > 0;
    let (eligibility, explanation) = match policy {
        ReviewPolicy::RevisaoDocumentalV1 => documentary(&days, payroll, pending_absence),
    };
    CompetenceReview {
        competencia: month,
        intersecao_com_calculo: intersection,
        dias: days,
        remuneracao: payroll,
        afastamento_a_revisar: pending_absence,
        elegibilidade_preliminar: eligibility,
        explicacao: explanation,
    }
}

fn count_absences(days: &mut Days, day: NaiveDate, evidence: Option<&MonthEvidence>) {
    let mut matches = evidence
        .into_iter()
        .flat_map(|month| &month.afastamentos)
        .filter(|absence| absence.inicio <= day && absence.termino.is_none_or(|end| day <= end));
    if let Some(first) = matches.next() {
        if first.termino.is_none() || matches.next().is_some() {
            days.dias_com_afastamento_indeterminado += 1;
        } else if first.is_vacation() {
            days.dias_de_ferias_documentadas += 1;
        } else {
            days.dias_de_outros_afastamentos_documentados += 1;
        }
    }
}

fn documentary(
    days: &Days,
    payroll: PayrollEvidence,
    pending_absence: bool,
) -> (Eligibility, &'static str) {
    use Eligibility::*;
    if days.dias_fora_da_vigencia == days.dias_na_janela {
        return (
            ForaDaVigencia,
            "Todos os dias da janela estão fora da vigência cadastrada.",
        );
    }
    if days.dias_com_vigencia_indeterminada > 0 {
        return (
            EmRevisao,
            "Datas do vínculo insuficientes para determinar a vigência na janela.",
        );
    }
    if pending_absence {
        return (
            EmRevisao,
            "Há afastamento aberto ou evidência de afastamento que precisa de revisão.",
        );
    }
    match payroll {
        PayrollEvidence::RemuneracaoExistente => {
            (Candidata, "Há remuneração mensal publicada para o vínculo.")
        }
        PayrollEvidence::ValorZeroExplicito => (
            Candidata,
            "Há remuneração publicada com valor explicitamente igual a zero.",
        ),
        PayrollEvidence::SemRemuneracaoPublicadaDoVinculo => (
            EmRevisao,
            "Há informação mensal do empregador, sem remuneração mensal publicada para o vínculo.",
        ),
        PayrollEvidence::SemInformacaoDaCompetencia => (
            EmRevisao,
            "Não há informação de remuneração mensal para a competência.",
        ),
        PayrollEvidence::EvidenciaInsuficienteOuConflitante => (
            EmRevisao,
            "A evidência de remuneração está incompleta ou em conflito.",
        ),
    }
}
