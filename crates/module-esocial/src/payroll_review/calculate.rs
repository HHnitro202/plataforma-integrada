use super::*;
use crate::{
    consultation::{calculate::Rules, Query, RubricKey, Rule},
    payroll::add,
};
use anyhow::Result;
use std::collections::BTreeSet;

pub struct DocumentedMonth {
    pub competencia: String,
    pub dias_na_janela: u32,
    pub dias_ferias: u32,
    pub dias_outros_afastamentos: u32,
    pub dias_afastamento_indeterminado: u32,
    pub candidata: bool,
    pub fora_da_vigencia: bool,
    pub cobertura: String,
    pub explicacao: String,
}

pub struct PayrollLine {
    pub competencia: String,
    pub code: String,
    pub table: String,
    pub amount: Decimal,
    pub quantity: Option<Decimal>,
    pub has_value_movement: bool,
    pub has_quantity_movement: bool,
    pub missing_quantity: bool,
    pub natures: BTreeSet<String>,
    pub missing_nature: bool,
}

#[derive(Default)]
struct Amounts {
    present: bool,
    value: Decimal,
    hours: Decimal,
    known_value: bool,
    known_hours: bool,
    movement: bool,
    missing_hours: bool,
    pending: BTreeSet<String>,
}

impl Amounts {
    fn add_line(&mut self, rules: &Rules<'_>, line: PayrollLine) -> Result<()> {
        self.present = true;
        let key = RubricKey {
            code: line.code,
            table: Some(line.table),
        };
        let (rubric, reason) =
            rules.assess_observed(&key, &line.competencia, line.natures, line.missing_nature);
        if let Some(reason) = reason {
            self.pending.insert(format!(
                "{} · {} · {}",
                key.code,
                key.table.as_deref().unwrap_or_default(),
                reason.label()
            ));
            return Ok(());
        }
        if rubric.include_value {
            self.known_value = true;
            self.value = add(self.value, line.amount)?;
            self.movement |= line.has_value_movement;
        }
        if rubric.count_hours {
            self.known_hours |= line.quantity.is_some();
            self.hours = add(self.hours, line.quantity.unwrap_or_default())?;
            self.movement |= line.has_quantity_movement;
            self.missing_hours |= line.missing_quantity;
        }
        Ok(())
    }

    fn metric(&self, hours: bool, coverage: &str) -> (Option<Decimal>, FinancialState) {
        use FinancialState::*;
        let (known, value) = if hours {
            (self.known_hours, self.hours)
        } else {
            (self.known_value, self.value)
        };
        let uncertain = !self.pending.is_empty()
            || (hours && self.missing_hours)
            || coverage == "evidencia_insuficiente_ou_conflitante";
        match (known, uncertain) {
            (true, true) => (Some(value), Parcial),
            (true, false) if value.is_zero() => (Some(value), ZeroConfirmado),
            (true, false) => (Some(value), Conhecido),
            (false, true) => (None, Indisponivel),
            (false, false) if self.present => (None, SemParcelasAplicaveis),
            (false, false) if coverage == "sem_remuneracao_publicada_do_vinculo" => {
                (None, SemRemuneracaoPublicada)
            }
            (false, false) => (None, SemEvidencia),
        }
    }

    fn occurrence(&self, payroll_known: bool) -> &'static str {
        if self.movement {
            "Com ocorrência"
        } else if self.missing_hours || !self.pending.is_empty() || !payroll_known {
            "Indeterminada"
        } else {
            "Sem ocorrência"
        }
    }
}

