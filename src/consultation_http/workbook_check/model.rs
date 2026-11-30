//! Expected figures derived from source items without the production calculator.
use super::{findings::Findings, spec::Spec};
use anyhow::{Context, Result};
use module_esocial::{consultation::Remuneration, model::Decimal};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(super) struct Key {
    pub code: String,
    pub table: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Raw {
    /// The rubric occurs in the worker's event for this competence.
    pub present: bool,
    /// Sum of the known quantities. None when the source omits all of them.
    pub quantity: Option<Decimal>,
    /// At least one item omits its quantity.
    pub missing: bool,
    pub value: Decimal,
}

#[derive(Clone, Debug, Default)]
pub(super) struct Worker {
    pub matriculas: BTreeSet<String>,
    /// Competences with an effective event.
    pub events: BTreeSet<String>,
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(super) enum Subject {
    Company,
    Worker(String),
}

/// The meaning of one calculated cell.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(super) enum Measure {
    Switch(String, String, Key, Unit),
    Considered(String, String, Key, Unit),
    Subtotal(String, String, Unit),
    WorkerTotal(String, Unit),
    RawTotal(String, Unit),
    Month(Subject, String),
    Total(Subject, Unit),
    Average(Subject, Unit),
    Rubric(Subject, Key, Unit),
    RubricTotal(Subject, Unit),
    RawRubric(Key),
    Base(Subject),
    Rate(Subject),
    Additional(Subject),
    Final(Subject),
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(super) enum Unit {
    Value,
    Hours,
}

pub(super) const UNITS: [Unit; 2] = [Unit::Value, Unit::Hours];

#[derive(Clone, Debug)]
pub(super) struct Model {
    pub periods: Vec<String>,
    pub keys: Vec<Key>,
    pub workers: BTreeMap<String, Worker>,
    pub raw: BTreeMap<(String, String, Key), Raw>,
    pub switches: BTreeMap<Key, (bool, bool)>,
    pub rate: Decimal,
    pub divisor: Decimal,
}

impl Model {
    /// Group source items by CPF, competence and rubric rule. A rule without a
    /// table covers exactly the source tables listed in the specification.
    pub fn build(spec: &Spec, items: &[Remuneration], findings: &mut Findings) -> Result<Self> {
        let mut model = Self {
            periods: spec.periods.clone(),
            keys: spec.rubrics.iter().map(|rubric| rubric.key()).collect(),
            workers: BTreeMap::new(),
            raw: BTreeMap::new(),
            switches: spec
                .rubrics
                .iter()
                .map(|rubric| (rubric.key(), (rubric.include_value, rubric.count_hours)))
                .collect(),
            rate: spec.query.rate,
            divisor: spec.divisor.into(),
        };
        let codes: BTreeSet<_> = spec.rubrics.iter().map(|rubric| &rubric.code).collect();
        let mut unknown = BTreeSet::new();
        for item in items {
            if !model.periods.contains(&item.period) {
                findings.fail(format!("Source item outside the period {}", item.period));
                continue;
            }
            let worker = model.workers.entry(item.cpf.clone()).or_default();
            worker.matriculas.extend(item.matricula.clone());
            worker.events.insert(item.period.clone());
            if !codes.contains(&item.code) {
                continue;
            }
            let exact = Key {
                code: item.code.clone(),
                table: item.table.clone(),
            };
            let generic = Key {
                table: String::new(),
                ..exact.clone()
            };
            let reviewed = spec.source_tables.contains(&item.table);
            let key = if reviewed && model.switches.contains_key(&exact) {
                exact
            } else if reviewed && model.switches.contains_key(&generic) {
                generic
            } else {
                unknown.insert((item.code.clone(), item.table.clone()));
                continue;
            };
            let raw = model
                .raw
                .entry((item.cpf.clone(), item.period.clone(), key))
                .or_default();
            raw.present = true;
            raw.missing |= item.missing_quantity;
            if let Some(quantity) = item.quantity {
                raw.quantity = Some(plus(raw.quantity.unwrap_or_default(), quantity)?);
            }
            raw.value = plus(raw.value, item.amount)?;
        }
        for (code, table) in unknown {
            findings.fail(format!(
                "Source rubric {code} occurs in table {table}, which has no reviewed rule"
            ));
        }
        Ok(model)
    }

    /// Compare the source itself with the independently specified totals.
    pub fn compare_expected(&self, spec: &Spec, findings: &mut Findings) -> Result<()> {
        let expected = &spec.expected;
        let company = Subject::Company;
        findings.equal("Source workers", &expected.workers, &self.workers.len());
        let mut valued = 0;
        for cpf in self.workers.keys() {
            let subject = Subject::Worker(cpf.clone());
            valued += usize::from(
                !self
                    .measure(&Measure::Total(subject, Unit::Value))?
                    .is_zero(),
            );
        }
        findings.equal("Workers with value", &expected.workers_with_value, &valued);
        findings.equal(
            "Worker, month and rubric combinations",
            &expected.rows,
            &(self.workers.len() * self.periods.len() * self.keys.len()),
        );
        for (name, amount, measure) in [
            (
                "considered value",
                expected.value,
                Measure::Total(company.clone(), Unit::Value),
            ),
            (
                "considered hours",
                expected.hours,
                Measure::Total(company.clone(), Unit::Hours),
            ),
            (
                "additional amount",
                expected.additional,
                Measure::Additional(company.clone()),
            ),
            (
                "final amount",
                expected.final_amount,
                Measure::Final(company),
            ),
        ] {
            findings.exact(
                &format!("Source company {name}"),
                Some(amount),
                Some(self.measure(&measure)?),
            );
        }
        for (matricula, figures) in &expected.by_matricula {
            let mut found = self
                .workers
                .iter()
                .filter(|(_, worker)| worker.matriculas.contains(matricula));
            let (Some((cpf, _)), None) = (found.next(), found.next()) else {
                findings.fail(format!(
                    "Matrícula {matricula} does not identify one worker"
                ));
                continue;
            };
            let subject = Subject::Worker(cpf.clone());
            for (unit, amount) in [(Unit::Value, figures.value), (Unit::Hours, figures.hours)] {
                findings.exact(
                    &format!("Source matrícula {matricula} {unit:?}"),
                    Some(amount),
                    Some(self.measure(&Measure::Total(subject.clone(), unit))?),
                );
            }
        }
        Ok(())
    }

    /// Aggregate the rubric tables, following the reference workbook's policy
    /// of one row per code. Rules of one code must agree to be aggregated.
    pub fn by_code(&self) -> Result<Self> {
        let generic = |key: &Key| Key {
            code: key.code.clone(),
            table: String::new(),
        };
        let mut model = Self {
            keys: Vec::new(),
            raw: BTreeMap::new(),
            switches: BTreeMap::new(),
            ..self.clone()
        };
        for key in &self.keys {
            let code = generic(key);
            let switches = self.switches[key];
            if !model.keys.contains(&code) {
                model.keys.push(code.clone());
            }
            anyhow::ensure!(
                *model.switches.entry(code).or_insert(switches) == switches,
                "Tables of rubric {} have different rules and cannot share a row",
                key.code
            );
        }
        for ((cpf, period, key), raw) in &self.raw {
            let target = model
                .raw
                .entry((cpf.clone(), period.clone(), generic(key)))
                .or_default();
            target.present |= raw.present;
            target.missing |= raw.missing;
            target.value = plus(target.value, raw.value)?;
            if let Some(quantity) = raw.quantity {
                target.quantity = Some(plus(target.quantity.unwrap_or_default(), quantity)?);
            }
        }
        Ok(model)
    }

    pub fn raw(&self, cpf: &str, period: &str, key: &Key) -> Raw {
        self.raw
            .get(&(cpf.to_owned(), period.to_owned(), key.clone()))
            .cloned()
            .unwrap_or_default()
    }

    pub fn event(&self, cpf: &str, period: &str) -> bool {
        self.workers
            .get(cpf)
            .is_some_and(|worker| worker.events.contains(period))
    }

    /// Considered amount of every matching combination, aggregated directly from source rows.
    fn sum(
        &self,
        unit: Unit,
        considered: bool,
        keep: impl Fn(&str, &str, &Key) -> bool,
    ) -> Result<Decimal> {
        let mut sum = Decimal::ZERO;
        for ((cpf, period, key), raw) in &self.raw {
            let (value, hours) = self.switches[key];
            let (amount, switch) = match unit {
                Unit::Value => (raw.value, value),
                Unit::Hours => (raw.quantity.unwrap_or_default(), hours),
            };
            if (switch || !considered) && keep(cpf, period, key) {
                sum = plus(sum, amount)?;
            }
        }
        Ok(sum)
    }

    pub fn measure(&self, measure: &Measure) -> Result<Decimal> {
        let is = |subject: &Subject, cpf: &str| match subject {
            Subject::Company => true,
            Subject::Worker(id) => id == cpf,
        };
        match measure {
            Measure::Switch(_, _, key, unit) => {
                let (value, hours) = self.switches[key];
                Ok(u8::from(if *unit == Unit::Value { value } else { hours }).into())
            }
            Measure::Considered(cpf, period, key, unit) => {
                let (value, hours) = self.switches[key];
                let raw = self.raw(cpf, period, key);
                Ok(match unit {
                    Unit::Value if value => raw.value,
                    Unit::Hours if hours => raw.quantity.unwrap_or_default(),
                    _ => Decimal::ZERO,
                })
            }
            Measure::Subtotal(cpf, period, unit) => {
                self.sum(*unit, true, |c, p, _| c == cpf && p == period)
            }
            Measure::WorkerTotal(cpf, unit) => self.sum(*unit, true, |c, _, _| c == cpf),
            Measure::RawTotal(cpf, unit) => self.sum(*unit, false, |c, _, _| c == cpf),
            Measure::Month(subject, period) => {
                self.sum(Unit::Value, true, |c, p, _| is(subject, c) && p == period)
            }
            Measure::Total(subject, unit) | Measure::RubricTotal(subject, unit) => {
                self.sum(*unit, true, |c, _, _| is(subject, c))
            }
            Measure::Average(subject, unit) => self
                .measure(&Measure::Total(subject.clone(), *unit))?
                .checked_div(self.divisor)
                .context("average exceeds decimal range"),
            Measure::Rubric(subject, key, unit) => {
                self.sum(*unit, true, |c, _, k| is(subject, c) && k == key)
            }
            Measure::RawRubric(key) => self.sum(Unit::Value, false, |_, _, k| k == key),
            Measure::Base(subject) => self.measure(&Measure::Total(subject.clone(), Unit::Value)),
            Measure::Rate(_) => Ok(self.rate),
            Measure::Additional(subject) => self
                .measure(&Measure::Base(subject.clone()))?
                .checked_mul(self.rate)
                .context("additional amount exceeds decimal range"),
            Measure::Final(subject) => plus(
                self.measure(&Measure::Base(subject.clone()))?,
                self.measure(&Measure::Additional(subject.clone()))?,
            ),
        }
    }

    pub fn subjects(&self) -> Vec<Subject> {
        self.workers
            .keys()
            .cloned()
            .map(Subject::Worker)
            .chain([Subject::Company])
            .collect()
    }
}

fn plus(left: Decimal, right: Decimal) -> Result<Decimal> {
    left.checked_add(right)
        .context("total exceeds decimal range")
}
