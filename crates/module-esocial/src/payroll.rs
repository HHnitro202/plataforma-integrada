//! Stateless preview of one monthly S-1200 contract using a payroll rubric profile.
pub(crate) mod event;

pub use crate::model::PayrollPreview;
use crate::{
    archive,
    model::{ErrorCode, ProcessingRequest, RubricBreakdown, RubricTable, Totals},
};
use anyhow::{bail, ensure, Context, Result};
use event::{Exclusion, Remuneration, SelectedRemuneration};
use rust_decimal::{Decimal, RoundingStrategy};
use std::fmt;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::File,
    io::{Read, Seek},
    path::Path,
};

#[derive(Clone, Copy)]
pub struct RubricRule {
    pub code: &'static str,
    pub description: &'static str,
    pub include_value: bool,
    pub count_hours: bool,
}

pub const REFERENCE_PROFILE: &[RubricRule] = &[
    rule("42", "HE 50%", true),
    rule("45", "HE 100%", true),
    rule("132", "HE 50% noturna 30%", true),
    rule("93", "HE 100% noturno 30%", true),
    rule("94", "Reflexo HE DSR", false),
    rule("22", "Adicional noturno", false),
    rule("272", "Reflexo adicional noturno DSR", false),
];

const fn rule(code: &'static str, description: &'static str, count_hours: bool) -> RubricRule {
    RubricRule {
        code,
        description,
        include_value: true,
        count_hours,
    }
}

#[derive(Debug)]
pub struct ProcessingError {
    pub code: ErrorCode,
    detail: String,
}

impl fmt::Display for ProcessingError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.detail)
    }
}
impl std::error::Error for ProcessingError {}

pub(super) fn failure(code: ErrorCode, detail: impl Into<String>) -> ProcessingError {
    ProcessingError {
        code,
        detail: detail.into(),
    }
}

pub fn parse_rate(rate: Option<&str>) -> Result<Decimal> {
    let rate = event::decimal(rate.unwrap_or("0.045"), "additional rate")
        .map_err(|error| failure(ErrorCode::InvalidRate, error.to_string()))?;
    ensure!(
        rate >= Decimal::ZERO,
        failure(
            ErrorCode::InvalidRate,
            "additional rate must be nonnegative"
        )
    );
    Ok(rate)
}

/// Convert a Brazilian-format percentage to the fractional rate used by the engine.
pub fn parse_percentage(percentage: Option<&str>) -> Result<Decimal> {
    let Some(percentage) = percentage else {
        return parse_rate(None);
    };
    let percent = parse_rate(Some(&percentage.trim().replace(',', ".")))?.normalize();
    Decimal::try_from_i128_with_scale(percent.mantissa(), percent.scale() + 2).map_err(|_| {
        failure(
            ErrorCode::InvalidRate,
            "additional percentage exceeds decimal precision",
        )
        .into()
    })
}

/// Convenience entry point for local files. The reader and web entry points share the same engine.
pub fn preview(
    path: &Path,
    competence: &str,
    matricula: &str,
    rules: &[RubricRule],
    rate: Decimal,
) -> Result<PayrollPreview> {
    let file = File::open(path).context("cannot open payroll file")?;
    process(
        file,
        &ProcessingRequest {
            competence: competence.into(),
            matricula: matricula.into(),
            additional_rate: rate,
        },
        rules,
    )
}

pub fn process<R: Read + Seek>(
    input: R,
    request: &ProcessingRequest,
    rules: &[RubricRule],
) -> Result<PayrollPreview> {
    let competence = request.competence.trim();
    let matricula = request.matricula.trim();
    let rate = request.additional_rate;
    validate_selection(competence, matricula)?;
    ensure!(
        rate >= Decimal::ZERO,
        failure(
            ErrorCode::InvalidRate,
            "additional rate must be nonnegative"
        )
    );
    let mut codes = BTreeSet::new();
    ensure!(
        rules.iter().all(|rule| codes.insert(rule.code)),
        "duplicate rubric in payroll profile"
    );

    let mut remunerations = Vec::new();
    let mut exclusions = Vec::new();
    archive::visit_input(input, |bytes, standalone| {
        let document = archive::xml_document(bytes)?;
        let root = document.root_element();
        if standalone {
            ensure!(
                root.has_tag_name("eSocial"),
                failure(ErrorCode::InvalidXml, "XML root must be eSocial")
            );
        }
        match event::parse(root, competence, matricula)
            .map_err(|error| failure(ErrorCode::InvalidRemuneration, error.to_string()))?
        {
            Some(event::Event::Remuneration(event)) => remunerations.push(event),
            Some(event::Event::Exclusion(event)) => exclusions.push(event),
            None => {}
        }
        Ok(())
    })?;
    ensure!(
        !remunerations.is_empty(),
        failure(
            ErrorCode::MissingCompetence,
            "no monthly S-1200 remuneration for the selected competence"
        )
    );
    let mut warnings = Vec::new();
    let selected = select(&remunerations, &exclusions, competence, &mut warnings)?;
    let rubrics = rules
        .iter()
        .map(|rule| summarize(*rule, selected, &mut warnings))
        .collect::<Result<Vec<_>>>()
        .map_err(|error| failure(ErrorCode::InvalidRemuneration, error.to_string()))?;
    let totals = totals(&rubrics, rate)
        .map_err(|error| failure(ErrorCode::InvalidRemuneration, error.to_string()))?;
    Ok(PayrollPreview {
        competence: competence.into(),
        matricula: matricula.into(),
        rubrics,
        totals,
        warnings,
    })
}

