//! Checks shared by every workbook layout, once its cells have been identified.
use super::{
    findings::Findings,
    formula::Engine,
    model::{Key, Measure, Model, Raw, Subject, Unit},
    package::{At, Book, Stored},
};
use anyhow::Result;
use module_esocial::model::Decimal;
use std::collections::{BTreeMap, BTreeSet, HashMap};

pub(super) type RawKey = (String, String, Key);

/// Typed inputs, calculated cells and every other cell a layout accounts for.
#[derive(Default)]
pub(super) struct Layout {
    pub quantities: BTreeMap<RawKey, At>,
    pub values: BTreeMap<RawKey, At>,
    pub switches: BTreeMap<(Key, Unit), At>,
    pub rate: Option<At>,
    pub divisors: Vec<At>,
    pub measures: BTreeMap<Measure, At>,
    /// Rubrics with an hours column, when a layout fixes them. Its hours total
    /// then ignores any other rubric, even if that rubric is later switched on.
    pub hour_columns: Option<Vec<Key>>,
    claimed: BTreeSet<At>,
}

impl Layout {
    pub fn claim(&mut self, at: At) {
        self.claimed.insert(at);
    }

    fn expected(&self, model: &Model, measure: &Measure) -> Result<Decimal> {
        match (measure, &self.hour_columns) {
            (Measure::RubricTotal(subject, Unit::Hours), Some(keys)) => {
                let mut sum = Decimal::ZERO;
                for key in keys {
                    let rubric = Measure::Rubric(subject.clone(), key.clone(), Unit::Hours);
                    sum += model.measure(&rubric)?;
                }
                Ok(sum)
            }
            _ => model.measure(measure),
        }
    }

    pub fn measure(&mut self, book: &Book, at: At, measure: Measure, findings: &mut Findings) {
        self.claim(at);
        if self.measures.insert(measure, at).is_some() {
            findings.fail(format!("{} · duplicate figure", book.place(at)));
        }
    }

    pub fn input(&mut self, book: &Book, at: At, key: RawKey, unit: Unit, findings: &mut Findings) {
        self.claim(at);
        let cells = match unit {
            Unit::Value => &mut self.values,
            Unit::Hours => &mut self.quantities,
        };
        if cells.insert(key, at).is_some() {
            findings.fail(format!(
                "{} · duplicate worker, competence and rubric",
                book.place(at)
            ));
        }
    }

    pub fn switch(&mut self, book: &Book, at: At, key: Key, unit: Unit, findings: &mut Findings) {
        self.claim(at);
        if self.switches.insert((key, unit), at).is_some() {
            findings.fail(format!("{} · duplicate rubric", book.place(at)));
        }
    }

    /// Both directions: no expected figure is missing and nothing else is present.
    pub fn compare_structure(
        &self,
        book: &Book,
        model: &Model,
        expected: BTreeSet<Measure>,
        findings: &mut Findings,
    ) {
        for measure in &expected {
            if !self.measures.contains_key(measure) {
                findings.fail(format!("Missing figure · {}", kind(measure)));
            }
        }
        for (measure, at) in &self.measures {
            if !expected.contains(measure) {
                findings.fail(format!("{} · unexpected figure", book.place(*at)));
            }
        }
        let rows: BTreeSet<RawKey> = model
            .workers
            .keys()
            .flat_map(|cpf| {
                model.periods.iter().flat_map(move |period| {
                    model
                        .keys
                        .iter()
                        .map(move |key| (cpf.clone(), period.clone(), key.clone()))
                })
            })
            .collect();
        for row in &rows {
            if !self.values.contains_key(row) {
                findings.fail(format!("Missing row · {} · {}", row.1, row.2.code));
            }
        }
        for (row, at) in &self.values {
            if !rows.contains(row) {
                findings.fail(format!(
                    "{} · unexpected worker, competence or rubric row {} · {}",
                    book.place(*at),
                    row.1,
                    row.2.code
                ));
            }
        }
        for (index, sheet) in book.sheets.iter().enumerate() {
            for &(row, col) in sheet.cells.keys() {
                let at = At {
                    sheet: index,
                    row,
                    col,
                };
                if !self.claimed.contains(&at) {
                    findings.fail(format!("{} · unexpected cell", book.place(at)));
                }
            }
        }
    }

