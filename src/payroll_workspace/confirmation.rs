//! Detect changes to the reviewed rules and published evidence independently.
use super::{Problem, Scope};
use crate::consultation_http::configuration::Configuration;
use chrono::NaiveDate;
use module_esocial::{
    consultation::AppliedMonth,
    payroll_averages::MonthEvidence,
    payroll_review::{Confirmation, Draft, PayrollLine, POLICY},
};
use serde::Serialize;
use sha2::{Digest, Sha256};

pub(super) const BASIS_VERSION: u16 = 1;

fn digest(value: impl Serialize) -> Result<String, Problem> {
    let value = serde_json::to_vec(&value).map_err(|_| Problem::Calculation)?;
    Ok(format!("{:x}", Sha256::digest(&value)))
}

fn ordered<T: Serialize>(rows: &[T]) -> Result<Vec<Vec<u8>>, Problem> {
    let mut values = rows
        .iter()
        .map(serde_json::to_vec)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| Problem::Calculation)?;
    values.sort_unstable();
    Ok(values)
}

pub(super) fn rules(
    scope: &Scope,
    config: &Configuration,
    applied: &[AppliedMonth],
) -> Result<String, Problem> {
    digest((
        BASIS_VERSION,
        scope.configuration,
        ordered(applied)?,
        ordered(&config.rules)?,
    ))
}

pub(super) fn for_link(
    scope: &Scope,
    link: i64,
    employment: (Option<NaiveDate>, Option<NaiveDate>, bool),
    evidence: &[MonthEvidence],
    movements: &[PayrollLine],
    draft: &Draft,
    rules: String,
) -> Result<Confirmation, Problem> {
    let evidence = digest((
        BASIS_VERSION,
        employment,
        ordered(evidence)?,
        ordered(movements)?,
    ))?;
    let review = digest((
        BASIS_VERSION,
        POLICY,
        &scope.window,
        link,
        draft,
        &rules,
        &evidence,
    ))?;
    Ok(Confirmation {
        regras: rules,
        evidencias: evidence,
        conferencia: review,
    })
}

pub(super) fn verify(
    expected: Option<&Confirmation>,
    current: &Confirmation,
) -> Result<(), Problem> {
    let Some(expected) = expected else {
        return Err(Problem::Reconfirm(
            "Calcule e confirme a revisão antes de salvar.",
        ));
    };
    match (expected.regras == current.regras, expected.evidencias == current.evidencias) {
        (false, false) => Err(Problem::Reconfirm("As regras financeiras e as evidências publicadas mudaram. Recalcule e confirme a revisão.")),
        (false, true) => Err(Problem::Reconfirm("As regras financeiras mudaram. Recalcule e confirme a revisão.")),
        (true, false) => Err(Problem::Reconfirm("As evidências publicadas mudaram. Recalcule e confirme a revisão.")),
        (true, true) if expected.conferencia != current.conferencia =>
            Err(Problem::Reconfirm("O vínculo, a janela ou as decisões mudaram. Recalcule e confirme a revisão.")),
        (true, true) => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signatures_are_independent_of_database_row_order_and_keep_duplicates() {
        let hash = |rows: &[&str]| {
            ordered(rows)
                .and_then(digest)
                .map_err(|_| "fixture must serialize")
                .unwrap()
        };
        let first = hash(&["b", "a"]);
        let ordered_differently = hash(&["a", "b"]);
        let repeated = hash(&["a", "a", "b"]);
        assert_eq!(first, ordered_differently);
        assert_ne!(first, repeated);
    }
}
