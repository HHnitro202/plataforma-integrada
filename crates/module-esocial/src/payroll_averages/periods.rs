use super::{AbsenceEvidence, MonthEvidence};
use chrono::{Datelike, Months, NaiveDate};
use serde::Serialize;

const MAX_MONTHS: usize = 60;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
pub struct DateRange {
    pub inicio: NaiveDate,
    pub fim: NaiveDate,
}

impl DateRange {
    pub(super) fn intersection(self, other: Self) -> Option<Self> {
        let inicio = self.inicio.max(other.inicio);
        let fim = self.fim.min(other.fim);
        (inicio <= fim).then_some(Self { inicio, fim })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct CalendarMonth(NaiveDate);

impl CalendarMonth {
    pub fn containing(date: NaiveDate) -> Self {
        Self(date.with_day(1).expect("valid first day"))
    }

    pub fn competence(self) -> String {
        self.0.format("%Y-%m").to_string()
    }

    pub fn dates(self) -> DateRange {
        DateRange {
            inicio: self.0,
            fim: self.next().0.pred_opt().expect("valid month end"),
        }
    }

    fn next(self) -> Self {
        Self(
            self.0
                .checked_add_months(Months::new(1))
                .expect("month is bounded by supported years"),
        )
    }
}

#[derive(Clone, Copy, Debug)]
pub struct CalculationWindow(DateRange);

impl CalculationWindow {
    pub fn new(inicio: NaiveDate, fim: NaiveDate) -> Option<Self> {
        let months =
            (fim.year() - inicio.year()) * 12 + fim.month() as i32 - inicio.month() as i32 + 1;
        (inicio <= fim
            && [inicio, fim].into_iter().all(Self::supported_date)
            && (1..=MAX_MONTHS as i32).contains(&months))
        .then_some(Self(DateRange { inicio, fim }))
    }

    pub fn supported_date(date: NaiveDate) -> bool {
        (1..=9999).contains(&date.year())
    }

    pub fn dates(self) -> DateRange {
        self.0
    }

    pub fn months(self) -> Vec<CalendarMonth> {
        let first = CalendarMonth::containing(self.0.inicio);
        let last = CalendarMonth::containing(self.0.fim);
        std::iter::successors(Some(first), move |month| {
            (*month < last).then(|| month.next())
        })
        .collect()
    }
}

#[derive(Debug, Serialize)]
pub struct VacationSuggestion {
    pub periodo_gozo: Option<Vacation>,
    pub periodo_aquisitivo: Option<Entitlement>,
    pub explicacao: &'static str,
}

#[derive(Debug, Serialize)]
pub struct Vacation {
    pub inicio: NaiveDate,
    pub fim: Option<NaiveDate>,
    pub documento_inicio: String,
    pub documento_fim: Option<String>,
}

impl From<&AbsenceEvidence> for Vacation {
    fn from(absence: &AbsenceEvidence) -> Self {
        Self {
            inicio: absence.inicio,
            fim: absence.termino,
            documento_inicio: absence.documento_inicio.clone(),
            documento_fim: absence.documento_termino.clone(),
        }
    }
}

#[derive(Debug, Serialize)]
pub struct Entitlement {
    pub inicio: NaiveDate,
    pub fim: Option<NaiveDate>,
    pub origem_fim: EndSource,
}

#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EndSource {
    Declarado,
    SugeridoUmAno,
    Indeterminado,
}

pub(super) fn suggest_vacation(
    reference: NaiveDate,
    evidence: Option<&MonthEvidence>,
) -> VacationSuggestion {
    let mut vacations = evidence
        .into_iter()
        .flat_map(|month| &month.afastamentos)
        .filter(|absence| {
            absence.is_vacation()
                && reference >= absence.inicio
                && absence
                    .termino
                    .map_or(reference == absence.inicio, |end| reference <= end)
        });
    let Some(vacation) = vacations.next() else {
        return unavailable(
            if evidence.is_some_and(|month| {
                month.afastamento_a_revisar
                    || month.afastamentos.iter().any(|absence| {
                        absence.is_vacation()
                            && absence.inicio < reference
                            && absence.termino.is_none()
                    })
            }) {
                "A evidência de férias na referência precisa de confirmação."
            } else {
                "Nenhum gozo de férias documentado para a data de referência."
            },
        );
    };
    if vacations.next().is_some() {
        return unavailable("Há mais de um gozo de férias na data de referência.");
    }

    let entitlement = vacation.evidencia.entitlement_start.map(|start| {
        let (fim, origem_fim) = match vacation.evidencia.entitlement_end {
            Some(end) if end > start => (Some(end), EndSource::Declarado),
            Some(_) => (None, EndSource::Indeterminado),
            None => match start
                .with_year(start.year() + 1)
                .and_then(|anniversary| anniversary.pred_opt())
            {
                Some(end) => (Some(end), EndSource::SugeridoUmAno),
                None => (None, EndSource::Indeterminado),
            },
        };
        Entitlement {
            inicio: start,
            fim,
            origem_fim,
        }
    });
    let explanation = if evidence.is_some_and(|month| month.afastamento_a_revisar) {
        "Gozo documentado. Há outra evidência de afastamento que precisa de revisão na competência."
    } else if vacation.termino.is_none() {
        "Gozo com início documentado e sem término confirmado."
    } else {
        match entitlement.as_ref().map(|dates| &dates.origem_fim) {
            None => "O documento de gozo não informa o início do período aquisitivo.",
            Some(EndSource::Declarado) => {
                "Período aquisitivo informado no documento de início do gozo."
            }
            Some(EndSource::SugeridoUmAno) => {
                "Início informado no documento. Fim sugerido pela duração de um ano."
            }
            Some(EndSource::Indeterminado) => {
                "Início informado no documento. A data de fim precisa de confirmação."
            }
        }
    };
    VacationSuggestion {
        periodo_gozo: Some(vacation.into()),
        periodo_aquisitivo: entitlement,
        explicacao: explanation,
    }
}

fn unavailable(explicacao: &'static str) -> VacationSuggestion {
    VacationSuggestion {
        periodo_gozo: None,
        periodo_aquisitivo: None,
        explicacao,
    }
}