    fn typed(&self, book: &Book, at: At, findings: &mut Findings) -> Option<Decimal> {
        match book.cell(at) {
            Some(cell) if cell.formula.is_none() => match cell.stored {
                Stored::Number(value) => return Some(value),
                _ => findings.fail(format!("{} · expected a typed number", book.place(at))),
            },
            Some(_) => findings.fail(format!(
                "{} · expected a typed number, found a formula",
                book.place(at)
            )),
            None => findings.fail(format!("{} · expected a typed number", book.place(at))),
        }
        None
    }

    /// Compare typed inputs. The policy decides how an absent or unknown
    /// quantity must be stored. It receives the source row and the stored cell.
    pub fn compare_inputs(
        &self,
        book: &Book,
        model: &Model,
        mut quantity_policy: impl FnMut(&RawKey, &Raw, bool) -> Option<&'static str>,
        findings: &mut Findings,
    ) {
        for (key, &at) in &self.values {
            let expected = model.raw(&key.0, &key.1, &key.2).value;
            if let Some(actual) = self.typed(book, at, findings) {
                let place = format!("{} · original value", book.place(at));
                findings.input_noise += usize::from(findings.excel(&place, expected, actual));
            }
        }
        for (key, &at) in &self.quantities {
            let raw = model.raw(&key.0, &key.1, &key.2);
            let blank = book.cell(at).is_none();
            if let Some(problem) = quantity_policy(key, &raw, blank) {
                findings.fail(format!("{} · {problem}", book.place(at)));
            }
            if blank {
                continue;
            }
            if let Some(actual) = self.typed(book, at, findings) {
                let place = format!("{} · original quantity", book.place(at));
                let expected = raw.quantity.unwrap_or_default();
                findings.input_noise += usize::from(findings.excel(&place, expected, actual));
            }
        }
        for key in &model.keys {
            let (value, hours) = model.switches[key];
            for (unit, expected) in [(Unit::Value, value), (Unit::Hours, hours)] {
                match self.switches.get(&(key.clone(), unit)) {
                    Some(&at) => {
                        let actual = self.typed(book, at, findings);
                        if actual.is_some_and(|actual| actual != Decimal::from(u8::from(expected)))
                        {
                            findings.fail(format!(
                                "{} · inclusion switch of rubric {} differs",
                                book.place(at),
                                key.code
                            ));
                        }
                    }
                    None => findings.fail(format!("Missing inclusion of rubric {}", key.code)),
                }
            }
        }
        for (key, _) in self.switches.keys() {
            if !model.keys.contains(key) {
                findings.fail(format!("Unexpected inclusion of rubric {}", key.code));
            }
        }
        match self.rate {
            Some(at) => {
                if let Some(actual) = self.typed(book, at, findings) {
                    let place = format!("{} · additional rate", book.place(at));
                    findings.excel(&place, model.rate, actual);
                }
            }
            None => findings.fail("Missing additional rate"),
        }
        for &at in &self.divisors {
            if let Some(actual) = self.typed(book, at, findings) {
                let place = format!("{} · monthly divisor", book.place(at));
                findings.exact(&place, Some(model.divisor), Some(actual));
            }
        }
    }

