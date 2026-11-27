use super::ExportLimit;
use anyhow::{ensure, Context, Result};
use module_esocial::{consultation::*, model::Decimal};
use std::collections::{BTreeMap, BTreeSet};

// Standard rust_xlsxwriter worksheets stay in memory. Bound the expanded grid,
// including all zero-filled rows, before constructing any worksheet.
pub(super) const MAX_GRID_ROWS: usize = 100_000;
const MAX_WORKERS: usize = 1_000;

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(super) struct Rule {
    pub key: RubricKey,
    pub description: String,
    pub money: bool,
    pub hours: bool,
}

impl From<&Rubric> for Rule {
    fn from(rubric: &Rubric) -> Self {
        Self {
            key: rubric.key.clone(),
            description: rubric.description.clone(),
            money: rubric.include_value,
            hours: rubric.count_hours,
        }
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(super) struct Totals {
    pub value: Decimal,
    pub hours: Decimal,
}

impl From<Option<&Figures>> for Totals {
    fn from(figures: Option<&Figures>) -> Self {
        figures.map_or_else(Self::default, |f| Self {
            value: f.value,
            hours: f.hours,
        })
    }
}

fn add(left: Decimal, right: Decimal) -> Result<Decimal> {
    left.checked_add(right)
        .context("export total exceeds decimal precision")
}

impl Totals {
    pub fn add(&mut self, other: &Self) -> Result<()> {
        self.value = add(self.value, other.value)?;
        self.hours = add(self.hours, other.hours)?;
        Ok(())
    }
}

pub(super) struct Row {
    pub rule: Rule,
    pub quantity: Option<Decimal>,
    pub raw: Decimal,
    pub considered: Totals,
    pub present: bool,
    pub missing_quantity: bool,
}

impl Row {
    fn empty(rule: Rule) -> Self {
        Self {
            rule,
            quantity: None,
            raw: Decimal::ZERO,
            considered: Totals::default(),
            present: false,
            missing_quantity: false,
        }
    }

    fn extend(&mut self, line: &DetailLine) -> Result<()> {
        ensure!(
            self.rule.money == line.include_value
                && self.rule.hours == line.count_hours
                && self.rule.description == line.description,
            "conflicting switches for one effective rubric identity"
        );
        ensure!(
            formula_inputs(line.raw_value, line.raw_quantity, &self.rule)
                == Totals::from(Some(&line.figures)),
            "source line cannot be reproduced by the workbook switches"
        );
        if let Some(quantity) = line.raw_quantity {
            self.quantity = Some(add(self.quantity.unwrap_or_default(), quantity)?);
        }
        self.raw = add(self.raw, line.raw_value)?;
        self.considered.add(&Totals::from(Some(&line.figures)))?;
        self.present = true;
        self.missing_quantity |= line.missing_quantity;
        Ok(())
    }
}

fn formula_inputs(raw: Decimal, quantity: Option<Decimal>, rule: &Rule) -> Totals {
    Totals {
        value: if rule.money { raw } else { Decimal::ZERO },
        hours: if rule.hours {
            quantity.unwrap_or_default()
        } else {
            Decimal::ZERO
        },
    }
}

fn supported_number(value: Decimal) -> bool {
    // Source values beyond Excel's 15 significant digits cannot be reproduced
    // when a user edits the switches. Check before converting at serialization.
    value
        .mantissa()
        .to_string()
        .trim_start_matches('-')
        .trim_end_matches('0')
        .len()
        <= 15
}

pub(super) struct Grid<'a> {
    pub worker: &'a Worker,
    pub months: Vec<Vec<Row>>,
    pub by_rubric: BTreeMap<RubricKey, Totals>,
}

fn reserve_rows(rows: &mut usize, amount: usize) -> Result<()> {
    *rows = rows.checked_add(amount).ok_or(ExportLimit)?;
    if *rows > MAX_GRID_ROWS {
        return Err(ExportLimit.into());
    }
    Ok(())
}

pub(super) fn build(complete: &CompleteReport) -> Result<Vec<Grid<'_>>> {
    let report = &complete.summary;
    if report.workers.len() > MAX_WORKERS {
        return Err(ExportLimit.into());
    }
    ensure!(
        report.periods.len() == report.monthly_totals.len(),
        "missing report periods"
    );
    let mut rows = 0;
    let mut company = Totals::default();
    let mut company_months = vec![Totals::default(); report.periods.len()];
    let mut grids = Vec::with_capacity(report.workers.len());
    for worker in &report.workers {
        reserve_rows(&mut rows, 7 + worker.months.len())?;
        ensure!(
            worker
                .months
                .iter()
                .map(|month| &month.period)
                .eq(&report.periods),
            "inconsistent worker periods"
        );
        let mut months = BTreeMap::new();
        for period in &report.periods {
            let mut month = Vec::new();
            let mut indices = BTreeMap::new();
            if let Some(rules) = complete.configured_rubrics.get(period) {
                reserve_rows(&mut rows, rules.len())?;
                for rubric in rules {
                    ensure!(
                        indices.insert(rubric.key.clone(), month.len()).is_none(),
                        "duplicate configured rubric"
                    );
                    month.push(Row::empty(Rule::from(rubric)));
                }
            }
            months.insert(period.as_str(), (month, indices));
        }
        let mut seen = BTreeSet::new();
        for line in complete.worker_lines.get(&worker.key).into_iter().flatten() {
            ensure!(
                seen.insert((&line.period, &line.rubric)),
                "duplicate originating detail line"
            );
            let (month, indices) = months
                .get_mut(line.period.as_str())
                .context("detail outside selected period")?;
            let key = line.effective_rule.as_ref().unwrap_or(&line.rubric);
            let totals = Totals::from(Some(&line.figures));
            if line.scope == RubricScope::OutsideScope
                || (!indices.contains_key(key) && !line.include_value && !line.count_hours)
            {
                ensure!(
                    totals == Totals::default(),
                    "unrepresented contributing rubric"
                );
                continue;
            }
            let index = match indices.get(key) {
                Some(index) => *index,
                None => {
                    reserve_rows(&mut rows, 1)?;
                    let index = month.len();
                    indices.insert(key.clone(), index);
                    month.push(Row::empty(Rule {
                        key: key.clone(),
                        description: line.description.clone(),
                        money: line.include_value,
                        hours: line.count_hours,
                    }));
                    index
                }
            };
            month[index].extend(line)?;
        }
        let mut accumulated = Totals::default();
        let mut by_rubric = BTreeMap::<_, Totals>::new();
        let months = worker
            .months
            .iter()
            .enumerate()
            .map(|(index, month)| {
                let (month_rows, _) = months
                    .remove(month.period.as_str())
                    .context("missing worker month")?;
                let mut local = Totals::default();
                for row in &month_rows {
                    ensure!(
                        formula_inputs(row.raw, row.quantity, &row.rule) == row.considered,
                        "grouped values disagree with formula inputs"
                    );
                    ensure!(
                        supported_number(row.raw) && row.quantity.is_none_or(supported_number),
                        "original amount or quantity exceeds Excel input precision"
                    );
                    local.add(&row.considered)?;
                    by_rubric
                        .entry(row.rule.key.clone())
                        .or_default()
                        .add(&row.considered)?;
                }
                ensure!(
                    local == Totals::from(month.figures.as_ref()),
                    "worksheet month does not reproduce consultation"
                );
                accumulated.add(&local)?;
                company_months[index].add(&local)?;
                Ok(month_rows)
            })
            .collect::<Result<Vec<_>>>()?;
        ensure!(
            accumulated == Totals::from(worker.totals.as_ref()),
            "worker worksheet does not reproduce consultation"
        );
        company.add(&accumulated)?;
        grids.push(Grid {
            worker,
            months,
            by_rubric,
        });
    }
    ensure!(
        company == Totals::from(report.totals.as_ref())
            && company_months.into_iter().eq(report
                .monthly_totals
                .iter()
                .map(|m| Totals::from(m.figures.as_ref()))),
        "company workbook does not reproduce consultation"
    );
    Ok(grids)
}