pub fn review(
    draft: &Draft,
    months: Vec<DocumentedMonth>,
    lines: Vec<PayrollLine>,
    rules: &[Rule],
) -> Result<Calculation> {
    let periods = months
        .iter()
        .map(|month| month.competencia.clone())
        .collect::<Vec<_>>();
    let query = Query::default();
    let rules = Rules::new(&query, rules, &periods);
    let mut amounts = BTreeMap::<_, Amounts>::new();
    for line in lines {
        amounts
            .entry(line.competencia.clone())
            .or_default()
            .add_line(&rules, line)?;
    }

    let mut result = Totals::default();
    let mut displayed = Vec::with_capacity(months.len());
    for month in months {
        let decision = draft.competencias.get(&month.competencia).copied();
        let amount = amounts.remove(&month.competencia).unwrap_or_default();
        let known_payroll = matches!(
            month.cobertura.as_str(),
            "remuneracao_existente" | "valor_zero_explicito"
        );
        if decision == Some(Decision::Incluir) {
            result.add_month(&month, &amount)?;
        }
        let occurrence = amount.occurrence(known_payroll);
        let (valor, estado_valor) = amount.metric(false, &month.cobertura);
        let (horas, estado_horas) = amount.metric(true, &month.cobertura);
        displayed.push(Month {
            competencia: month.competencia,
            dias_na_janela: month.dias_na_janela,
            dias_ferias: month.dias_ferias,
            dias_outros_afastamentos: month.dias_outros_afastamentos,
            dias_afastamento_indeterminado: month.dias_afastamento_indeterminado,
            candidata: month.candidata,
            fora_da_vigencia: month.fora_da_vigencia,
            cobertura: month.cobertura,
            explicacao: month.explicacao,
            decisao: decision,
            valor,
            horas,
            estado_valor,
            estado_horas,
            ocorrencia: occurrence.into(),
            rubricas_pendentes: amount.pending.into_iter().collect(),
        });
    }

    result.complete(draft.divisor, displayed)
}

#[derive(Default)]
struct Totals {
    value: Decimal,
    hours: Decimal,
    included: usize,
    eligible: u32,
    occurrences: u32,
    missing_evidence: bool,
    uncertain_occurrences: bool,
    missing_hours: bool,
    pending: bool,
}

impl Totals {
    fn add_month(&mut self, month: &DocumentedMonth, amount: &Amounts) -> Result<()> {
        self.included += 1;
        self.eligible += u32::from(month.candidata);
        self.occurrences += u32::from(amount.movement);
        self.value = add(self.value, amount.value)?;
        self.hours = add(self.hours, amount.hours)?;
        self.missing_evidence |= !month.candidata || !amount.present;
        self.missing_hours |= amount.missing_hours;
        self.uncertain_occurrences |= amount.missing_hours && !amount.movement;
        self.pending |= !amount.pending.is_empty();
        Ok(())
    }