    /// Compare each calculated cell three ways: its stored result, a fresh
    /// evaluation, and fresh evaluations after the inputs change. The last one
    /// separates a formula from a constant, a wrong reference, a truncated range
    /// or a missing dependency without requiring particular formula text.
    pub fn compare_formulas(
        &self,
        book: &Book,
        model: &Model,
        findings: &mut Findings,
    ) -> Result<()> {
        let mut engine = Engine::new(book);
        for (measure, &at) in &self.measures {
            let place = format!("{} · {}", book.place(at), kind(measure));
            let expected = self.expected(model, measure)?;
            let Some(cell) = book.cell(at).filter(|cell| cell.formula.is_some()) else {
                findings.fail(format!("{place} · formula missing"));
                continue;
            };
            match cell.stored {
                Stored::Number(stored) => {
                    let noise =
                        findings.excel(&format!("{place} · stored result"), expected, stored);
                    findings.formula_noise += usize::from(noise);
                }
                _ => findings.fail(format!("{place} · stored result is not a number")),
            }
            match engine.number(at) {
                Ok(fresh) => {
                    findings.excel(&format!("{place} · fresh evaluation"), expected, fresh);
                }
                Err(error) => findings.fail(format!("{place} · cannot evaluate: {error}")),
            }
        }
        if self.values.len() != self.quantities.len() || self.rate.is_none() {
            // The structure is already reported as wrong.
            return Ok(());
        }
        // Switch patterns give every pair of rules a different decision at least once.
        let bits = usize::BITS - model.keys.len().leading_zeros();
        for bit in 0..bits {
            for every_row in [false, true] {
                let (changed, inputs) = self.perturb(model, bit, every_row);
                engine.replace(inputs);
                for (measure, &at) in &self.measures {
                    // A company month adds worker months that have an event. Changing
                    // rows without an event would not change that column.
                    if (every_row && matches!(measure, Measure::Month(Subject::Company, _)))
                        || book.cell(at).is_none_or(|cell| cell.formula.is_none())
                    {
                        continue;
                    }
                    let place = format!(
                        "{} · {} · after changing inputs",
                        book.place(at),
                        kind(measure)
                    );
                    match engine.number(at) {
                        Ok(fresh) => {
                            findings.excel(&place, self.expected(&changed, measure)?, fresh);
                        }
                        Err(error) => findings.fail(format!("{place} · cannot evaluate: {error}")),
                    }
                }
            }
        }
        Ok(())
    }

    fn perturb(&self, model: &Model, bit: u32, every_row: bool) -> (Model, HashMap<At, Decimal>) {
        let mut changed = model.clone();
        let mut inputs = HashMap::new();
        for (index, (key, &value_at)) in self.values.iter().enumerate() {
            let Some(&quantity_at) = self.quantities.get(key) else {
                continue;
            };
            let mut raw = Raw {
                present: true,
                ..Raw::default()
            };
            if every_row || model.event(&key.0, &key.1) {
                let index = index as i64;
                raw.value = Decimal::new(100_003 + 137 * index + index * index, 2);
                raw.quantity = Some(Decimal::new(1_009 + 31 * index + 3 * index * index, 2));
            }
            inputs.insert(value_at, raw.value);
            inputs.insert(quantity_at, raw.quantity.unwrap_or_default());
            changed.raw.insert(key.clone(), raw);
        }
        for (index, key) in model.keys.iter().enumerate() {
            let on = (index + 1) >> bit & 1 == 1;
            changed.switches.insert(key.clone(), (on, !on));
            for (unit, on) in [(Unit::Value, on), (Unit::Hours, !on)] {
                if let Some(&at) = self.switches.get(&(key.clone(), unit)) {
                    inputs.insert(at, u8::from(on).into());
                }
            }
        }
        changed.rate = Decimal::new(37 + i64::from(bit), 3);
        changed.divisor = Decimal::from(8 * (bit + 1));
        if let Some(at) = self.rate {
            inputs.insert(at, changed.rate);
        }
        for &at in &self.divisors {
            inputs.insert(at, changed.divisor);
        }
        (changed, inputs)
    }
}

/// Describe a figure without identifying the worker.
fn kind(measure: &Measure) -> String {
    match measure {
        Measure::Switch(_, period, key, unit) => format!("switch {unit:?} {period} {}", key.code),
        Measure::Considered(_, period, key, unit) => {
            format!("considered {unit:?} {period} {}", key.code)
        }
        Measure::Subtotal(_, period, unit) => format!("subtotal {unit:?} {period}"),
        Measure::WorkerTotal(_, unit) => format!("worker total {unit:?}"),
        Measure::RawTotal(_, unit) => format!("worker original total {unit:?}"),
        Measure::Month(_, period) => format!("monthly total {period}"),
        Measure::Total(_, unit) => format!("period total {unit:?}"),
        Measure::Average(_, unit) => format!("monthly average {unit:?}"),
        Measure::Rubric(_, key, unit) => format!("rubric {} {unit:?}", key.code),
        Measure::RubricTotal(_, unit) => format!("rubric total {unit:?}"),
        Measure::RawRubric(key) => format!("original total of rubric {}", key.code),
        Measure::Base(_) => "percentage base".into(),
        Measure::Rate(_) => "percentage rate".into(),
        Measure::Additional(_) => "additional amount".into(),
        Measure::Final(_) => "amount with additional".into(),
    }
}