#[cfg(test)]
mod tests;

fn validate_selection(competence: &str, matricula: &str) -> Result<()> {
    ensure!(
        !competence.is_empty(),
        failure(ErrorCode::MissingCompetence, "competence is required")
    );
    let valid = competence.split_once('-').is_some_and(|(year, month)| {
        year.len() == 4
            && year.bytes().all(|digit| digit.is_ascii_digit())
            && year != "0000"
            && month.len() == 2
            && month.bytes().all(|digit| digit.is_ascii_digit())
            && ("01"..="12").contains(&month)
    });
    ensure!(
        valid,
        failure(
            ErrorCode::InvalidCompetence,
            "competence must be a month in YYYY-MM format"
        )
    );
    ensure!(
        !matricula.is_empty(),
        failure(ErrorCode::MissingEmployee, "matrícula is required")
    );
    Ok(())
}

fn select<'a>(
    remunerations: &'a [Remuneration],
    exclusions: &[Exclusion],
    competence: &str,
    warnings: &mut Vec<String>,
) -> Result<&'a SelectedRemuneration> {
    let mut matching = remunerations
        .iter()
        .filter(|event| event.selected.is_some());
    let first = matching.next().context(failure(
        ErrorCode::MissingEmployee,
        "no monthly S-1200 remuneration for the selected matrícula",
    ))?;
    let worker = &first.worker;
    ensure!(
        matching.clone().all(|event| event.worker == *worker),
        failure(
            ErrorCode::AmbiguousSelection,
            "ambiguous matrícula: matches multiple employers or workers in the competence"
        )
    );

    let related_receipts: BTreeSet<_> = std::iter::once(first)
        .chain(matching.clone())
        .filter_map(|event| event.receipt.number.as_deref())
        .collect();
    ensure!(
        !remunerations.iter().any(|event| {
            !event.original
                && !event.receipt.rejected()
                && (event.worker == *worker
                    || event
                        .referenced_receipt
                        .as_deref()
                        .is_some_and(|number| related_receipts.contains(number)))
        }),
        failure(
            ErrorCode::UnsupportedRetification,
            "unsupported S-1200 retification affects the selected remuneration"
        )
    );

    let mut matches = std::iter::once(first).chain(matching);
    let mut candidates = matches.clone().filter(|event| !event.receipt.rejected());
    let selected = candidates.next().context(failure(
        ErrorCode::InvalidRemuneration,
        "no successfully processed S-1200 for the selected matrícula",
    ))?;
    let mut duplicates = false;
    for candidate in candidates {
        ensure!(
            selected == candidate,
            failure(
                ErrorCode::ConflictingEvents,
                "conflicting S-1200 events for the selected matrícula"
            )
        );
        duplicates = true;
    }
    ensure!(
        selected.receipt.accepted(),
        failure(
            ErrorCode::InvalidRemuneration,
            "selected S-1200 is missing a successful processing response or actual event receipt"
        )
    );
    ensure!(
        selected.referenced_receipt.is_none(),
        failure(
            ErrorCode::InvalidRemuneration,
            "original S-1200 unexpectedly references another receipt"
        )
    );
    let mut known_receipts = BTreeSet::new();
    for event in remunerations {
        let shares_receipt =
            event.receipt.number.is_some() && event.receipt.number == selected.receipt.number;
        if event.id == selected.id || shares_receipt {
            ensure!(
                event == selected,
                failure(
                    ErrorCode::ConflictingEvents,
                    "conflicting S-1200 events reuse the selected event Id or receipt"
                )
            );
        }
        if event.worker.employer == worker.employer && event.receipt.accepted() {
            known_receipts.extend(event.receipt.number.as_deref());
        }
    }
    if exclusions
        .iter()
        .any(|exclusion| affects(exclusion, selected, &known_receipts, competence))
    {
        bail!(failure(
            ErrorCode::RelevantExclusion,
            "unsupported S-3000 exclusion affects the selected remuneration"
        ));
    }

    if selected.receipt.accepted_with_warning() {
        warnings.push("O eSocial processou o evento S-1200 com advertência (202).".into());
    }
    if duplicates {
        warnings.push("Cópias idênticas do evento S-1200 foram consideradas uma única vez.".into());
    }
    if matches.any(|event| event.receipt.rejected()) {
        warnings
            .push("Envios S-1200 rejeitados para a matrícula selecionada foram ignorados.".into());
    }
    selected
        .selected
        .as_ref()
        .filter(|selected| !selected.items.is_empty())
        .context(failure(
            ErrorCode::InvalidRemuneration,
            "selection has no current-period remuneration items",
        ))
}

