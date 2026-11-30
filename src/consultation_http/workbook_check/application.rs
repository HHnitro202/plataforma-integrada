//! Exact comparison of the application report with the independent model.
use super::{
    findings::Findings,
    model::{Key, Measure, Model, Subject, Unit},
};
use anyhow::{Context, Result};
use module_esocial::{consultation::*, model::Decimal};
use std::collections::BTreeMap;

fn model_key(model: &Model, rubric: &RubricKey) -> Option<Key> {
    [rubric.table.clone().unwrap_or_default(), String::new()]
        .into_iter()
        .map(|table| Key {
            code: rubric.code.clone(),
            table,
        })
        .find(|key| model.keys.contains(key))
}

fn figures(
    model: &Model,
    place: &str,
    subject: &Subject,
    actual: Option<&Figures>,
    findings: &mut Findings,
) -> Result<()> {
    for (unit, value) in [
        (Unit::Value, actual.map(|figures| figures.value)),
        (Unit::Hours, actual.map(|figures| figures.hours)),
    ] {
        let expected = model.measure(&Measure::Total(subject.clone(), unit))?;
        findings.exact(&format!("{place} {unit:?}"), Some(expected), value);
    }
    Ok(())
}

fn averages(
    model: &Model,
    place: &str,
    subject: &Subject,
    average: Option<&MonthlyAverage>,
    percentage: Option<&Percentage>,
    findings: &mut Findings,
) -> Result<()> {
    let expect = |measure: Measure| model.measure(&measure).map(Some);
    for (name, expected, actual) in [
        (
            "average value",
            expect(Measure::Average(subject.clone(), Unit::Value))?,
            average.map(|average| average.value),
        ),
        (
            "average hours",
            expect(Measure::Average(subject.clone(), Unit::Hours))?,
            average.map(|average| average.hours),
        ),
        (
            "percentage base",
            expect(Measure::Base(subject.clone()))?,
            percentage.map(|percentage| percentage.base),
        ),
        (
            "additional amount",
            expect(Measure::Additional(subject.clone()))?,
            percentage.map(|percentage| percentage.additional),
        ),
        (
            "final amount",
            expect(Measure::Final(subject.clone()))?,
            percentage.map(|percentage| percentage.final_amount),
        ),
    ] {
        findings.exact(&format!("{place} {name}"), expected, actual);
    }
    Ok(())
}

pub(super) fn validate(model: &Model, report: &CompleteReport) -> Result<Findings> {
    let mut findings = Findings::default();
    let summary = &report.summary;
    findings.equal("Report competences", &model.periods, &summary.periods);
    findings.exact(
        "Report divisor",
        Some(model.divisor),
        Some(summary.monthly_divisor.into()),
    );
    findings.equal("Report rate", &Some(model.rate), &report.rate);
    findings.equal("Unclassified rubrics", &false, &summary.unclassified);
    findings.equal(
        "Report workers",
        &model.workers.len(),
        &summary.worker_count,
    );
    let keys: Vec<_> = summary
        .columns
        .iter()
        .map(|column| model_key(model, &column.key))
        .collect();
    let mut reported = BTreeMap::new();
    for (index, worker) in summary.workers.iter().enumerate() {
        let place = format!("Report worker #{}", index + 1);
        let cpf = &worker.key.cpf;
        if reported.insert(cpf.clone(), index).is_some() || worker.key.contract.is_some() {
            findings.fail(format!("{place} · duplicate or relationship-level worker"));
        }
        let Some(expected) = model.workers.get(cpf) else {
            findings.fail(format!("{place} · unexpected worker"));
            continue;
        };
        let matriculas: Vec<_> = expected.matriculas.iter().cloned().collect();
        findings.equal(
            &format!("{place} matrículas"),
            &matriculas,
            &worker.matriculas,
        );
        let subject = Subject::Worker(cpf.clone());
        figures(
            model,
            &place,
            &subject,
            worker.totals.as_ref(),
            &mut findings,
        )?;
        averages(
            model,
            &place,
            &subject,
            worker.average.as_ref(),
            worker.percentage.as_ref(),
            &mut findings,
        )?;
        for month in &worker.months {
            for (unit, actual) in [
                (Unit::Value, month.figures.as_ref().map(|f| f.value)),
                (Unit::Hours, month.figures.as_ref().map(|f| f.hours)),
            ] {
                let measure = Measure::Subtotal(cpf.clone(), month.period.clone(), unit);
                // No event is absence, not a zero.
                let expected = if model.event(cpf, &month.period) {
                    Some(model.measure(&measure)?)
                } else {
                    None
                };
                let place = format!("{place} {} {unit:?}", month.period);
                findings.exact(&place, expected, actual);
            }
        }
        rubrics(
            model,
            &place,
            &subject,
            &keys,
            &worker.rubrics,
            &mut findings,
        )?;
        lines(
            model,
            &place,
            cpf,
            report.worker_lines.get(&worker.key),
            &mut findings,
        );
    }
    for cpf in model.workers.keys() {
        if !reported.contains_key(cpf) {
            findings.fail("Worker missing from the report");
        }
    }
    let company = Subject::Company;
    figures(
        model,
        "Report company",
        &company,
        summary.totals.as_ref(),
        &mut findings,
    )?;
    averages(
        model,
        "Report company",
        &company,
        summary.average.as_ref(),
        summary.percentage.as_ref(),
        &mut findings,
    )?;
    rubrics(
        model,
        "Report company",
        &company,
        &keys,
        &summary.rubric_totals,
        &mut findings,
    )?;
    for month in &summary.monthly_totals {
        let measure = Measure::Month(Subject::Company, month.period.clone());
        findings.exact(
            &format!("Report company {}", month.period),
            Some(model.measure(&measure)?),
            Some(month.figures.as_ref().map_or(Decimal::ZERO, |f| f.value)),
        );
    }
    Ok(findings)
}