    fn complete(self, method: Divisor, months: Vec<Month>) -> Result<Calculation> {
        let divisor = match method {
            Divisor::Elegiveis => Decimal::from(self.eligible),
            Divisor::Ocorrencias => Decimal::from(self.occurrences),
            Divisor::Fixo(value) => value,
        };
        let message = if divisor.is_zero() {
            Some("O divisor é zero. A média está indisponível.")
        } else if self.included == 0 {
            Some("Inclua competências para calcular a média.")
        } else if self.missing_evidence {
            Some("Há competências incluídas com evidência insuficiente. Confira a cobertura.")
        } else if self.pending {
            Some("A base tem rubricas pendentes. Os valores exibidos são parciais.")
        } else if self.uncertain_occurrences && method == Divisor::Ocorrencias {
            Some("Há quantidade ausente. O divisor por ocorrências está incompleto.")
        } else {
            None
        };
        let hours_message = self
            .missing_hours
            .then_some("Há rubricas de horas com quantidade ausente.");
        let divide = |value: Decimal, available: bool| -> Result<Option<Decimal>> {
            available
                .then(|| {
                    value
                        .checked_div(divisor)
                        .ok_or_else(|| anyhow::anyhow!("decimal calculation overflow"))
                })
                .transpose()
        };

        Ok(Calculation {
            competencias: months,
            incluidas: self.included,
            divisor,
            numerador_valor: self.value,
            numerador_horas: self.hours,
            media_valor: divide(self.value, message.is_none())?,
            media_horas: divide(self.hours, message.is_none() && hours_message.is_none())?,
            aviso: message.map(str::to_owned),
            aviso_horas: hours_message.map(str::to_owned),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn month(period: &str, candidate: bool) -> DocumentedMonth {
        DocumentedMonth {
            competencia: period.into(),
            dias_na_janela: 31,
            dias_ferias: 0,
            dias_outros_afastamentos: 0,
            dias_afastamento_indeterminado: 0,
            candidata: candidate,
            fora_da_vigencia: false,
            cobertura: if candidate {
                "remuneracao_existente"
            } else {
                "sem_informacao_da_competencia"
            }
            .into(),
            explicacao: String::new(),
        }
    }

    fn line(period: &str, amount: Decimal, movement: bool) -> PayrollLine {
        PayrollLine {
            competencia: period.into(),
            code: "42".into(),
            table: "TAB-A".into(),
            amount,
            quantity: Some(Decimal::ZERO),
            has_value_movement: movement,
            has_quantity_movement: false,
            missing_quantity: false,
            natures: BTreeSet::from(["1003".into()]),
            missing_nature: false,
        }
    }

    fn rule() -> Rule {
        Rule {
            key: RubricKey {
                code: "42".into(),
                table: Some("TAB-A".into()),
            },
            first: "2024-01".into(),
            last: None,
            description: "Rubrica fictícia".into(),
            include_value: Some(true),
            count_hours: Some(true),
            company_exception: true,
            nature: None,
        }
    }

    #[test]
    fn occurrence_is_a_union_of_moves_before_netting_and_excludes_unselected_rubrics() {
        let draft = Draft {
            divisor: Divisor::Ocorrencias,
            competencias: BTreeMap::from([
                ("2025-01".into(), Decision::Incluir),
                ("2025-02".into(), Decision::Incluir),
            ]),
        };
        let reversal = line("2025-01", Decimal::ZERO, true);
        let mut unselected = rule();
        unselected.key.table = Some("TAB-B".into());
        unselected.include_value = Some(false);
        unselected.count_hours = Some(false);
        let excluded = PayrollLine {
            table: "TAB-B".into(),
            ..line("2025-02", Decimal::from(-1), true)
        };
        let result = review(
            &draft,
            vec![month("2025-01", true), month("2025-02", true)],
            vec![reversal, excluded],
            &[rule(), unselected],
        )
        .unwrap();
        assert_eq!(result.divisor, Decimal::ONE);
        assert_eq!(result.media_valor, Some(Decimal::ZERO));
        assert_eq!(result.competencias[1].ocorrencia, "Sem ocorrência");
    }

    #[test]
    fn cohort_candidate_and_actual_inclusion_are_distinct() {
        let mut draft = Draft::default();
        let input = || vec![month("2025-01", true), month("2025-02", false)];
        let lines = || vec![line("2025-01", Decimal::ONE, true)];
        let empty = review(&draft, input(), lines(), &[rule()]).unwrap();
        assert_eq!(empty.divisor, Decimal::ZERO);
        assert!(empty.media_valor.is_none());
        draft
            .competencias
            .insert("2025-01".into(), Decision::Incluir);
        draft
            .competencias
            .insert("2025-02".into(), Decision::Incluir);
        let uncertain = review(&draft, input(), lines(), &[rule()]).unwrap();
        assert_eq!(uncertain.divisor, Decimal::ONE);
        assert_eq!(uncertain.numerador_valor, Decimal::ONE);
        assert!(uncertain.media_valor.is_none());
        assert!(uncertain.competencias[1].valor.is_none());
        draft
            .competencias
            .insert("2025-02".into(), Decision::Excluir);
        let complete = review(&draft, input(), lines(), &[rule()]).unwrap();
        assert_eq!(complete.media_valor, Some(Decimal::ONE));
    }

    #[test]
    fn known_value_establishes_occurrence_even_when_hours_are_unknown() {
        let draft = Draft {
            divisor: Divisor::Ocorrencias,
            competencias: BTreeMap::from([("2025-01".into(), Decision::Incluir)]),
        };
        let partial = PayrollLine {
            quantity: None,
            missing_quantity: true,
            ..line("2025-01", Decimal::ONE, true)
        };
        let result = review(
            &draft,
            vec![month("2025-01", true)],
            vec![partial],
            &[rule()],
        )
        .unwrap();
        assert_eq!(result.divisor, Decimal::ONE);
        assert_eq!(result.media_valor, Some(Decimal::ONE));
        assert_eq!(result.media_horas, None);
    }
}