fn affects(
    exclusion: &Exclusion,
    selected: &Remuneration,
    known_receipts: &BTreeSet<&str>,
    competence: &str,
) -> bool {
    if exclusion.receipt.rejected() || exclusion.employer != selected.worker.employer {
        return false;
    }
    if let Some(receipt) = exclusion.target_receipt.as_deref() {
        if Some(receipt) == selected.receipt.number.as_deref() {
            return true;
        }
        if known_receipts.contains(receipt) {
            // The referenced receipt belongs to another event in the archive.
            return false;
        }
    }
    // The referenced event may be absent from a monthly download.
    exclusion
        .cpf
        .as_deref()
        .is_none_or(|cpf| cpf == selected.worker.cpf)
        && exclusion
            .period
            .as_deref()
            .is_none_or(|period| period == competence)
}

fn summarize(
    rule: RubricRule,
    selected: &SelectedRemuneration,
    warnings: &mut Vec<String>,
) -> Result<RubricBreakdown> {
    let mut tables = BTreeMap::<&str, RubricTable>::new();
    let mut raw_quantity = None;
    let mut raw_value = Decimal::ZERO;
    let mut missing_quantity = false;
    let natures = selected.natures.get(rule.code);
    for item in selected.items.iter().filter(|item| item.code == rule.code) {
        raw_value = add(raw_value, item.value)?;
        if let Some(quantity) = item.quantity {
            raw_quantity = Some(add(raw_quantity.unwrap_or_default(), quantity)?);
        } else {
            missing_quantity = true;
        }
        let table = tables.entry(&item.table).or_insert_with(|| RubricTable {
            table: item.table.clone(),
            natures: natures
                .and_then(|tables| tables.get(&item.table))
                .cloned()
                .unwrap_or_default(),
            factors: BTreeSet::new(),
        });
        table.factors.extend(item.factor);
    }
    if tables.is_empty() {
        raw_quantity = Some(Decimal::ZERO);
    }
    if rule.count_hours && missing_quantity {
        warnings.push(format!(
            "A rubrica {} tem itens sem quantidade. O total de horas inclui apenas as quantidades informadas.",
            rule.code
        ));
    }
    if tables.values().any(|table| table.natures.len() > 1) {
        warnings.push(format!(
            "O recibo informa mais de uma natureza para a rubrica {} na mesma tabela.",
            rule.code
        ));
    }
    Ok(RubricBreakdown {
        code: rule.code.into(),
        description: rule.description.into(),
        raw_quantity,
        raw_value,
        include_value: rule.include_value,
        count_hours: rule.count_hours,
        missing_quantity,
        considered_hours: included(raw_quantity.unwrap_or_default(), rule.count_hours),
        considered_value: included(raw_value, rule.include_value),
        tables: tables.into_values().collect(),
    })
}

pub(crate) fn included(value: Decimal, include: bool) -> Decimal {
    if include {
        value
    } else {
        Decimal::ZERO
    }
}

pub(crate) fn add(left: Decimal, right: Decimal) -> Result<Decimal> {
    let sum = left
        .checked_add(right)
        .context("payroll total exceeds decimal range")?;
    ensure!(
        sum.scale() >= left.normalize().scale().max(right.normalize().scale()),
        "payroll total exceeds decimal precision"
    );
    Ok(sum)
}

fn totals(rubrics: &[RubricBreakdown], rate: Decimal) -> Result<Totals> {
    let hours = rubrics
        .iter()
        .try_fold(Decimal::ZERO, |sum, item| add(sum, item.considered_hours))?;
    let value = rubrics
        .iter()
        .try_fold(Decimal::ZERO, |sum, item| add(sum, item.considered_value))?;
    let additional_value = additional(value, rate)?;
    let value_with_additional = add(value, additional_value)?;
    let display =
        value_with_additional.round_dp_with_strategy(2, RoundingStrategy::MidpointAwayFromZero);
    Ok(Totals {
        hours,
        value,
        additional_rate: rate,
        additional_value,
        value_with_additional,
        value_with_additional_display: format!("{display:.2}"),
    })
}

pub(crate) fn additional(value: Decimal, rate: Decimal) -> Result<Decimal> {
    let additional_value = value
        .checked_mul(rate)
        .context("additional value exceeds decimal range")?;
    if !value.is_zero() && !rate.is_zero() {
        ensure!(
            additional_value.scale() >= value.normalize().scale() + rate.normalize().scale(),
            "additional value exceeds decimal precision"
        );
    }
    Ok(additional_value)
}

mod bulk;
pub use bulk::{bulk_totals, BulkItem, BulkTotals};