fn rubrics(
    model: &Model,
    place: &str,
    subject: &Subject,
    keys: &[Option<Key>],
    actual: &BTreeMap<usize, Figures>,
    findings: &mut Findings,
) -> Result<()> {
    let mut sums = BTreeMap::<&Key, Figures>::new();
    for (index, figures) in actual {
        match keys.get(*index).context("rubric column out of range")? {
            Some(key) => {
                let sum = sums.entry(key).or_default();
                sum.value += figures.value;
                sum.hours += figures.hours;
            }
            None if figures.value.is_zero() && figures.hours.is_zero() => {}
            None => findings.fail(format!("{place} · unexpected contributing rubric")),
        }
    }
    for key in &model.keys {
        let found = sums.remove(key).unwrap_or_default();
        for (unit, actual) in [(Unit::Value, found.value), (Unit::Hours, found.hours)] {
            let measure = Measure::Rubric(subject.clone(), key.clone(), unit);
            findings.exact(
                &format!("{place} rubric {} {unit:?}", key.code),
                Some(model.measure(&measure)?),
                Some(actual),
            );
        }
    }
    Ok(())
}

fn lines(
    model: &Model,
    place: &str,
    cpf: &str,
    lines: Option<&Vec<DetailLine>>,
    findings: &mut Findings,
) {
    let mut found = BTreeMap::<(String, Key), (Option<Decimal>, Decimal, bool)>::new();
    for line in lines.into_iter().flatten() {
        let rule = line.effective_rule.as_ref().unwrap_or(&line.rubric);
        let Some(key) = model_key(model, rule) else {
            if line.include_value || line.count_hours || line.scope == RubricScope::NeedsReview {
                findings.fail(format!("{place} · unexpected rubric {}", line.rubric.code));
            }
            continue;
        };
        if (line.include_value, line.count_hours) != model.switches[&key] {
            findings.fail(format!(
                "{place} · inclusion of rubric {} differs",
                key.code
            ));
        }
        let entry = found.entry((line.period.clone(), key)).or_default();
        if let Some(quantity) = line.raw_quantity {
            entry.0 = Some(entry.0.unwrap_or_default() + quantity);
        }
        entry.1 += line.raw_value;
        entry.2 |= line.missing_quantity;
    }
    for period in &model.periods {
        for key in &model.keys {
            let raw = model.raw(cpf, period, key);
            let place = format!("{place} {period} rubric {}", key.code);
            match found.remove(&(period.clone(), key.clone())) {
                Some((quantity, value, missing)) => {
                    findings.equal(&format!("{place} presence"), &raw.present, &true);
                    findings.exact(&format!("{place} quantity"), raw.quantity, quantity);
                    findings.exact(&format!("{place} value"), Some(raw.value), Some(value));
                    findings.equal(&format!("{place} missing"), &raw.missing, &missing);
                }
                None => findings.equal(&format!("{place} presence"), &raw.present, &false),
            }
        }
    }
    if !found.is_empty() {
        findings.fail(format!("{place} · rows outside the expected grid"));
    }
}
